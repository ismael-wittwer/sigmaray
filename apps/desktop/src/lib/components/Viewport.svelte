<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { app, type Channel, type Env, type Shape, type ViewMode } from "../store.svelte";
  import { api, mediaUrl } from "../api";
  import { ViewportRenderer, type BallKind, type TexSlot, type ViewInfo } from "../viewport/renderer";
  import { registerPickSource } from "../eyedropper";
  import type { ImageView, ValueView } from "../types";
  import Icon from "./Icon.svelte";

  let container: HTMLElement;
  let canvas: HTMLCanvasElement;
  let r: ViewportRenderer | null = $state(null);
  let info = $state<ViewInfo>({ zoom: 1, width: 0, height: 0, pixel: null });
  let glError = $state<string | null>(null);
  let unregisterPick = () => {};

  const MODES: { id: ViewMode; label: string; key: string }[] = [
    { id: "2d", label: "2D", key: "1" },
    { id: "3d", label: "3D", key: "2" },
    { id: "tile", label: "Tile", key: "3" },
    { id: "compare", label: "Compare", key: "4" },
  ];
  const CHANNELS: { id: Channel; label: string }[] = [
    { id: "rgba", label: "RGB" },
    { id: "r", label: "R" },
    { id: "g", label: "G" },
    { id: "b", label: "B" },
    { id: "a", label: "A" },
  ];
  const SHAPES: { id: Shape; label: string }[] = [
    { id: "sphere", label: "Sphere" },
    { id: "plane", label: "Plane" },
    { id: "cube", label: "Cube" },
    { id: "rounded", label: "Rounded cube" },
    { id: "mesh", label: "Low-poly mesh" },
  ];
  const ENVS: { id: Env; label: string }[] = [
    { id: "studio", label: "Studio" },
    { id: "overcast", label: "Overcast" },
    { id: "dusk", label: "Dusk" },
    { id: "custom", label: "HDRI file…" },
  ];

  const BALLS: { id: BallKind; label: string }[] = [
    { id: "chrome", label: "Chrome ball" },
    { id: "matte", label: "Matte ball" },
    { id: "none", label: "No ball" },
  ];

  const bake = $derived(app.workspace === "bake");
  const sky = $derived(app.workspace === "sky");
  const doc = $derived(app.material);
  const hasContent = $derived(bake ? !!app.bake.low : sky ? !!app.sky.doc : !!doc);
  const v = $derived(app.view);
  const current = $derived(app.currentResult());
  const busy = $derived(app.jobs.some((j) => ["preview", "refine", "bake", "sky-preview", "sky-refine"].includes(j.tag)));

  function img(view: ValueView | undefined): ImageView | null {
    return view && view.type === "image" ? view : null;
  }

  function slot(view: ValueView | undefined | null): TexSlot | null {
    const i = img(view ?? undefined);
    // Display PNGs of colour images are sRGB-encoded whether the engine holds them linear or sRGB.
    return i ? { url: mediaUrl(i.path), srgb: i.color_space !== "non_color" } : null;
  }

  function result(key: string): ValueView | undefined {
    return (bake ? app.bakeResults : app.results)[key]?.view;
  }

  /** The image in the flat views: the selected result, or the source while nothing is computed. */
  const flatA = $derived.by<TexSlot | null>(() => {
    if (current) return slot(current.view);
    const src = sky ? app.sky.doc?.source : bake ? undefined : doc?.source;
    if (src) return { url: mediaUrl(`src/${src.id}`), srgb: src.color_space !== "non_color" };
    return null;
  });

  const overlay = $derived.by<TexSlot | null>(() => {
    if (bake && v.rayMiss) return slot(result("bake.ray_miss"));
    if (!bake && !sky && v.mode === "tile" && v.heatmap) return slot(result("check.heatmap"));
    return null;
  });

  const channelIndex = $derived(["rgba", "r", "g", "b", "a"].indexOf(v.channel));

  $effect(() => {
    if (!r) return;
    r.setMode(v.mode);
  });

  $effect(() => {
    r?.setTheme(app.theme === "dark");
  });

  $effect(() => {
    if (!r) return;
    r.setFlat({
      a: flatA,
      b: v.mode === "compare" && v.compare ? slot(v.compare.view) : null,
      overlay,
      overlayColor: bake ? [1, 0.25, 0.3] : [1, 0.55, 0.15],
      overlayAmount: overlay ? 0.85 : 0,
      channel: channelIndex,
      tileGrid: v.grid,
    });
  });

  $effect(() => {
    if (!r) return;
    const meshUrl = app.bake.low ? mediaUrl(`mesh/${app.bake.low.id}`) : null;
    const shape = sky || (v.shape === "mesh" && !meshUrl) ? "sphere" : v.shape;
    void r.setShape(shape, shape === "mesh" ? meshUrl : null);
  });

  $effect(() => {
    if (!r) return;
    void r.setSky(sky ? app.sky.panorama() : null, v.ball);
  });

  $effect(() => {
    if (!r) return;
    if (bake) {
      r.setMaterial({
        albedo: null,
        normal: slot(result("bake.normal")),
        roughness: null,
        metallic: null,
        ao: slot(result("bake.ao")),
        displacement: null,
        normalFlipY: app.bake.params.normal_format === "directx",
        displacementScale: 0,
        repeat: 1,
      });
      return;
    }
    if (!doc) return;
    const src = doc.tiling.enabled ? result("tiling.image") : doc.crop ? result("crop.image") : undefined;
    const disp = img(result("displacement.displacement")) ?? img(result("height.height"));
    r.setMaterial({
      albedo: slot(result("albedo.albedo")) ?? slot(src) ?? { url: mediaUrl(`src/${doc.source.id}`), srgb: true },
      normal: slot(result("normal.normal")),
      roughness: slot(result("roughness.roughness")),
      metallic: slot(result("metallic.metallic")),
      ao: slot(result("ao.ao")),
      displacement: disp ? mediaUrl(disp.raw) : null,
      normalFlipY: doc.maps.normal.params.format === "directx",
      displacementScale: v.displacement,
      repeat: v.repeat,
    });
  });

  $effect(() => {
    if (!r) return;
    if (v.env !== "custom") void r.setEnvironment(v.env);
    else if (v.envUrl) void r.setEnvironment("custom", v.envUrl);
  });

  onMount(() => {
    try {
      const vr = new ViewportRenderer(canvas, container);
      vr.onInfo = (i) => (info = i);
      vr.onError = (m) => app.addLog("error", m);
      r = vr;
      unregisterPick = registerPickSource(canvas, (x, y) => vr.sample(x, y));
    } catch (e) {
      glError = `WebGL 2 isn't available: ${e}`;
    }
    const keys = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (e.ctrlKey || e.metaKey || e.altKey || t.closest("input, textarea, select, [contenteditable]")) return;
      const m = MODES.find((x) => x.key === e.key);
      if (m) setMode(m.id);
      else if (e.key === "f" || e.key === "F") (v.mode === "3d" ? r?.resetCamera() : r?.fit());
      else if (e.key === "c" && v.mode !== "3d") cycleChannel();
      else if (e.key === "p" && !bake) void app.pinCompare();
    };
    window.addEventListener("keydown", keys);
    return () => {
      window.removeEventListener("keydown", keys);
      unregisterPick();
      r?.dispose();
    };
  });

  function setMode(m: ViewMode) {
    v.mode = m;
    app.savePrefs();
    // The tile view needs the seam check, which only runs when that view is open.
    if (m === "tile" && !bake && !sky) app.schedulePreview(0);
  }

  function cycleChannel() {
    const i = CHANNELS.findIndex((c) => c.id === v.channel);
    v.channel = CHANNELS[(i + 1) % CHANNELS.length].id;
  }

  async function setEnv(e: Env) {
    if (e === "custom") {
      const path = await open({ title: "Choose an HDRI", filters: [{ name: "Radiance HDR", extensions: ["hdr"] }] });
      if (typeof path !== "string") return;
      try {
        v.envUrl = mediaUrl(await api.openFile(path));
      } catch (err) {
        app.showError(err, "Couldn't open the HDRI");
        return;
      }
    }
    v.env = e;
    app.savePrefs();
  }

  function zoomLabel(z: number): string {
    return z >= 10 ? `${Math.round(z)}×` : `${Math.round(z * 100)}%`;
  }

  const meta = $derived.by(() => {
    if (bake) return current ? current.label.charAt(0).toUpperCase() + current.label.slice(1) : "";
    if (sky) return current ? `${current.label}${current.full ? "" : ", preview"}` : app.sky.doc ? "Source" : "";
    if (!doc) return "";
    if (current) return `${current.label}${current.full ? "" : ", preview"}`;
    return app.selected === "source" || app.selected === "tiling" ? "Source" : "Computing…";
  });
</script>

<section class="viewport" bind:this={container}>
  <canvas bind:this={canvas} class:hidden={!hasContent}></canvas>

  {#if glError}
    <div class="center"><p class="muted">{glError}</p></div>
  {:else if !hasContent}
    <div class="center empty">
      {#if bake}
        <div class="drop-hint" data-drop="low">
          <Icon name="mesh" size={28} />
          <h1>Drop a low-poly and a high-poly mesh</h1>
          <p class="muted">OBJ, glTF, GLB, FBX or PLY. The low-poly mesh needs UVs.</p>
          <div class="buttons">
            <button class="btn primary" onclick={() => app.openDialog("mesh", "low")}>Choose low-poly</button>
            <button class="btn" onclick={() => app.openDialog("mesh", "high")}>Choose high-poly</button>
          </div>
        </div>
      {:else if sky}
        <div class="drop-hint">
          <Icon name="globe" size={28} />
          <h1>Drop a panorama or a photo</h1>
          <p class="muted">An equirectangular HDRI, a cube map, a mirror ball or a regular photo. Sigmaray makes it a seamless sky and exports it as an equirect, a cube map or a mirror ball.</p>
          <div class="buttons">
            <button class="btn primary" onclick={() => app.openDialog("image")} disabled={!app.info}><Icon name="open" /> Open image</button>
          </div>
        </div>
      {:else}
        <div class="drop-hint">
          <Icon name="image" size={28} />
          <h1>Drop a photo of a surface</h1>
          <p class="muted">Bricks, bark, fabric, concrete. Sigmaray makes albedo, height, normal, AO, roughness and metallic maps from it, and can make it tile.</p>
          <div class="buttons">
            <button class="btn primary" onclick={() => app.openDialog("image")} disabled={!app.info}><Icon name="open" /> Open image</button>
            <button class="btn" onclick={() => app.setWorkspace("bake")}><Icon name="mesh" /> Bake meshes instead</button>
          </div>
          <p class="faint keys"><span class="kbd">Ctrl O</span> open <span class="kbd">Ctrl K</span> all commands</p>
        </div>
      {/if}
    </div>
  {/if}

  {#if hasContent}
    <div class="bar top-left">
      <div class="seg" role="radiogroup" aria-label="View">
        {#each MODES as m (m.id)}
          <button role="radio" aria-checked={v.mode === m.id} class:on={v.mode === m.id} onclick={() => setMode(m.id)} title="{m.label} view ({m.key})" disabled={m.id === "compare" && bake}>{m.label}</button>
        {/each}
      </div>
      {#if busy}<span class="spinner" title="Working"></span>{/if}
    </div>

    <div class="bar top-right">
      {#if v.mode === "3d" && sky}
        <select value={v.ball} aria-label="Probe ball" title="A ball lit by the sky shows how it lights a scene" onchange={(e) => { v.ball = e.currentTarget.value as BallKind; app.savePrefs(); }}>
          {#each BALLS as b (b.id)}
            <option value={b.id}>{b.label}</option>
          {/each}
        </select>
      {:else if v.mode === "3d"}
        <select value={v.shape} aria-label="Preview shape" onchange={(e) => { v.shape = e.currentTarget.value as Shape; app.savePrefs(); }}>
          {#each SHAPES as s (s.id)}
            <option value={s.id} disabled={s.id === "mesh" && !app.bake.low}>{s.label}</option>
          {/each}
        </select>
        <select value={v.env} aria-label="Lighting" onchange={(e) => void setEnv(e.currentTarget.value as Env)}>
          {#each ENVS as e (e.id)}
            <option value={e.id}>{e.label}</option>
          {/each}
        </select>
        {#if !bake}
          <label class="mini" title="Displacement strength">
            <span>Depth</span>
            <input type="range" min="0" max="0.2" step="0.005" value={v.displacement} oninput={(e) => (v.displacement = +e.currentTarget.value)} onchange={() => app.savePrefs()} />
          </label>
          <label class="mini" title="Texture repeats across the shape">
            <span>Repeat</span>
            <input type="range" min="1" max="6" step="1" value={v.repeat} oninput={(e) => (v.repeat = +e.currentTarget.value)} onchange={() => app.savePrefs()} />
            <span class="num">{v.repeat}</span>
          </label>
        {/if}
      {:else}
        <div class="seg channels" role="radiogroup" aria-label="Channel">
          {#each CHANNELS as c (c.id)}
            <button role="radio" aria-checked={v.channel === c.id} class:on={v.channel === c.id} class="ch-{c.id}" onclick={() => (v.channel = c.id)} title="Show {c.id === 'rgba' ? 'colour' : `the ${c.label} channel`} (C)">{c.label}</button>
          {/each}
        </div>
        {#if v.mode === "tile" && !bake && !sky}
          <button class="btn ghost" class:active={v.heatmap} onclick={() => { v.heatmap = !v.heatmap; app.savePrefs(); }} title="Highlight seams"><Icon name="target" size={14} /> Seams</button>
        {/if}
        {#if v.mode === "tile"}
          <button class="btn ghost" class:active={v.grid} onclick={() => { v.grid = !v.grid; app.savePrefs(); }} title="Outline the tile borders"><Icon name="grid" size={14} /> Grid</button>
        {/if}
        {#if v.mode === "compare" && !bake}
          <button class="btn ghost" onclick={() => app.pinCompare()} disabled={!current} title="Pin the current image to compare against (P)"><Icon name="pin" size={14} /> Pin</button>
        {/if}
        {#if bake && result("bake.ray_miss")}
          <button class="btn ghost" class:active={v.rayMiss} onclick={() => (v.rayMiss = !v.rayMiss)} title="Highlight texels where rays missed the high-poly mesh"><Icon name="target" size={14} /> Ray misses</button>
        {/if}
        <button class="btn ghost" onclick={() => r?.fit()} title="Fit (F)">Fit</button>
        <button class="btn ghost" onclick={() => r?.actualSize()} title="Actual pixels">1:1</button>
      {/if}
    </div>

    {#if v.mode === "tile" && !bake && !sky && app.seamScore !== null}
      <div class="score" class:good={app.seamScore < 1.5} class:bad={app.seamScore >= 2.5}>
        {app.seamScore < 1.5 ? "Tiles seamlessly" : app.seamScore < 2.5 ? "Faint seams" : "Visible seams"} <span class="faint">score {app.seamScore.toFixed(2)}</span>
        {#if app.seamScore >= 1.5 && !doc?.tiling.enabled}
          <button class="link" onclick={() => { app.toggleStep("tiling", true); app.select("tiling"); }}>Make tileable</button>
        {/if}
      </div>
    {/if}

    {#if v.mode === "compare" && !bake}
      <div class="compare-labels">
        <span>{v.compare ? v.compare.label : "Nothing pinned yet. Press P or Pin."}</span>
        <span>{current ? `${current.label}, now` : ""}</span>
      </div>
    {/if}

    <div class="readout">
      <span>{meta}</span>
      {#if v.mode !== "3d" && info.width > 1}
        <span>{info.width} × {info.height}</span>
        <span>{zoomLabel(info.zoom)}</span>
        {#if info.pixel}<span>x {info.pixel[0]}, y {info.pixel[1]}</span>{/if}
      {/if}
    </div>
  {/if}
</section>

<style>
  .viewport {
    position: relative;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    background: radial-gradient(ellipse at 50% 40%, var(--stage-1), var(--stage-2));
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
    touch-action: none;
  }

  canvas.hidden {
    visibility: hidden;
  }

  .center {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    padding: 24px;
  }

  .drop-hint {
    max-width: 440px;
    text-align: center;
    color: var(--muted);
    padding: 40px 32px;
    border-radius: 12px;
    border: 1px dashed var(--line-strong);
  }

  .drop-hint:global(.drop-target) {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .drop-hint h1 {
    margin: 14px 0 8px;
    font-size: var(--fs-lead);
    font-weight: 600;
    color: var(--text);
  }

  .drop-hint p {
    margin: 0;
    line-height: 1.55;
  }

  .buttons {
    display: flex;
    justify-content: center;
    gap: 8px;
    margin-top: 20px;
  }

  .keys {
    margin-top: 18px !important;
    font-size: var(--fs-meta);
    display: flex;
    justify-content: center;
    align-items: center;
    gap: 6px;
  }

  .keys .kbd + .kbd {
    margin-left: 10px;
  }

  .bar {
    position: absolute;
    top: 10px;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .top-left {
    left: 10px;
  }

  .top-right {
    right: 10px;
  }

  .seg {
    display: flex;
    background: color-mix(in srgb, var(--panel) 88%, transparent);
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    padding: 2px;
    backdrop-filter: blur(6px);
  }

  .seg button {
    border: 0;
    background: none;
    color: var(--muted);
    padding: 3px 10px;
    border-radius: var(--radius-s);
    font-size: var(--fs-label);
    font-weight: 500;
  }

  .seg button:hover:not(:disabled) {
    color: var(--text);
  }

  .seg button.on {
    background: var(--raised);
    color: var(--text);
    box-shadow: 0 0 0 1px var(--line-strong);
  }

  .seg button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .channels button {
    padding: 3px 7px;
    min-width: 26px;
  }

  .channels .ch-r.on {
    color: var(--ch-r);
  }

  .channels .ch-g.on {
    color: var(--ch-g);
  }

  .channels .ch-b.on {
    color: var(--ch-b);
  }

  .bar select,
  .bar .btn,
  .mini {
    background: color-mix(in srgb, var(--panel) 88%, transparent);
    backdrop-filter: blur(6px);
    border: 1px solid var(--line);
    font-size: var(--fs-label);
  }

  .bar .btn {
    padding: 3px 8px;
  }

  .bar .btn.active {
    color: var(--accent);
    border-color: var(--accent);
  }

  .mini {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 8px;
    border-radius: var(--radius-s);
    color: var(--muted);
  }

  .mini input {
    width: 70px;
    accent-color: var(--accent);
  }

  .mini .num {
    min-width: 8px;
    color: var(--text);
  }

  .spinner {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid var(--line-strong);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .score {
    position: absolute;
    top: 48px;
    left: 10px;
    padding: 4px 10px;
    border-radius: var(--radius-m);
    background: color-mix(in srgb, var(--panel) 88%, transparent);
    border: 1px solid var(--line);
    font-size: var(--fs-label);
    display: flex;
    gap: 8px;
  }

  .score.good {
    color: var(--ok);
  }

  .score.bad {
    color: var(--warn);
  }

  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: var(--fs-label);
  }

  .compare-labels {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 34px;
    display: flex;
    justify-content: space-around;
    pointer-events: none;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .compare-labels span {
    padding: 2px 8px;
    border-radius: var(--radius-s);
    background: color-mix(in srgb, var(--panel) 80%, transparent);
  }

  .compare-labels span:empty {
    display: none;
  }

  .readout {
    position: absolute;
    left: 10px;
    bottom: 8px;
    display: flex;
    gap: 14px;
    font-size: var(--fs-meta);
    color: var(--muted);
    pointer-events: none;
    text-shadow: 0 1px 2px var(--stage-2);
  }
</style>
