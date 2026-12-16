import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { RoundedBoxGeometry } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
import { HDRLoader } from "three/examples/jsm/loaders/HDRLoader.js";
import { buildEnvironment, type EnvName } from "./environments";
import { flatFragment, flatVertex } from "./flat";

export interface TexSlot {
  url: string;
  srgb: boolean;
}

export type FlatMode = "2d" | "tile" | "compare";
export type ViewMode = FlatMode | "3d";
export type ShapeName = "plane" | "sphere" | "cube" | "rounded" | "mesh";

export interface FlatSpec {
  a: TexSlot | null;
  b: TexSlot | null;
  overlay: TexSlot | null;
  overlayColor: [number, number, number];
  overlayAmount: number;
  channel: number;
  tileGrid: boolean;
}

export interface MaterialSpec {
  albedo: TexSlot | null;
  normal: TexSlot | null;
  roughness: TexSlot | null;
  metallic: TexSlot | null;
  ao: TexSlot | null;
  /** `raw/...` media URL with 16-bit heights. */
  displacement: string | null;
  normalFlipY: boolean;
  displacementScale: number;
  repeat: number;
}

export interface ViewInfo {
  zoom: number;
  width: number;
  height: number;
  pixel: [number, number] | null;
}

/** An equirect panorama shown around the scene; `hdr` loads Radiance HDR instead of an sRGB image. */
export interface SkySpec {
  url: string;
  hdr: boolean;
}

export type BallKind = "chrome" | "matte" | "none";

const MAX_TEXTURES = 48;

export class ViewportRenderer {
  private renderer: THREE.WebGLRenderer;
  private canvas: HTMLCanvasElement;
  private mode: ViewMode = "3d";
  private frame = 0;
  private spin = 0;

  private flatScene = new THREE.Scene();
  private flatCamera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);
  private flat: THREE.ShaderMaterial;
  private zoom = 1;
  private pan = new THREE.Vector2();
  private split = 0.5;
  private fitted = false;
  private pixel: [number, number] | null = null;

  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(32, 1, 0.01, 100);
  private controls: OrbitControls;
  private material = new THREE.MeshPhysicalMaterial({ color: new THREE.Color(0.42, 0.42, 0.42), roughness: 0.6, metalness: 0 });
  private mesh: THREE.Mesh;
  private shapes = new Map<string, THREE.BufferGeometry>();
  private shape: ShapeName = "sphere";
  private meshUrl: string | null = null;
  private pmrem: THREE.PMREMGenerator;
  private envs = new Map<string, THREE.Texture>();
  /** The lighting picked in the menu; a sky replaces it while one is shown. */
  private namedEnv: THREE.Texture | null = null;
  private skyUrl: string | null = null;
  private sky: { background: THREE.Texture; environment: THREE.Texture } | null = null;
  private balls: Record<Exclude<BallKind, "none">, THREE.Material> = {
    chrome: new THREE.MeshStandardMaterial({ color: 0xffffff, metalness: 1, roughness: 0.03 }),
    matte: new THREE.MeshStandardMaterial({ color: 0xd0d0d0, metalness: 0, roughness: 1 }),
  };

  private textures = new Map<string, Promise<THREE.Texture>>();
  private textureOrder: string[] = [];
  private wanted = new Map<string, string | null>();
  private materialSpec: MaterialSpec | null = null;
  private disposed = false;
  private observer: ResizeObserver;

  onInfo: (info: ViewInfo) => void = () => {};
  onError: (message: string) => void = () => {};

  constructor(canvas: HTMLCanvasElement, private container: HTMLElement) {
    this.canvas = canvas;
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    this.renderer.toneMapping = THREE.AgXToneMapping;
    this.renderer.toneMappingExposure = 1.05;

    this.flat = new THREE.ShaderMaterial({
      vertexShader: flatVertex,
      fragmentShader: flatFragment,
      depthTest: false,
      transparent: true,
      uniforms: {
        mapA: { value: null },
        mapB: { value: null },
        overlay: { value: null },
        hasA: { value: false },
        hasB: { value: false },
        hasOverlay: { value: false },
        srgbA: { value: false },
        srgbB: { value: false },
        channel: { value: 0 },
        mode: { value: 0 },
        view: { value: new THREE.Vector2(1, 1) },
        sizeA: { value: new THREE.Vector2(1, 1) },
        sizeB: { value: new THREE.Vector2(1, 1) },
        zoom: { value: 1 },
        pan: { value: new THREE.Vector2() },
        split: { value: 0.5 },
        checkA: { value: new THREE.Color(0.17, 0.17, 0.19) },
        checkB: { value: new THREE.Color(0.14, 0.14, 0.16) },
        overlayColor: { value: new THREE.Color(1, 0.3, 0.3) },
        overlayAmount: { value: 0 },
        tileGrid: { value: true },
      },
    });
    this.flatScene.add(new THREE.Mesh(new THREE.PlaneGeometry(2, 2), this.flat));

    this.pmrem = new THREE.PMREMGenerator(this.renderer);
    this.setEnvironment("studio");
    this.mesh = new THREE.Mesh(this.geometry("sphere"), this.material);
    this.scene.add(this.mesh);
    this.camera.position.set(0, 0.45, 5.8);
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.enableDamping = true;
    this.controls.dampingFactor = 0.12;
    this.controls.minDistance = 1.4;
    this.controls.maxDistance = 14;
    this.controls.addEventListener("change", () => this.request());
    this.controls.addEventListener("start", () => (this.spin = 90));

    canvas.addEventListener("wheel", this.onWheel, { passive: false });
    canvas.addEventListener("pointerdown", this.onPointerDown);
    canvas.addEventListener("pointermove", this.onHover);
    canvas.addEventListener("pointerleave", () => {
      this.pixel = null;
      this.emitInfo();
    });
    canvas.addEventListener("dblclick", () => (this.mode === "3d" ? this.resetCamera() : this.fit()));
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(container);
    this.resize();
  }

  // ---------- public API ----------

  setMode(mode: ViewMode) {
    if (mode === this.mode) return;
    this.mode = mode;
    this.controls.enabled = mode === "3d";
    this.flat.uniforms.mode.value = mode === "tile" ? 1 : mode === "compare" ? 2 : 0;
    this.fitted = false;
    this.fit();
    this.request();
  }

  setTheme(dark: boolean) {
    const u = this.flat.uniforms;
    (u.checkA.value as THREE.Color).setRGB(...((dark ? [0.165, 0.17, 0.19] : [0.9, 0.905, 0.92]) as [number, number, number]));
    (u.checkB.value as THREE.Color).setRGB(...((dark ? [0.135, 0.14, 0.155] : [0.84, 0.85, 0.87]) as [number, number, number]));
    this.request();
  }

  setFlat(spec: FlatSpec) {
    const u = this.flat.uniforms;
    u.channel.value = spec.channel;
    u.tileGrid.value = spec.tileGrid;
    u.overlayAmount.value = spec.overlayAmount;
    (u.overlayColor.value as THREE.Color).setRGB(...spec.overlayColor);
    this.bindFlat("a", spec.a, (t) => {
      const firstImage = !u.hasA.value;
      const size = imageSize(t);
      const resized = size.x !== (u.sizeA.value as THREE.Vector2).x || size.y !== (u.sizeA.value as THREE.Vector2).y;
      u.mapA.value = t;
      u.hasA.value = !!t;
      u.srgbA.value = !!spec.a?.srgb;
      if (t) {
        const old = (u.sizeA.value as THREE.Vector2).clone();
        (u.sizeA.value as THREE.Vector2).copy(size);
        // Keep the same on-screen size when a preview is replaced by the full-resolution map.
        if (!firstImage && resized && old.x > 1) this.zoom *= old.x / size.x;
        if (firstImage || !this.fitted) this.fit();
      }
    });
    this.bindFlat("b", spec.b, (t) => {
      u.mapB.value = t;
      u.hasB.value = !!t;
      u.srgbB.value = !!spec.b?.srgb;
      if (t) (u.sizeB.value as THREE.Vector2).copy(imageSize(t));
    });
    this.bindFlat("overlay", spec.overlay, (t) => {
      u.overlay.value = t;
      u.hasOverlay.value = !!t;
    });
  }

  setMaterial(spec: MaterialSpec) {
    this.materialSpec = spec;
    const m = this.material;
    m.normalScale.set(1, spec.normalFlipY ? -1 : 1);
    m.displacementScale = this.shape === "mesh" ? 0 : spec.displacementScale;
    m.displacementBias = -spec.displacementScale * 0.5 * (this.shape === "mesh" ? 0 : 1);
    const slots: [keyof MaterialSpec, TexSlot | null, (t: THREE.Texture | null) => void][] = [
      ["albedo", spec.albedo, (t) => {
        m.map = t;
        // A neutral clay grey when there is no colour map, so lighting and normals stay readable.
        m.color.setScalar(t ? 1 : 0.42);
      }],
      ["normal", spec.normal, (t) => (m.normalMap = t)],
      ["roughness", spec.roughness, (t) => {
        m.roughnessMap = t;
        m.roughness = t ? 1 : 0.6;
      }],
      ["metallic", spec.metallic, (t) => {
        m.metalnessMap = t;
        m.metalness = t ? 1 : 0;
      }],
      ["ao", spec.ao, (t) => (m.aoMap = t)],
    ];
    for (const [name, slot, apply] of slots) {
      this.bind(`m:${name}`, slot?.url ?? null, slot?.srgb ?? false, false, (t) => {
        apply(t);
        if (t) t.repeat.set(spec.repeat, spec.repeat);
        m.needsUpdate = true;
      });
    }
    this.bind("m:displacement", spec.displacement, false, true, (t) => {
      m.displacementMap = t;
      if (t) t.repeat.set(spec.repeat, spec.repeat);
      m.needsUpdate = true;
    });
    for (const t of [m.map, m.normalMap, m.roughnessMap, m.metalnessMap, m.aoMap, m.displacementMap]) t?.repeat.set(spec.repeat, spec.repeat);
    this.request();
  }

  async setShape(shape: ShapeName, meshUrl: string | null = null) {
    if (shape === this.shape && meshUrl === this.meshUrl) return;
    this.shape = shape;
    this.meshUrl = meshUrl;
    if (shape === "mesh") {
      if (!meshUrl) return;
      try {
        const g = await this.loadMesh(meshUrl);
        if (this.meshUrl !== meshUrl) return;
        this.mesh.geometry = g;
      } catch (e) {
        this.onError(`Couldn't show the mesh: ${e}`);
        return;
      }
    } else {
      this.mesh.geometry = this.geometry(shape);
    }
    if (this.materialSpec) this.setMaterial(this.materialSpec);
    this.request();
  }

  async setEnvironment(name: EnvName | "custom", hdrUrl?: string | null) {
    const key = name === "custom" ? `hdr:${hdrUrl}` : name;
    let tex = this.envs.get(key);
    if (!tex) {
      try {
        if (name === "custom" && hdrUrl) {
          const hdr = await new HDRLoader().loadAsync(hdrUrl);
          hdr.mapping = THREE.EquirectangularReflectionMapping;
          tex = this.pmrem.fromEquirectangular(hdr).texture;
          hdr.dispose();
        } else {
          tex = buildEnvironment(this.pmrem, name === "custom" ? "studio" : name);
        }
        this.envs.set(key, tex);
      } catch (e) {
        this.onError(`Couldn't load the HDRI: ${e}`);
        return;
      }
    }
    this.namedEnv = tex;
    if (!this.skyUrl) this.scene.environment = tex;
    this.request();
  }

  /** Surround the scene with a sky that also lights a probe ball; null goes back to the material preview. */
  async setSky(spec: SkySpec | null, ball: BallKind = "chrome") {
    this.mesh.visible = !spec || ball !== "none";
    this.mesh.material = spec && ball !== "none" ? this.balls[ball] : this.material;
    this.camera.fov = spec ? 55 : 32;
    this.camera.updateProjectionMatrix();
    const url = spec?.url ?? null;
    if (url === this.skyUrl) {
      this.request();
      return;
    }
    this.skyUrl = url;
    if (!spec) {
      this.disposeSky();
      this.scene.background = null;
      this.scene.environment = this.namedEnv;
      this.request();
      return;
    }
    try {
      const tex = spec.hdr ? await new HDRLoader().loadAsync(spec.url) : await new THREE.TextureLoader().loadAsync(spec.url);
      if (this.disposed || this.skyUrl !== url) {
        tex.dispose();
        return;
      }
      tex.mapping = THREE.EquirectangularReflectionMapping;
      if (!spec.hdr) tex.colorSpace = THREE.SRGBColorSpace;
      const environment = this.pmrem.fromEquirectangular(tex).texture;
      this.disposeSky();
      this.sky = { background: tex, environment };
      this.scene.background = tex;
      this.scene.environment = environment;
      this.request();
    } catch (e) {
      if (this.skyUrl === url) this.onError(`Couldn't show the sky: ${e}`);
    }
  }

  private disposeSky() {
    this.sky?.background.dispose();
    this.sky?.environment.dispose();
    this.sky = null;
  }

  fit() {
    const size = this.flat.uniforms.sizeA.value as THREE.Vector2;
    const view = this.flat.uniforms.view.value as THREE.Vector2;
    if (size.x <= 1 || view.x <= 1) return;
    const tiles = this.mode === "tile" ? 3 : 1;
    this.zoom = Math.min(view.x / (size.x * tiles), view.y / (size.y * tiles)) * 0.88;
    this.pan.set(0, 0);
    this.fitted = true;
    this.syncFlat();
  }

  actualSize() {
    this.zoom = this.renderer.getPixelRatio();
    this.pan.set(0, 0);
    this.syncFlat();
  }

  resetCamera() {
    this.camera.position.set(0, 0.45, 5.8);
    this.controls.target.set(0, 0, 0);
    this.controls.update();
    this.request();
  }

  dispose() {
    this.disposed = true;
    this.observer.disconnect();
    this.controls.dispose();
    this.canvas.removeEventListener("wheel", this.onWheel);
    for (const p of this.textures.values()) void p.then((t) => t.dispose()).catch(() => {});
    for (const g of this.shapes.values()) g.dispose();
    for (const e of this.envs.values()) e.dispose();
    this.disposeSky();
    for (const m of Object.values(this.balls)) m.dispose();
    this.pmrem.dispose();
    this.renderer.dispose();
  }

  // ---------- textures ----------

  private texture(url: string, srgb: boolean, raw: boolean): Promise<THREE.Texture> {
    const key = `${url}|${srgb}`;
    let p = this.textures.get(key);
    if (!p) {
      p = raw ? loadRaw16(url) : new THREE.TextureLoader().loadAsync(url);
      p = p.then((t) => {
        t.colorSpace = srgb ? THREE.SRGBColorSpace : THREE.NoColorSpace;
        t.wrapS = t.wrapT = THREE.RepeatWrapping;
        t.anisotropy = this.renderer.capabilities.getMaxAnisotropy();
        t.needsUpdate = true;
        return t;
      });
      this.textures.set(key, p);
      this.textureOrder.push(key);
      this.evict();
    } else {
      this.textureOrder = [...this.textureOrder.filter((k) => k !== key), key];
    }
    return p;
  }

  private evict() {
    while (this.textureOrder.length > MAX_TEXTURES) {
      const key = this.textureOrder.shift()!;
      const inUse = [...this.wanted.values()].some((u) => u && key.startsWith(`${u}|`));
      if (inUse) {
        this.textureOrder.push(key);
        if (this.textureOrder.length <= MAX_TEXTURES + 8) break;
        continue;
      }
      const p = this.textures.get(key);
      this.textures.delete(key);
      void p?.then((t) => t.dispose()).catch(() => {});
    }
  }

  /** Load a texture for a slot; older requests for the same slot are dropped when they finish late. */
  private bind(slot: string, url: string | null, srgb: boolean, raw: boolean, apply: (t: THREE.Texture | null) => void) {
    if (this.wanted.get(slot) === url && url !== null) return;
    this.wanted.set(slot, url);
    if (!url) {
      apply(null);
      this.request();
      return;
    }
    this.texture(url, srgb, raw)
      .then((t) => {
        if (this.disposed || this.wanted.get(slot) !== url) return;
        apply(t);
        this.syncFlat();
        this.request();
      })
      .catch((e) => {
        if (this.wanted.get(slot) === url) this.onError(`Couldn't load a texture: ${e?.message ?? e}`);
      });
  }

  private bindFlat(slot: string, tex: TexSlot | null, apply: (t: THREE.Texture | null) => void) {
    const key = `f:${slot}`;
    const url = tex ? `${tex.url}` : null;
    if (this.wanted.get(key) === url && url !== null) return;
    this.bind(key, url, tex?.srgb ?? false, false, apply);
  }

  // ---------- geometry ----------

  private geometry(shape: Exclude<ShapeName, "mesh">): THREE.BufferGeometry {
    let g = this.shapes.get(shape);
    if (!g) {
      g =
        shape === "plane"
          ? new THREE.PlaneGeometry(2.4, 2.4, 512, 512)
          : shape === "cube"
            ? new THREE.BoxGeometry(1.6, 1.6, 1.6, 160, 160, 160)
            : shape === "rounded"
              ? new RoundedBoxGeometry(1.7, 1.7, 1.7, 12, 0.2)
              : new THREE.SphereGeometry(1.1, 384, 192);
      if (shape === "plane") g.rotateX(-0.35);
      g.computeTangents();
      this.shapes.set(shape, g);
    }
    return g;
  }

  private async loadMesh(url: string): Promise<THREE.BufferGeometry> {
    const cached = this.shapes.get(url);
    if (cached) return cached;
    const buf = await (await fetch(url)).arrayBuffer();
    const head = new Uint32Array(buf, 0, 4);
    if (new TextDecoder().decode(new Uint8Array(buf, 0, 4)) !== "SRM1") throw new Error("unexpected mesh data");
    const [nv, nt, flags] = [head[1], head[2], head[3]];
    let off = 16;
    const take = (n: number) => {
      const a = new Float32Array(buf, off, n);
      off += n * 4;
      return a;
    };
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(take(nv * 3), 3));
    g.setAttribute("normal", new THREE.BufferAttribute(take(nv * 3), 3));
    if (flags & 1) g.setAttribute("uv", new THREE.BufferAttribute(take(nv * 2), 2));
    g.setIndex(new THREE.BufferAttribute(new Uint32Array(buf, off, nt * 3), 1));
    g.computeBoundingSphere();
    const s = g.boundingSphere!;
    g.translate(-s.center.x, -s.center.y, -s.center.z);
    g.scale(1.25 / s.radius, 1.25 / s.radius, 1.25 / s.radius);
    if (flags & 1) g.computeTangents();
    this.shapes.set(url, g);
    return g;
  }

  // ---------- interaction ----------

  private emitInfo() {
    const size = this.flat.uniforms.sizeA.value as THREE.Vector2;
    this.onInfo({ zoom: this.zoom / this.renderer.getPixelRatio(), width: size.x, height: size.y, pixel: this.pixel });
  }

  private syncFlat() {
    const u = this.flat.uniforms;
    u.zoom.value = this.zoom;
    (u.pan.value as THREE.Vector2).copy(this.pan);
    u.split.value = this.split;
    this.emitInfo();
    this.request();
  }

  private toDevice(e: PointerEvent | WheelEvent): THREE.Vector2 {
    const r = this.canvas.getBoundingClientRect();
    const dpr = this.renderer.getPixelRatio();
    return new THREE.Vector2((e.clientX - r.left) * dpr, (r.bottom - e.clientY) * dpr);
  }

  private onWheel = (e: WheelEvent) => {
    if (this.mode === "3d") return;
    e.preventDefault();
    const view = this.flat.uniforms.view.value as THREE.Vector2;
    const s = this.toDevice(e).sub(view.clone().multiplyScalar(0.5));
    const c = s.clone().sub(this.pan).divideScalar(this.zoom);
    this.zoom = THREE.MathUtils.clamp(this.zoom * Math.exp(-e.deltaY * 0.0016), 0.02, 64);
    this.pan.copy(s.sub(c.multiplyScalar(this.zoom)));
    this.syncFlat();
  };

  private onPointerDown = (e: PointerEvent) => {
    if (this.mode === "3d" || e.button !== 0 && e.button !== 1) return;
    const view = this.flat.uniforms.view.value as THREE.Vector2;
    const start = this.toDevice(e);
    const dpr = this.renderer.getPixelRatio();
    const onSplit = this.mode === "compare" && Math.abs(start.x - this.split * view.x) < 8 * dpr;
    const pan0 = this.pan.clone();
    this.canvas.setPointerCapture(e.pointerId);
    this.canvas.style.cursor = onSplit ? "ew-resize" : "grabbing";
    const move = (ev: PointerEvent) => {
      const p = this.toDevice(ev);
      if (onSplit) this.split = THREE.MathUtils.clamp(p.x / view.x, 0, 1);
      else this.pan.copy(pan0).add(p.sub(start));
      this.syncFlat();
    };
    const up = () => {
      this.canvas.removeEventListener("pointermove", move);
      this.canvas.removeEventListener("pointerup", up);
      this.canvas.style.cursor = "";
    };
    this.canvas.addEventListener("pointermove", move);
    this.canvas.addEventListener("pointerup", up);
  };

  private onHover = (e: PointerEvent) => {
    if (this.mode === "3d") return;
    const u = this.flat.uniforms;
    const view = u.view.value as THREE.Vector2;
    const size = u.sizeA.value as THREE.Vector2;
    const p = this.toDevice(e).sub(view.clone().multiplyScalar(0.5)).sub(this.pan).divideScalar(this.zoom);
    let x = p.x + size.x / 2;
    let y = size.y / 2 - p.y;
    if (this.mode === "tile") {
      x = ((x % size.x) + size.x) % size.x;
      y = ((y % size.y) + size.y) % size.y;
    }
    this.pixel = x >= 0 && y >= 0 && x < size.x && y < size.y ? [Math.floor(x), Math.floor(y)] : null;
    if (this.mode === "compare") {
      const near = Math.abs(this.toDevice(e).x - this.split * view.x) < 8 * this.renderer.getPixelRatio();
      this.canvas.style.cursor = near ? "ew-resize" : "";
    }
    this.emitInfo();
  };

  // ---------- rendering ----------

  private resize() {
    const w = Math.max(1, this.container.clientWidth);
    const h = Math.max(1, this.container.clientHeight);
    this.renderer.setSize(w, h, false);
    const dpr = this.renderer.getPixelRatio();
    (this.flat.uniforms.view.value as THREE.Vector2).set(w * dpr, h * dpr);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    if (!this.fitted) this.fit();
    this.syncFlat();
    this.request();
  }

  /** Displayed sRGB color at a client point; renders a frame first since the drawing buffer isn't preserved. */
  sample(clientX: number, clientY: number): [number, number, number] | null {
    const rect = this.canvas.getBoundingClientRect();
    const dpr = this.renderer.getPixelRatio();
    const gl = this.renderer.getContext();
    const x = Math.floor((clientX - rect.left) * dpr);
    const y = Math.floor((rect.bottom - clientY) * dpr);
    if (x < 0 || y < 0 || x >= gl.drawingBufferWidth || y >= gl.drawingBufferHeight) return null;
    if (this.mode === "3d") this.renderer.render(this.scene, this.camera);
    else this.renderer.render(this.flatScene, this.flatCamera);
    const px = new Uint8Array(4);
    gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
    if (px[3] === 0) return null;
    const a = px[3] / 255;
    return [px[0] / a, px[1] / a, px[2] / a];
  }

  private request() {
    if (this.frame || this.disposed) return;
    this.frame = requestAnimationFrame(() => this.draw());
  }

  private draw() {
    this.frame = 0;
    if (this.disposed) return;
    if (this.mode === "3d") {
      this.controls.update();
      this.renderer.render(this.scene, this.camera);
      if (this.spin-- > 0) this.request();
    } else {
      this.renderer.render(this.flatScene, this.flatCamera);
    }
  }
}

function imageSize(t: THREE.Texture | null): THREE.Vector2 {
  const img = t?.image as { width?: number; height?: number } | undefined;
  return new THREE.Vector2(img?.width ?? 1, img?.height ?? 1);
}

/** 16-bit heights (`u32 width, u32 height`, then rows top to bottom) as a half-float texture. */
async function loadRaw16(url: string): Promise<THREE.Texture> {
  const res = await fetch(url);
  if (!res.ok) throw new Error(await res.text());
  const buf = await res.arrayBuffer();
  const [w, h] = new Uint32Array(buf, 0, 2);
  const src = new Uint16Array(buf, 8, w * h);
  const data = new Uint16Array(w * h);
  for (let y = 0; y < h; y++) {
    const row = (h - 1 - y) * w;
    for (let x = 0; x < w; x++) data[y * w + x] = THREE.DataUtils.toHalfFloat(src[row + x] / 65535);
  }
  const t = new THREE.DataTexture(data, w, h, THREE.RedFormat, THREE.HalfFloatType);
  t.magFilter = THREE.LinearFilter;
  t.minFilter = THREE.LinearFilter;
  t.generateMipmaps = false;
  t.needsUpdate = true;
  return t;
}
