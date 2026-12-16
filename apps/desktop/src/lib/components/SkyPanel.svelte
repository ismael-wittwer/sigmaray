<script lang="ts">
  import { app } from "../store.svelte";
  import { thumbUrl } from "../api";
  import { describeOutput, detectInput, SKY_BUILD_ENGINES, SKY_FORMATS, SKY_INPUTS, SKY_REPAIR_ENGINES, skyInput, type SkyFormat, type SkyInput, type SkyStep } from "../sky";
  import Icon from "./Icon.svelte";

  const sky = app.sky;
  const doc = $derived(sky.doc);
  const input = $derived(doc ? skyInput(doc) : "equirect");
  const detected = $derived(doc ? detectInput(doc.source.width, doc.source.height) : "equirect");
  const busy = $derived(app.jobs.some((j) => j.tag === "sky-preview" || j.tag === "sky-refine"));
  const exporting = $derived(app.jobs.some((j) => j.tag === "export"));
  const finalThumb = $derived(thumb(sky.chain.at(-1)));
  const repairThumb = $derived(doc?.repair.enabled ? thumb("repair.image") : null);

  function inputLabel(id: SkyInput): string {
    return SKY_INPUTS.find((i) => i.id === id)?.label ?? id;
  }

  function engineLabel(engines: { op: string; label: string }[], op: string): string {
    return engines.find((e) => e.op === op)?.label ?? op;
  }

  function thumb(key: string | undefined): string | null {
    const r = key ? sky.results[key] : undefined;
    return r && r.view.type === "image" ? thumbUrl(r.view.path) : null;
  }

  function onKey(e: KeyboardEvent, step: SkyStep) {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      sky.selected = step;
    }
  }
</script>

<aside class="panel">
  {#if !doc}
    <div class="empty">
      <h2>Sky</h2>
      <p class="muted">Turn a panorama, a cube map, a mirror ball or a single photo into a seamless sky, and export it as an equirectangular map, a cube map or a mirror ball.</p>
      <button class="btn primary wide" onclick={() => app.openDialog("image")} disabled={!app.info}><Icon name="open" /> Open an image</button>
    </div>
  {:else}
    <div class="head">
      <input class="name" value={doc.name} aria-label="Sky name" spellcheck="false" title="Used in exported file names" onchange={(e) => { doc.name = e.currentTarget.value.trim() || "sky"; app.commit("rename sky"); }} />
    </div>

    <div class="scroll body">
      <div class="row" class:selected={sky.selected === "source"} role="button" tabindex="0" onclick={() => (sky.selected = "source")} onkeydown={(e) => onKey(e, "source")}>
        <img class="thumb" src={thumbUrl(`src/${doc.source.id}`)} alt="" />
        <div class="text">
          <span class="label">{doc.source.name}</span>
          <span class="meta">{doc.source.width} × {doc.source.height} · {inputLabel(input)}</span>
        </div>
      </div>

      <label class="field">
        <span class="section-title">Source is</span>
        <select value={doc.input} onchange={(e) => sky.setInput(e.currentTarget.value as SkyInput | "auto")}>
          <option value="auto">Detect: {inputLabel(detected)}</option>
          {#each SKY_INPUTS as i (i.id)}
            <option value={i.id}>{i.label}</option>
          {/each}
        </select>
      </label>
      {#if doc.input === "auto" && detected === "photo" && doc.source.width === doc.source.height}
        <p class="hint">Square images are read as photos. Pick Mirror ball or Angular map if this is one.</p>
      {/if}

      <h3 class="section-title list-head">Steps</h3>

      {#if input === "photo"}
        {@const t = thumb("build.image")}
        <div class="row" class:selected={sky.selected === "build"} role="button" tabindex="0" onclick={() => (sky.selected = "build")} onkeydown={(e) => onKey(e, "build")}>
          {#if t}<img class="thumb" class:stale={busy} src={t} alt="" />{:else}<span class="glyph"><Icon name="globe" size={16} /></span>{/if}
          <div class="text">
            <span class="label">Build the panorama</span>
            <span class="meta">{engineLabel(SKY_BUILD_ENGINES, doc.build.op)}{#if doc.build.op === "sky.cloud"} <Icon name="cloud" size={11} />{/if}</span>
          </div>
        </div>
      {/if}

      <div class="row" class:selected={sky.selected === "repair"} class:off={!doc.repair.enabled} role="button" tabindex="0" onclick={() => (sky.selected = "repair")} onkeydown={(e) => onKey(e, "repair")}>
        {#if repairThumb}<img class="thumb" class:stale={busy} src={repairThumb} alt="" />{:else}<span class="glyph"><Icon name="bandage" size={16} /></span>{/if}
        <div class="text">
          <span class="label">Repair seams and poles</span>
          <span class="meta">{doc.repair.enabled ? engineLabel(SKY_REPAIR_ENGINES, doc.repair.op) : "Off"}{#if doc.repair.enabled && doc.repair.op === "sky.cloud"} <Icon name="cloud" size={11} />{/if}</span>
        </div>
        <input type="checkbox" checked={doc.repair.enabled} aria-label="Repair seams and poles" onclick={(e) => e.stopPropagation()} onchange={() => sky.toggleRepair()} />
      </div>

      <div class="row" class:selected={sky.selected === "output"} role="button" tabindex="0" onclick={() => (sky.selected = "output")} onkeydown={(e) => onKey(e, "output")}>
        {#if finalThumb}<img class="thumb" class:stale={busy} src={finalThumb} alt="" />{:else}<span class="glyph"><Icon name="cube" size={16} /></span>{/if}
        <div class="text">
          <span class="label">Output</span>
          <span class="meta">{describeOutput(doc.output)}</span>
        </div>
      </div>
    </div>

    <div class="export">
      <div class="format">
        <span class="section-title" id="sky-format">Format</span>
        <select value={doc.format} aria-labelledby="sky-format" onchange={(e) => sky.setFormat(e.currentTarget.value as SkyFormat)}>
          {#each SKY_FORMATS as f (f.id)}
            <option value={f.id}>{f.label}</option>
          {/each}
        </select>
      </div>
      {#if doc.output.to === "cube"}
        <label class="check"><input type="checkbox" checked={doc.faces} onchange={(e) => sky.setFaces(e.currentTarget.checked)} /> Also export the six faces</label>
      {/if}
      {#if doc.format === "png" && doc.source.color_space === "linear"}
        <p class="hint">PNG clips light brighter than white. EXR and HDR keep the sun's full brightness.</p>
      {/if}
      {#if doc.outputDir}
        <button class="folder" onclick={() => sky.exportSky(true)} title="Change the export folder">
          <Icon name="folder" size={14} /><span>{doc.outputDir}</span>
        </button>
      {/if}
      {#if sky.cloudPending}
        <button class="btn wide" onclick={() => sky.runCloud()}><Icon name="cloud" /> Run with cloud steps</button>
      {/if}
      <button class="btn primary wide" onclick={() => sky.exportSky()} disabled={exporting}>
        <Icon name="export" />
        {exporting ? "Exporting" : "Export sky"}
        <span class="kbd">Ctrl E</span>
      </button>
    </div>
  {/if}
</aside>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--panel);
    border-right: 1px solid var(--line);
  }

  .empty {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 20px 16px;
  }

  .empty h2 {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 600;
  }

  .empty p {
    margin: 0 0 6px;
    line-height: 1.55;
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
    padding: 0 6px 10px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 5px 6px;
    border-radius: var(--radius-m);
    cursor: pointer;
    outline-offset: -2px;
  }

  .row:hover {
    background: var(--hover);
  }

  .row.selected {
    background: var(--accent-soft);
  }

  .row.off .label,
  .row.off .glyph,
  .row.off .thumb {
    opacity: 0.55;
  }

  .thumb {
    width: 36px;
    height: 36px;
    flex: none;
    border-radius: var(--radius-s);
    object-fit: cover;
    background: var(--raised);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: opacity 160ms var(--ease);
  }

  .thumb.stale {
    opacity: 0.7;
  }

  .glyph {
    width: 36px;
    height: 36px;
    flex: none;
    display: grid;
    place-items: center;
    color: var(--muted);
    border-radius: var(--radius-s);
    border: 1px dashed var(--line-strong);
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
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-meta);
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  input[type="checkbox"] {
    accent-color: var(--accent);
    width: 14px;
    height: 14px;
    margin: 0 2px 0 0;
    cursor: pointer;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 6px 2px;
  }

  .field select {
    flex: 1;
    min-width: 0;
  }

  .hint {
    margin: 4px 6px 0;
    font-size: var(--fs-meta);
    color: var(--muted);
    line-height: 1.45;
  }

  .export .hint {
    margin: -2px 0 0;
  }

  .list-head {
    padding: 14px 6px 4px;
    margin: 0;
  }

  .export {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-top: 1px solid var(--line);
  }

  .format {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .format .section-title {
    margin-right: auto;
  }

  .format select {
    flex: 1;
    max-width: 170px;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--fs-label);
  }

  .folder {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 2px 0;
    border: 0;
    background: none;
    color: var(--muted);
    font-size: var(--fs-meta);
    text-align: left;
  }

  .folder span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
  }

  .folder:hover {
    color: var(--text);
  }
</style>
