/** Screen color picking: the native EyeDropper (whole display) where the webview has it, else an in-window picker. */

export type Rgb = [number, number, number];
type Sampler = (clientX: number, clientY: number) => Rgb | null;

interface NativeEyeDropper {
  open(): Promise<{ sRGBHex: string }>;
}

const samplers = new WeakMap<Element, Sampler>();

/** Lets the in-window picker read pixels from an element it can't sample on its own (e.g. a WebGL canvas). */
export function registerPickSource(el: Element, sample: Sampler): () => void {
  samplers.set(el, sample);
  return () => samplers.delete(el);
}

export function toHex([r, g, b]: Rgb): string {
  return "#" + [r, g, b].map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("");
}

/** Resolves to `#rrggbb`, or null when the user cancels. */
export async function pickColor(): Promise<string | null> {
  const Native = (window as unknown as { EyeDropper?: new () => NativeEyeDropper }).EyeDropper;
  if (Native) {
    try {
      const hex = (await new Native().open()).sRGBHex;
      return hex.startsWith("#") ? hex.slice(0, 7).toLowerCase() : null;
    } catch (e) {
      if ((e as DOMException)?.name === "AbortError") return null;
    }
  }
  return pickInWindow();
}

const images = new Map<string, Promise<ImageData | null>>();

function imageData(src: string): Promise<ImageData | null> {
  let p = images.get(src);
  if (!p) {
    p = new Promise((resolve) => {
      const img = new Image();
      img.crossOrigin = "anonymous";
      img.onload = () => {
        try {
          const c = document.createElement("canvas");
          c.width = img.naturalWidth;
          c.height = img.naturalHeight;
          const ctx = c.getContext("2d", { willReadFrequently: true })!;
          ctx.drawImage(img, 0, 0);
          resolve(ctx.getImageData(0, 0, c.width, c.height));
        } catch {
          resolve(null);
        }
      };
      img.onerror = () => resolve(null);
      img.src = src;
    });
    images.set(src, p);
    if (images.size > 64) images.delete(images.keys().next().value!);
  }
  return p;
}

/** Image pixel under a client point, honouring `object-fit` (fill, contain, cover). */
function sampleImage(img: HTMLImageElement, data: ImageData, x: number, y: number): Rgb | null {
  const r = img.getBoundingClientRect();
  const fit = getComputedStyle(img).objectFit;
  let sx = r.width / data.width;
  let sy = r.height / data.height;
  if (fit === "contain" || fit === "cover") sx = sy = (fit === "contain" ? Math.min : Math.max)(sx, sy);
  const u = Math.floor((x - r.left - (r.width - data.width * sx) / 2) / sx);
  const v = Math.floor((y - r.top - (r.height - data.height * sy) / 2) / sy);
  if (u < 0 || v < 0 || u >= data.width || v >= data.height) return null;
  const i = (v * data.width + u) * 4;
  return [data.data[i], data.data[i + 1], data.data[i + 2]];
}

async function sampleAt(overlay: Element, x: number, y: number): Promise<Rgb | null> {
  for (const el of document.elementsFromPoint(x, y)) {
    if (el === overlay || overlay.contains(el)) continue;
    const s = samplers.get(el);
    if (s) return s(x, y);
    if (el instanceof HTMLImageElement && el.currentSrc) {
      const data = await imageData(el.currentSrc);
      if (data) return sampleImage(el, data, x, y);
    }
    if (el instanceof HTMLCanvasElement) continue;
    const bg = getComputedStyle(el).backgroundColor.match(/[\d.]+/g)?.map(Number);
    if (bg && (bg.length < 4 || bg[3] > 0)) return [bg[0], bg[1], bg[2]];
  }
  return null;
}

function pickInWindow(): Promise<string | null> {
  return new Promise((resolve) => {
    const overlay = document.createElement("div");
    overlay.style.cssText = "position:fixed;inset:0;z-index:2147483647;cursor:crosshair;";
    const chip = document.createElement("div");
    chip.style.cssText =
      "position:fixed;pointer-events:none;display:none;align-items:center;gap:6px;padding:3px 8px 3px 3px;border-radius:6px;" +
      "background:var(--panel);border:1px solid var(--line-strong);color:var(--text);font:var(--fs-meta)/1.2 ui-monospace,monospace;box-shadow:0 4px 14px #0006;";
    const swatch = document.createElement("span");
    swatch.style.cssText = "width:18px;height:18px;border-radius:4px;border:1px solid var(--line-strong);";
    const label = document.createElement("span");
    chip.append(swatch, label);
    overlay.append(chip);
    document.body.append(overlay);

    let last: Rgb | null = null;
    let seq = 0;
    const update = async (e: PointerEvent) => {
      const n = ++seq;
      const c = await sampleAt(overlay, e.clientX, e.clientY);
      if (n !== seq) return;
      last = c;
      chip.style.display = c ? "flex" : "none";
      chip.style.left = `${Math.min(e.clientX + 16, window.innerWidth - 110)}px`;
      chip.style.top = `${Math.min(e.clientY + 16, window.innerHeight - 30)}px`;
      if (c) {
        swatch.style.background = toHex(c);
        label.textContent = toHex(c);
      }
    };
    const finish = (hex: string | null) => {
      overlay.remove();
      window.removeEventListener("keydown", onKey, true);
      resolve(hex);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      finish(null);
    };
    overlay.addEventListener("pointermove", update);
    overlay.addEventListener("pointerdown", async (e) => {
      e.preventDefault();
      if (e.button !== 0) return finish(null);
      await update(e);
      finish(last ? toHex(last) : null);
    });
    overlay.addEventListener("contextmenu", (e) => e.preventDefault());
    window.addEventListener("keydown", onKey, true);
  });
}
