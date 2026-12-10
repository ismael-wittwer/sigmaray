<script lang="ts">
  import { app, type MeshSlot } from "../store.svelte";
  import { thumbUrl } from "../api";
  import Icon from "./Icon.svelte";

  const SLOTS: { slot: MeshSlot; label: string; hint: string }[] = [
    { slot: "low", label: "Low-poly", hint: "The game mesh with UVs. Maps are baked into its UV layout." },
    { slot: "high", label: "High-poly", hint: "The detailed sculpt the detail comes from." },
    { slot: "cage", label: "Cage", hint: "Optional. A pushed-out copy of the low-poly mesh that controls where rays start." },
  ];

  const b = $derived(app.bake);
  const job = $derived(app.jobs.find((j) => j.tag === "bake"));
  const exporting = $derived(app.jobs.some((j) => j.tag === "bake-export"));
  const report = $derived(app.bakeReport);
  const maps = $derived(Object.entries(app.bakeResults).filter(([k, r]) => r.view.type === "image" && k !== "bake.ray_miss"));
  const chosen = $derived((b.params.maps as string[] | undefined) ?? []);

  function pct(x: number): string {
    return x < 0.001 && x > 0 ? "<0.1%" : `${(x * 100).toFixed(x < 0.1 ? 1 : 0)}%`;
  }

  const LABELS: Record<string, string> = {
    normal: "Normal",
    object_normal: "Object-space normal",
    ao: "Ambient occlusion",
    bent_normal: "Bent normal",
    curvature: "Curvature",
    thickness: "Thickness",
    position: "Position",
    height: "Height",
    material_id: "Material ID",
    vertex_color: "Vertex colour",
    mask: "Mask",
  };

  function label(k: string): string {
    const id = k.slice(5);
    return LABELS[id] ?? id.replace(/_/g, " ");
  }
</script>

<aside class="panel">
  <div class="head">
    <input class="name" value={b.name} aria-label="Bake name" spellcheck="false" title="Used in exported file names" onchange={(e) => { b.name = e.currentTarget.value.trim() || "bake"; app.commit("rename bake"); }} />
  </div>

  <div class="scroll body">
    <h3 class="section-title">Meshes</h3>
    {#each SLOTS as s (s.slot)}
      {@const m = b[s.slot]}
      <div class="slot" class:filled={!!m} data-drop={s.slot} title={s.hint}>
        <span class="glyph"><Icon name="mesh" size={16} /></span>
        {#if m}
          <div class="text">
            <span class="label">{m.name}</span>
            <span class="meta">
              {s.label}, {m.triangles.toLocaleString()} triangles{#if s.slot === "low" && !m.has_uvs}<span class="warn">, no UVs</span>{/if}
            </span>
          </div>
          <button class="btn icon ghost" title="Replace" aria-label="Replace the {s.label} mesh" onclick={() => app.openDialog("mesh", s.slot)}><Icon name="open" size={14} /></button>
          <button class="btn icon ghost" title="Remove" aria-label="Remove the {s.label} mesh" onclick={() => app.clearMesh(s.slot)}><Icon name="x" size={14} /></button>
        {:else}
          <button class="add" onclick={() => app.openDialog("mesh", s.slot)}>
            <span class="label">{s.label}{s.slot === "cage" ? " (optional)" : ""}</span>
            <span class="meta">Drop a file or click to choose</span>
          </button>
        {/if}
      </div>
    {/each}

    {#if report}
      <h3 class="section-title gap">Result</h3>
      <dl class="facts">
        <dt>UV coverage</dt><dd>{pct(report.coverage ?? 0)}</dd>
        <dt>Ray misses</dt>
        <dd class:warn={(report.ray_miss ?? 0) > 0.05} class:good={(report.ray_miss ?? 0) === 0}>
          {pct(report.ray_miss ?? 0)}
          {#if (report.ray_miss ?? 0) > 0}
            <button class="link" onclick={() => { app.view.rayMiss = !app.view.rayMiss; app.view.mode = "2d"; }}>{app.view.rayMiss ? "Hide" : "Show"}</button>
          {/if}
        </dd>
        <dt>Samples</dt><dd>{report.samples_per_texel} per texel</dd>
        <dt>Ran on</dt><dd>{report.backend === "gpu" ? "GPU" : "CPU"}</dd>
        {#if report.displacement}
          <dt>Height range</dt><dd>{(report.height_range ?? 0).toPrecision(3)} units</dd>
        {/if}
      </dl>
      {#each report.warnings ?? [] as w}
        <p class="warning"><Icon name="warning" size={14} /> <span>{w}</span></p>
      {/each}

      <h3 class="section-title gap">Maps</h3>
      {#each maps as [k, r] (k)}
        <div class="row" class:selected={app.bakeSelected === k.slice(5)} role="button" tabindex="0"
          onclick={() => (app.bakeSelected = k.slice(5))}
          onkeydown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); app.bakeSelected = k.slice(5); } }}>
          {#if r.view.type === "image"}<img class="thumb" src={thumbUrl(r.view.path)} alt="" />{/if}
          <div class="text">
            <span class="label">{label(k)}</span>
            <span class="meta">{chosen.includes(k.slice(5)) ? `${b.name}_${k.slice(5)}.png` : "Preview only"}</span>
          </div>
        </div>
      {/each}
    {:else if b.low && b.high}
      <p class="help">Pick the maps and ray distances on the right, then bake. A 2K bake usually takes a few seconds on the GPU.</p>
    {:else}
      <p class="help">Drop a low-poly and a high-poly mesh (OBJ, glTF, GLB, FBX or PLY). Files named <i>_low</i> and <i>_high</i> go to the right slots.</p>
    {/if}
  </div>

  <div class="actions">
    {#if job}
      <div class="progress" role="progressbar" aria-valuemin="0" aria-valuemax="1" aria-valuenow={job.fraction}>
        <span style:width="{Math.round(job.fraction * 100)}%"></span>
      </div>
      <button class="btn wide" onclick={() => app.cancelJob(job.job)}><Icon name="stop" /> Cancel bake</button>
    {:else}
      <button class="btn primary wide" onclick={() => app.runBake()} disabled={!b.low || !b.high}>
        <Icon name="play" /> Bake <span class="kbd">Ctrl B</span>
      </button>
    {/if}
    <button class="btn wide" onclick={() => app.exportBake()} disabled={!b.low || !b.high || exporting || !!job}>
      <Icon name="export" /> {exporting ? "Exporting" : "Export maps"}
    </button>
  </div>
</aside>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--panel);
    border-right: 1px solid var(--line);
  }

  .head {
    padding: 10px 10px 6px;
  }

  .name {
    width: 100%;
    background: transparent;
    border-color: transparent;
    font-size: var(--fs-title);
    font-weight: 600;
    padding: 4px 6px;
  }

  .name:hover {
    border-color: var(--line);
  }

  .body {
    flex: 1;
    min-height: 0;
    padding: 4px 12px 12px;
  }

  .section-title {
    margin: 6px 0 6px;
  }

  .gap {
    margin-top: 18px;
  }

  .slot {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px;
    margin-bottom: 6px;
    border: 1px dashed var(--line-strong);
    border-radius: var(--radius-m);
  }

  .slot.filled {
    border-style: solid;
    border-color: var(--line);
    background: var(--raised);
  }

  .slot:global(.drop-target) {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .glyph {
    width: 30px;
    height: 30px;
    flex: none;
    display: grid;
    place-items: center;
    color: var(--muted);
  }

  .add {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    background: none;
    border: 0;
    padding: 0;
    text-align: left;
  }

  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .label {
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    font-size: var(--fs-meta);
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .warn {
    color: var(--warn);
  }

  .good {
    color: var(--ok);
  }

  .facts {
    display: grid;
    grid-template-columns: 96px 1fr;
    gap: 5px 10px;
    margin: 0;
    font-size: var(--fs-label);
  }

  .facts dt {
    color: var(--muted);
  }

  .facts dd {
    margin: 0;
  }

  .link {
    border: 0;
    background: none;
    padding: 0 0 0 6px;
    color: var(--accent);
    font-size: var(--fs-label);
  }

  .warning {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    margin: 10px 0 0;
    font-size: var(--fs-label);
    color: var(--warn);
    line-height: 1.45;
  }

  .warning :global(svg) {
    flex: none;
    margin-top: 2px;
  }

  .help {
    margin: 14px 0 0;
    font-size: var(--fs-label);
    color: var(--muted);
    line-height: 1.55;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 6px;
    margin: 0 -6px;
    border-radius: var(--radius-m);
    cursor: pointer;
  }

  .row:hover {
    background: var(--hover);
  }

  .row.selected {
    background: var(--accent-soft);
  }

  .thumb {
    width: 32px;
    height: 32px;
    border-radius: var(--radius-s);
    object-fit: cover;
    box-shadow: inset 0 0 0 1px var(--line);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-top: 1px solid var(--line);
  }

  .progress {
    height: 3px;
    border-radius: 2px;
    background: var(--raised);
    overflow: hidden;
  }

  .progress span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 120ms linear;
  }
</style>
