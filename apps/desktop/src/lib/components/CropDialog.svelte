<script lang="ts" module>
  type AspectId = "free" | "original" | "1:1" | "2:1" | "3:2" | "4:3" | "16:9" | "custom";

  const ASPECTS: { id: AspectId; label: string; ratio?: [number, number] }[] = [
    { id: "free", label: "Free" },
    { id: "original", label: "Original" },
    { id: "1:1", label: "1:1", ratio: [1, 1] },
    { id: "2:1", label: "2:1", ratio: [2, 1] },
    { id: "3:2", label: "3:2", ratio: [3, 2] },
    { id: "4:3", label: "4:3", ratio: [4, 3] },
    { id: "16:9", label: "16:9", ratio: [16, 9] },
    { id: "custom", label: "Custom" },
  ];

  const POW2 = [64, 128, 256, 512, 1024, 2048, 4096, 8192];
  const HANDLES = ["nw", "n", "ne", "e", "se", "s", "sw", "w"] as const;
  const FIELDS = [["x", "X"], ["y", "Y"], ["w", "Width"], ["h", "Height"]] as const;
  const PAD = 28;
  /** Snapping distance in screen pixels. */
  const SNAP_PX = 8;

  // Kept between openings so a workflow (say, 1:1 at powers of 2) sticks for the session.
  const prefs = $state({ aspect: "free" as AspectId, portrait: false, custom: [1, 1] as [number, number], snap: true, pow2: false });

  const isPow2 = (n: number) => n > 0 && (n & (n - 1)) === 0;

  /** The power of two nearest to `v` (in log scale) that is at most `max`. */
  function pow2Fit(v: number, max: number): number {
    let p = 2 ** Math.round(Math.log2(Math.max(1, v)));
    while (p > max && p > 1) p /= 2;
    return p;
  }

  function gcd(a: number, b: number): number {
    return b ? gcd(b, a % b) : a;
  }

  function ratioLabel(w: number, h: number): string {
    const g = gcd(w, h);
    return w / g <= 32 && h / g <= 32 ? `${w / g}:${h / g}` : `${(w / h).toFixed(2)}:1`;
  }
</script>

<script lang="ts">
  import { app } from "../store.svelte";
  import { mediaUrl } from "../api";
  import { cropOutputSize, cropPixels, type CropParams, type PixelRect } from "../material";
  import Icon from "./Icon.svelte";

  type Drag = {
    mode: "move" | "resize" | "new";
    start: PixelRect;
    px: number;
    py: number;
    ax: number;
    ay: number;
    sx: -1 | 0 | 1;
    sy: -1 | 0 | 1;
    moved: boolean;
  };

  const doc = $derived(app.material);
  const W = $derived(doc?.source.width ?? 1);
  const H = $derived(doc?.source.height ?? 1);

  let rect = $state<PixelRect>({ x: 0, y: 0, w: 1, h: 1 });
  let output = $state(0);
  let drag = $state<Drag | null>(null);
  let guides = $state<{ x: number[]; y: number[] }>({ x: [], y: [] });
  let stage: HTMLDivElement | undefined = $state();
  let sw = $state(0);
  let sh = $state(0);

  const scale = $derived(Math.max(1e-6, Math.min((sw - PAD * 2) / W, (sh - PAD * 2) / H)));
  const ox = $derived((sw - W * scale) / 2);
  const oy = $derived((sh - H * scale) / 2);

  const ratio = $derived.by<number | null>(() => {
    const a = ASPECTS.find((x) => x.id === prefs.aspect)!;
    if (a.id === "free") return null;
    if (a.id === "original") return W / H;
    const [p, q] = a.id === "custom" ? prefs.custom : a.ratio!;
    if (!(p > 0 && q > 0)) return null;
    return prefs.portrait ? q / p : p / q;
  });

  const orientable = $derived(prefs.aspect !== "free" && prefs.aspect !== "original" && prefs.aspect !== "1:1" && !(prefs.aspect === "custom" && prefs.custom[0] === prefs.custom[1]));
  const whole = $derived(rect.x === 0 && rect.y === 0 && rect.w === W && rect.h === H);
  const params = $derived<CropParams>({
    x: rect.x / W,
    y: rect.y / H,
    width: rect.w / W,
    height: rect.h / H,
    output_width: output && rect.w >= rect.h ? output : 0,
    output_height: output && rect.w < rect.h ? output : 0,
  });
  const result = $derived(cropOutputSize(params, rect));

  $effect(() => {
    if (!app.cropOpen || !doc) return;
    const c = doc.crop;
    rect = c ? cropPixels(doc.source.width, doc.source.height, c) : { x: 0, y: 0, w: doc.source.width, h: doc.source.height };
    output = c ? Math.max(c.output_width, c.output_height) : 0;
    drag = null;
  });

  function close() {
    app.cropOpen = false;
  }

  function apply() {
    app.setCrop(whole && !output ? null : { ...params });
    close();
  }

  const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

  /** Snaps `v` to the nearest target within `tol`; returns the value and the target hit. */
  function snapTo(v: number, targets: number[], tol: number): [number, number | null] {
    let best: number | null = null;
    for (const t of targets) if (Math.abs(v - t) <= tol && (best === null || Math.abs(v - t) < Math.abs(v - best))) best = t;
    return best === null ? [v, null] : [best, best];
  }

  /** A rectangle of size w × h centred on (cx, cy), moved inside the image. */
  function centred(w: number, h: number, cx: number, cy: number): PixelRect {
    const iw = clamp(Math.round(w), 1, W);
    const ih = clamp(Math.round(h), 1, H);
    return { x: clamp(Math.round(cx - iw / 2), 0, W - iw), y: clamp(Math.round(cy - ih / 2), 0, H - ih), w: iw, h: ih };
  }

  /** The largest w × h with ratio `r` that fits inside maxW × maxH, as powers of two when that's on. */
  function fitRatio(w: number, h: number, r: number | null, maxW: number, maxH: number): [number, number] {
    if (r) {
      const k = Math.min(1, maxW / w, maxH / h);
      [w, h] = [w * k, h * k];
    } else [w, h] = [Math.min(w, maxW), Math.min(h, maxH)];
    if (prefs.pow2) {
      if (r && w >= h) {
        w = pow2Fit(w, Math.min(maxW, maxH * r));
        h = w / r;
      } else if (r) {
        h = pow2Fit(h, Math.min(maxH, maxW / r));
        w = h * r;
      } else [w, h] = [pow2Fit(w, maxW), pow2Fit(h, maxH)];
    }
    return [w, h];
  }

  /** Re-shape the current crop to the locked ratio and size rules, keeping its centre and area. */
  function conform() {
    const r = ratio;
    const cx = rect.x + rect.w / 2;
    const cy = rect.y + rect.h / 2;
    let [w, h] = r ? [Math.sqrt(rect.w * rect.h * r), Math.sqrt((rect.w * rect.h) / r)] : [rect.w, rect.h];
    [w, h] = fitRatio(w, h, r, W, H);
    rect = centred(w, h, cx, cy);
  }

  function setAspect(id: AspectId) {
    prefs.aspect = id;
    conform();
  }

  function flip() {
    prefs.portrait = !prefs.portrait;
    conform();
  }

  function setPow2(on: boolean) {
    prefs.pow2 = on;
    if (on) conform();
  }

  /** A power-of-two crop with the locked ratio (square when free), on the current centre. */
  function presetSize(n: number): [number, number] {
    const r = ratio ?? 1;
    return r >= 1 ? [n, Math.round(n / r)] : [Math.round(n * r), n];
  }

  function applySize(n: number) {
    const [w, h] = presetSize(n);
    if (prefs.aspect === "free") prefs.aspect = "1:1";
    rect = centred(w, h, rect.x + rect.w / 2, rect.y + rect.h / 2);
  }

  function largest() {
    const [w, h] = fitRatio(W, H, ratio, W, H);
    rect = centred(w, h, W / 2, H / 2);
  }

  function centre() {
    rect = centred(rect.w, rect.h, W / 2, H / 2);
  }

  function reset() {
    prefs.aspect = "free";
    output = 0;
    rect = { x: 0, y: 0, w: W, h: H };
  }

  function setField(key: keyof PixelRect, value: number) {
    if (!Number.isFinite(value)) return;
    const v = Math.round(value);
    const r = { ...rect };
    if (key === "x") r.x = clamp(v, 0, W - r.w);
    else if (key === "y") r.y = clamp(v, 0, H - r.h);
    else if (key === "w") {
      r.w = clamp(v, 1, W - r.x);
      if (ratio) r.h = clamp(Math.round(r.w / ratio), 1, H - r.y);
    } else {
      r.h = clamp(v, 1, H - r.y);
      if (ratio) r.w = clamp(Math.round(r.h * ratio), 1, W - r.x);
    }
    rect = r;
  }

  function toSource(e: PointerEvent): { x: number; y: number } {
    const b = stage!.getBoundingClientRect();
    return { x: (e.clientX - b.left - ox) / scale, y: (e.clientY - b.top - oy) / scale };
  }

  function onDown(e: PointerEvent) {
    if (e.button !== 0 || !stage) return;
    const p = toSource(e);
    const handle = (e.target as HTMLElement).dataset.handle;
    const start = { ...rect };
    if (handle) {
      const sx = handle.includes("e") ? 1 : handle.includes("w") ? -1 : 0;
      const sy = handle.includes("s") ? 1 : handle.includes("n") ? -1 : 0;
      drag = { mode: "resize", start, px: p.x, py: p.y, ax: sx > 0 ? rect.x : rect.x + rect.w, ay: sy > 0 ? rect.y : rect.y + rect.h, sx, sy, moved: false };
    } else if (p.x >= rect.x && p.x <= rect.x + rect.w && p.y >= rect.y && p.y <= rect.y + rect.h) {
      drag = { mode: "move", start, px: p.x, py: p.y, ax: 0, ay: 0, sx: 0, sy: 0, moved: false };
    } else {
      const ax = clamp(Math.round(p.x), 0, W - 1);
      const ay = clamp(Math.round(p.y), 0, H - 1);
      drag = { mode: "new", start: { x: ax, y: ay, w: 1, h: 1 }, px: p.x, py: p.y, ax, ay, sx: 1, sy: 1, moved: false };
    }
    stage.setPointerCapture(e.pointerId);
    e.preventDefault();
  }

  function onMove(e: PointerEvent) {
    const d = drag;
    if (!d) return;
    const p = toSource(e);
    if (!d.moved && Math.hypot((p.x - d.px) * scale, (p.y - d.py) * scale) < 3) return;
    d.moved = true;
    const tol = SNAP_PX / scale;
    const snapping = prefs.snap && !e.ctrlKey;
    const xs = [0, W / 2, W];
    const ys = [0, H / 2, H];
    const g = { x: [] as number[], y: [] as number[] };

    if (d.mode === "move") {
      const { w, h } = d.start;
      let x = d.start.x + p.x - d.px;
      let y = d.start.y + p.y - d.py;
      if (snapping) {
        const pick = (pos: number, size: number, targets: number[], out: number[]) => {
          let best: [number, number] | null = null;
          for (const off of [0, size / 2, size]) {
            const [v, t] = snapTo(pos + off, targets, tol);
            if (t !== null && (!best || Math.abs(v - off - pos) < Math.abs(best[0] - pos))) best = [v - off, t];
          }
          if (best) out.push(best[1]);
          return best ? best[0] : pos;
        };
        x = pick(x, w, xs, g.x);
        y = pick(y, h, ys, g.y);
      }
      rect = { x: clamp(Math.round(x), 0, W - w), y: clamp(Math.round(y), 0, H - h), w, h };
      guides = g;
      return;
    }

    if (d.mode === "new") {
      d.sx = p.x < d.ax ? -1 : 1;
      d.sy = p.y < d.ay ? -1 : 1;
    }
    const { sx, sy, ax, ay, start } = d;
    const r = ratio ?? (e.shiftKey ? (d.mode === "new" ? 1 : start.w / start.h) : null);
    let w = sx ? Math.max(1, (p.x - ax) * sx) : start.w;
    let h = sy ? Math.max(1, (p.y - ay) * sy) : start.h;
    let snappedX = false;
    let snappedY = false;
    if (snapping) {
      if (sx) {
        const [v, t] = snapTo(ax + sx * w, xs, tol);
        if (t !== null) [w, snappedX] = [Math.max(1, (v - ax) * sx), true];
      }
      if (sy) {
        const [v, t] = snapTo(ay + sy * h, ys, tol);
        if (t !== null) [h, snappedY] = [Math.max(1, (v - ay) * sy), true];
      }
    }
    const cx = start.x + start.w / 2;
    const cy = start.y + start.h / 2;
    const maxW = sx > 0 ? W - ax : sx < 0 ? ax : r ? 2 * Math.min(cx, W - cx) : W;
    const maxH = sy > 0 ? H - ay : sy < 0 ? ay : r ? 2 * Math.min(cy, H - cy) : H;
    if (r) {
      if (sx && sy) {
        if (snappedX !== snappedY) [w, h] = snappedX ? [w, w / r] : [h * r, h];
        else if (w / h > r) h = w / r;
        else w = h * r;
      } else if (sx) h = w / r;
      else w = h * r;
    }
    [w, h] = fitRatio(w, h, r, maxW, maxH);
    const iw = clamp(Math.round(w), 1, Math.max(1, Math.floor(maxW)));
    const ih = clamp(Math.round(h), 1, Math.max(1, Math.floor(maxH)));
    const x = sx > 0 ? ax : sx < 0 ? ax - iw : r ? clamp(Math.round(cx - iw / 2), 0, W - iw) : start.x;
    const y = sy > 0 ? ay : sy < 0 ? ay - ih : r ? clamp(Math.round(cy - ih / 2), 0, H - ih) : start.y;
    rect = { x, y, w: iw, h: ih };
    if (snappedX) g.x.push(sx > 0 ? x + iw : x);
    if (snappedY) g.y.push(sy > 0 ? y + ih : y);
    guides = g;
  }

  function onUp(e: PointerEvent) {
    if (!drag) return;
    stage?.releasePointerCapture(e.pointerId);
    drag = null;
    guides = { x: [], y: [] };
  }

  function onKey(e: KeyboardEvent) {
    if (!app.cropOpen) return;
    const typing = (e.target as HTMLElement).closest("input, select, textarea");
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey || !typing)) {
      e.preventDefault();
      apply();
    } else if (!typing && e.key.startsWith("Arrow")) {
      e.preventDefault();
      const step = e.shiftKey ? 10 : 1;
      const dx = e.key === "ArrowLeft" ? -step : e.key === "ArrowRight" ? step : 0;
      const dy = e.key === "ArrowUp" ? -step : e.key === "ArrowDown" ? step : 0;
      rect = { ...rect, x: clamp(rect.x + dx, 0, W - rect.w), y: clamp(rect.y + dy, 0, H - rect.h) };
    }
  }
</script>

<svelte:window onkeydown={onKey} />

{#if app.cropOpen && doc}
  <div class="scrim" role="presentation" onclick={close}></div>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Crop source">
    <header>
      <div>
        <h2>Crop source</h2>
        <p class="faint">{doc.source.name}, {W} × {H}. Every map is made from the cropped image.</p>
      </div>
      <button class="btn ghost icon" onclick={close} aria-label="Close"><Icon name="x" /></button>
    </header>

    <div class="main">
      <div
        class="stage"
        class:dragging={!!drag}
        bind:this={stage}
        bind:clientWidth={sw}
        bind:clientHeight={sh}
        role="application"
        aria-label="Crop area. Drag to draw, move or resize. Arrow keys nudge."
        onpointerdown={onDown}
        onpointermove={onMove}
        onpointerup={onUp}
        onpointercancel={onUp}
      >
        {#if sw > 0}
          <img src={mediaUrl(`src/${doc.source.id}`)} alt="" draggable="false" style:left="{ox}px" style:top="{oy}px" style:width="{W * scale}px" style:height="{H * scale}px" />
          <div class="bounds" style:left="{ox}px" style:top="{oy}px" style:width="{W * scale}px" style:height="{H * scale}px"></div>
          <div class="crop" class:moving={drag?.mode === "move"} style:left="{ox + rect.x * scale}px" style:top="{oy + rect.y * scale}px" style:width="{rect.w * scale}px" style:height="{rect.h * scale}px">
            <span class="third v1"></span><span class="third v2"></span><span class="third h1"></span><span class="third h2"></span>
            {#each HANDLES as h (h)}
              <span class="handle {h}" data-handle={h}></span>
            {/each}
            <span class="size">{rect.w} × {rect.h}</span>
          </div>
          {#each guides.x as gx (gx)}
            <span class="guide vertical" style:left="{ox + gx * scale}px" style:top="{oy}px" style:height="{H * scale}px"></span>
          {/each}
          {#each guides.y as gy (gy)}
            <span class="guide horizontal" style:top="{oy + gy * scale}px" style:left="{ox}px" style:width="{W * scale}px"></span>
          {/each}
        {/if}
      </div>

      <div class="side scroll">
        <section>
          <h3 class="section-title">Aspect ratio</h3>
          <div class="chips">
            {#each ASPECTS as a (a.id)}
              <button class:on={prefs.aspect === a.id} aria-pressed={prefs.aspect === a.id} onclick={() => setAspect(a.id)} title={a.id === "original" ? `${ratioLabel(W, H)}, the source's shape` : a.id === "free" ? "Any shape. Hold Shift while dragging to keep the current shape." : undefined}>{a.label}</button>
            {/each}
          </div>
          {#if prefs.aspect === "custom"}
            <div class="ratio">
              <input type="number" min="1" step="1" value={prefs.custom[0]} aria-label="Ratio width" onchange={(e) => { prefs.custom = [Math.max(1, +e.currentTarget.value || 1), prefs.custom[1]]; conform(); }} />
              <span>:</span>
              <input type="number" min="1" step="1" value={prefs.custom[1]} aria-label="Ratio height" onchange={(e) => { prefs.custom = [prefs.custom[0], Math.max(1, +e.currentTarget.value || 1)]; conform(); }} />
            </div>
          {/if}
          <div class="segmented" role="radiogroup" aria-label="Orientation">
            <button role="radio" aria-checked={!prefs.portrait} class:on={!prefs.portrait} disabled={!orientable} onclick={() => prefs.portrait && flip()}>Landscape</button>
            <button role="radio" aria-checked={prefs.portrait} class:on={prefs.portrait} disabled={!orientable} onclick={() => !prefs.portrait && flip()}>Portrait</button>
          </div>
        </section>

        <section>
          <h3 class="section-title">Power-of-two size</h3>
          <div class="chips">
            {#each POW2 as n (n)}
              {@const [pw, ph] = presetSize(n)}
              <button class:on={rect.w === pw && rect.h === ph} disabled={pw > W || ph > H} onclick={() => applySize(n)} title={pw > W || ph > H ? `${pw} × ${ph} is larger than the image` : `${pw} × ${ph}`}>{n}</button>
            {/each}
          </div>
          <label class="check">
            <input type="checkbox" checked={prefs.pow2} onchange={(e) => setPow2(e.currentTarget.checked)} />
            <span>Keep sides at powers of two while dragging</span>
          </label>
        </section>

        <section>
          <h3 class="section-title">Region</h3>
          <div class="fields">
            {#each FIELDS as [key, label] (key)}
              <label>
                <span>{label}</span>
                <input type="number" step="1" min={key === "w" || key === "h" ? 1 : 0} value={rect[key]} onchange={(e) => setField(key, +e.currentTarget.value)} />
              </label>
            {/each}
          </div>
          <div class="row">
            <button class="btn small" onclick={centre} title="Centre the crop in the image">Centre</button>
            <button class="btn small" onclick={largest} title="The largest crop with this aspect ratio">Largest</button>
            <button class="btn small" onclick={reset} title="Use the whole image">Whole image</button>
          </div>
          <label class="check">
            <input type="checkbox" bind:checked={prefs.snap} />
            <span>Snap to the image edges and centre <span class="faint">(hold Ctrl to drag freely)</span></span>
          </label>
        </section>

        <section>
          <h3 class="section-title">Output</h3>
          <select value={output} aria-label="Output size" onchange={(e) => (output = +e.currentTarget.value)}>
            <option value={0}>Crop size, no resampling</option>
            {#each POW2 as n (n)}
              <option value={n}>Resample to {n} px</option>
            {/each}
          </select>
          <p class="help">
            {#if output}
              The longer side is resampled to {output} px. Small photos can still make full-size textures.
            {:else}
              Maps are made at the cropped size.
            {/if}
            Batch runs crop the same region of each image, in proportion to its size.
          </p>
        </section>
      </div>
    </div>

    <footer>
      <button class="btn ghost" onclick={reset}><Icon name="reset" size={14} /> Reset</button>
      <span class="summary">
        <span>{rect.w} × {rect.h} at {rect.x}, {rect.y}</span>
        <span class="faint">{ratioLabel(rect.w, rect.h)}</span>
        {#if output}<span>→ {result.width} × {result.height}</span>{/if}
        {#if isPow2(result.width) && isPow2(result.height)}<span class="ok" title="Both sides are powers of two"><Icon name="check" size={12} /> Power of two</span>{/if}
      </span>
      <button class="btn" onclick={close}>Cancel</button>
      <button class="btn primary" onclick={apply}>{whole && !output ? (doc.crop ? "Remove crop" : "Keep whole image") : "Apply crop"} <span class="kbd">Enter</span></button>
    </footer>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.35);
    z-index: 60;
  }

  .dialog {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(1180px, calc(100vw - 40px));
    height: calc(100vh - 80px);
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    box-shadow: var(--shadow);
    z-index: 61;
    overflow: hidden;
  }

  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px 10px;
    border-bottom: 1px solid var(--line);
  }

  h2 {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 600;
  }

  header p {
    margin: 2px 0 0;
    font-size: var(--fs-meta);
  }

  .main {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: 1fr 280px;
  }

  .stage {
    position: relative;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    background: radial-gradient(ellipse at 50% 40%, var(--stage-1), var(--stage-2));
    cursor: crosshair;
    touch-action: none;
    user-select: none;
  }

  .stage img,
  .bounds {
    position: absolute;
  }

  .stage img {
    pointer-events: none;
  }

  .bounds {
    box-shadow: 0 0 0 1px var(--line-strong);
    pointer-events: none;
  }

  .crop {
    position: absolute;
    box-shadow:
      0 0 0 1px rgba(255, 255, 255, 0.9),
      0 0 0 9999px rgba(0, 0, 0, 0.55);
    cursor: move;
  }

  .third {
    position: absolute;
    background: rgba(255, 255, 255, 0.28);
    opacity: 0;
    transition: opacity 120ms var(--ease);
    pointer-events: none;
  }

  .dragging .third {
    opacity: 1;
  }

  .third.v1,
  .third.v2 {
    top: 0;
    bottom: 0;
    width: 1px;
  }

  .third.v1 {
    left: 33.333%;
  }

  .third.v2 {
    left: 66.666%;
  }

  .third.h1,
  .third.h2 {
    left: 0;
    right: 0;
    height: 1px;
  }

  .third.h1 {
    top: 33.333%;
  }

  .third.h2 {
    top: 66.666%;
  }

  .handle {
    position: absolute;
    width: 10px;
    height: 10px;
    margin: -5px 0 0 -5px;
    background: #fff;
    border: 1px solid rgba(0, 0, 0, 0.6);
    border-radius: 2px;
  }

  .handle.nw { left: 0; top: 0; cursor: nwse-resize; }
  .handle.n { left: 50%; top: 0; cursor: ns-resize; }
  .handle.ne { left: 100%; top: 0; cursor: nesw-resize; }
  .handle.e { left: 100%; top: 50%; cursor: ew-resize; }
  .handle.se { left: 100%; top: 100%; cursor: nwse-resize; }
  .handle.s { left: 50%; top: 100%; cursor: ns-resize; }
  .handle.sw { left: 0; top: 100%; cursor: nesw-resize; }
  .handle.w { left: 0; top: 50%; cursor: ew-resize; }

  .size {
    position: absolute;
    left: 50%;
    bottom: 8px;
    transform: translateX(-50%);
    padding: 1px 6px;
    border-radius: var(--radius-s);
    background: rgba(0, 0, 0, 0.6);
    color: #fff;
    font-size: var(--fs-meta);
    white-space: nowrap;
    pointer-events: none;
  }

  .guide {
    position: absolute;
    background: var(--accent);
    pointer-events: none;
  }

  .guide.vertical {
    width: 1px;
    margin-left: -0.5px;
  }

  .guide.horizontal {
    height: 1px;
    margin-top: -0.5px;
  }

  .side {
    min-height: 0;
    padding: 6px 16px 16px;
    border-left: 1px solid var(--line);
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 0;
  }

  section + section {
    border-top: 1px solid var(--line);
  }

  section h3 {
    margin: 0;
  }

  .chips {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 4px;
  }

  .chips button {
    padding: 4px 0;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    background: var(--raised);
    color: var(--muted);
    font-size: var(--fs-label);
  }

  .chips button:hover:not(:disabled) {
    color: var(--text);
  }

  .chips button.on {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--text);
    font-weight: 500;
  }

  .chips button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .ratio {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .ratio input {
    flex: 1;
    min-width: 0;
  }

  .segmented {
    display: flex;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    overflow: hidden;
  }

  .segmented button {
    flex: 1;
    border: 0;
    background: var(--raised);
    padding: 4px 8px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .segmented button + button {
    border-left: 1px solid var(--line);
  }

  .segmented button.on {
    background: var(--accent-soft);
    color: var(--text);
    font-weight: 500;
  }

  .segmented button:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .fields {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 6px 8px;
  }

  .fields label {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .fields input {
    width: 100%;
    min-width: 0;
  }

  .row {
    display: flex;
    gap: 4px;
  }

  .row .btn {
    flex: 1;
  }

  .small {
    padding: 3px 6px;
    font-size: var(--fs-label);
  }

  .check {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    font-size: var(--fs-label);
    color: var(--muted);
    line-height: 1.45;
    cursor: pointer;
  }

  .check input {
    accent-color: var(--accent);
    margin: 2px 0 0;
  }

  select {
    width: 100%;
  }

  .help {
    margin: 0;
    font-size: var(--fs-label);
    color: var(--muted);
    line-height: 1.5;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 16px;
    border-top: 1px solid var(--line);
  }

  .summary {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 12px;
    margin-right: 8px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .summary .ok {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--ok);
  }
</style>
