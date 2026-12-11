<script lang="ts">
  import { app } from "../store.svelte";
  import { cropOutputSize, cropPixels, MAPS, packedAway, presetFile, resultKey, type MapId } from "../material";
  import { thumbUrl } from "../api";
  import Icon from "./Icon.svelte";

  const doc = $derived(app.material);
  const preset = $derived(app.preset());
  const busy = $derived(app.jobs.some((j) => j.tag === "preview" || j.tag === "refine"));
  const exporting = $derived(app.jobs.some((j) => j.tag === "export"));
  const enabledCount = $derived(doc ? MAPS.filter((m) => doc.maps[m.id].enabled).length : 0);
  const pack = $derived(app.packFor(preset));
  const packs = (id: MapId) => !!pack && doc?.maps.packed.enabled && packedAway(pack).includes(id);
  const fullSet = $derived(doc ? MAPS.every((m) => !m.core || (m.id === "packed" && !pack) || packs(m.id) || doc.maps[m.id].enabled) : false);

  const cropSize = $derived(doc?.crop ? cropOutputSize(doc.crop, cropPixels(doc.source.width, doc.source.height, doc.crop)) : null);
  const cropThumb = $derived.by(() => {
    const r = doc?.crop ? app.results["crop.image"] : undefined;
    return r && r.view.type === "image" ? thumbUrl(r.view.path) : null;
  });

  function thumb(id: MapId): string | null {
    const r = app.results[resultKey(id)];
    return r && r.view.type === "image" ? thumbUrl(r.view.path) : null;
  }

  function state(id: MapId): "full" | "preview" | "none" {
    const r = app.results[resultKey(id)];
    return !r ? "none" : r.full ? "full" : "preview";
  }

  function fileName(id: MapId): string {
    return presetFile(preset, id).path.replaceAll("{name}", doc?.name ?? "material");
  }

  function scoreLabel(s: number): string {
    return s < 1.5 ? "Seamless" : s < 2.5 ? "Faint seams" : "Visible seams";
  }

  function onKey(e: KeyboardEvent, id: MapId | "source" | "tiling") {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      app.select(id);
    }
  }
</script>

<aside class="panel">
  {#if !doc}
    <div class="empty">
      <h2>Material</h2>
      <p class="muted">The maps made from your image appear here. Each one updates live as you change its settings.</p>
      <button class="btn wide" onclick={() => app.openDialog("recipe")} disabled={!app.info}><Icon name="layers" /> Open a saved recipe</button>
    </div>
  {:else}
    <div class="head">
      <input class="name" value={doc.name} aria-label="Material name" spellcheck="false" title="Used in exported file names" onchange={(e) => { doc.name = e.currentTarget.value.trim() || "material"; app.commit("rename material"); }} />
    </div>

    <div class="scroll body">
      <div
        class="row source"
        class:selected={app.selected === "source"}
        role="button"
        tabindex="0"
        onclick={() => app.select("source")}
        onkeydown={(e) => onKey(e, "source")}
      >
        <img class="thumb" src={cropThumb ?? thumbUrl(`src/${doc.source.id}`)} alt="" />
        <div class="text">
          <span class="label">{doc.source.name}</span>
          <span class="meta">{doc.source.width} × {doc.source.height}{#if cropSize} → {cropSize.width} × {cropSize.height}{/if}</span>
        </div>
        <button class="btn ghost icon crop-btn" class:active={!!doc.crop} onclick={(e) => { e.stopPropagation(); app.cropOpen = true; }} title={doc.crop ? "Edit the crop" : "Crop the source"} aria-label="Crop the source"><Icon name="crop" size={14} /></button>
      </div>

      <div
        class="row step"
        class:selected={app.selected === "tiling"}
        class:off={!doc.tiling.enabled}
        role="button"
        tabindex="0"
        onclick={() => app.select("tiling")}
        onkeydown={(e) => onKey(e, "tiling")}
      >
        <span class="glyph"><Icon name="grid" size={16} /></span>
        <div class="text">
          <span class="label">Make tileable</span>
          <span class="meta">
            {#if doc.tiling.enabled && app.seamScore !== null}
              <span class:good={app.seamScore < 1.5} class:bad={app.seamScore >= 2.5}>{scoreLabel(app.seamScore)}</span>
            {:else if doc.tiling.enabled}
              {doc.tiling.op === "seamless.make" ? "Algorithmic" : doc.tiling.op === "seamless.ai_inpaint" ? "Local AI" : "Cloud AI"}
            {:else}
              Off
            {/if}
          </span>
        </div>
        <input type="checkbox" checked={doc.tiling.enabled} aria-label="Make the source tileable" onclick={(e) => e.stopPropagation()} onchange={() => app.toggleStep("tiling")} />
      </div>

      <div class="list-head">
        <h3 class="section-title">Maps</h3>
        {#if !fullSet}
          <button class="btn ghost small" onclick={() => app.generateAll()} title="Turn on every core map"><Icon name="layers" size={14} /> Full PBR set</button>
        {/if}
      </div>

      {#each MAPS as m (m.id)}
        {@const t = thumb(m.id)}
        {@const st = state(m.id)}
        {@const on = doc.maps[m.id].enabled}
        <div
          class="row map"
          class:selected={app.selected === m.id}
          class:off={!on}
          role="button"
          tabindex="0"
          title={m.hint}
          onclick={() => app.select(m.id)}
          onkeydown={(e) => onKey(e, m.id)}
        >
          {#if t}
            <img class="thumb" src={t} alt="" class:stale={busy && st !== "none"} />
          {:else}
            <span class="thumb placeholder"></span>
          {/if}
          <div class="text">
            <span class="label">{m.label}</span>
            <span class="meta">{on ? fileName(m.id) : "Not exported"}</span>
          </div>
          {#if st === "preview" && on}
            <span class="res" title="Preview resolution. Full resolution follows.">preview</span>
          {/if}
          <input type="checkbox" checked={on} aria-label="Export {m.label}" onclick={(e) => e.stopPropagation()} onchange={() => app.toggleStep(m.id)} />
        </div>
      {/each}
    </div>

    <div class="export">
      <div class="preset">
        <span class="section-title" id="export-for">Export for</span>
        <select value={preset?.id} aria-labelledby="export-for" onchange={(e) => app.setPreset(e.currentTarget.value)}>
          <optgroup label="Built-in">
            {#each app.presets.filter((p) => p.builtin) as p (p.id)}
              <option value={p.id}>{p.name}</option>
            {/each}
          </optgroup>
          {#if app.presets.some((p) => !p.builtin)}
            <optgroup label="Custom">
              {#each app.presets.filter((p) => !p.builtin) as p (p.id)}
                <option value={p.id}>{p.name}</option>
              {/each}
            </optgroup>
          {/if}
        </select>
        <button class="btn ghost icon" onclick={() => app.editPreset(preset?.id)} title={preset?.builtin ? "Customize a copy of this profile" : "Edit this profile"} aria-label="Edit export profile"><Icon name="edit" size={14} /></button>
        <button class="btn ghost icon" onclick={() => app.editPreset()} title="New export profile" aria-label="New export profile"><Icon name="plus" size={14} /></button>
      </div>
      {#if preset}<p class="preset-desc">{preset.description}</p>{/if}
      {#if doc.outputDir}
        <button class="folder" onclick={() => app.exportMaterial(true)} title="Change the export folder">
          <Icon name="folder" size={14} /><span>{doc.outputDir}</span>
        </button>
      {/if}
      {#if app.cloudPending}
        <button class="btn wide" onclick={() => app.runCloud()}><Icon name="cloud" /> Run with cloud steps</button>
      {/if}
      <button class="btn primary wide" onclick={() => app.exportMaterial()} disabled={exporting || enabledCount === 0}>
        <Icon name="export" />
        {exporting ? "Exporting" : `Export ${enabledCount} ${enabledCount === 1 ? "map" : "maps"}`}
        <span class="kbd">Ctrl E</span>
      </button>
      {#if app.batch}
        <div class="batch">
          <span>Batch {Math.min(app.batch.index + 1, app.batch.files.length)} of {app.batch.files.length}</span>
          <span class="track"><span style:width="{(app.batch.index / app.batch.files.length) * 100}%"></span></span>
          <button class="btn ghost" onclick={() => app.cancelBatch()}>Cancel</button>
        </div>
      {:else}
        <button class="btn wide" onclick={() => app.batchFolder()} disabled={exporting || enabledCount === 0} title="Apply this material to every image in a folder">
          <Icon name="folder" /> Batch a folder…
        </button>
      {/if}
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
  .row.off .thumb {
    opacity: 0.55;
  }

  .row.source {
    margin-bottom: 2px;
  }

  .crop-btn {
    flex: none;
    color: var(--muted);
  }

  .crop-btn.active {
    color: var(--accent);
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

  .placeholder {
    background: repeating-linear-gradient(135deg, var(--raised) 0 4px, var(--panel) 4px 8px);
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
    font-size: var(--fs-meta);
    color: var(--muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta .good {
    color: var(--ok);
  }

  .meta .bad {
    color: var(--warn);
  }

  .res {
    font-size: var(--fs-meta);
    color: var(--faint);
  }

  input[type="checkbox"] {
    accent-color: var(--accent);
    width: 14px;
    height: 14px;
    margin: 0 2px 0 0;
    cursor: pointer;
  }

  .list-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 6px 4px;
  }

  .small {
    padding: 2px 6px;
    font-size: var(--fs-label);
  }

  .export {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-top: 1px solid var(--line);
  }

  .preset {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .preset .section-title {
    margin-right: auto;
  }

  .preset select {
    flex: 1;
    min-width: 0;
    max-width: 150px;
    margin-left: 6px;
  }

  .preset-desc {
    margin: -2px 0 0;
    font-size: var(--fs-meta);
    color: var(--muted);
    line-height: 1.45;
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

  .batch {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 8px;
    font-size: var(--fs-meta);
    color: var(--muted);
  }

  .track {
    height: 3px;
    border-radius: 2px;
    background: var(--raised);
    overflow: hidden;
  }

  .track span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 120ms linear;
  }
</style>
