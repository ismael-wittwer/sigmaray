<script lang="ts">
  import { app } from "../store.svelte";
  import { describeChannels, IMAGE_FORMATS, MAPS, pickedState, presetFile, type MapId } from "../material";
  import type { BitDepth, ImageFormat, PresetMap } from "../types";
  import Icon from "./Icon.svelte";

  const d = $derived(app.presetDraft);
  const p = $derived(d?.draft);
  const pack = $derived(app.packProfile(p?.pack));
  const sample = $derived(app.material?.name ?? "material");
  const maps = $derived(MAPS.filter((m) => m.id !== "packed" || !!p?.pack));

  // Every map, not just the visible ones: the engine rejects any two maps sharing a file.
  const files = $derived(p ? Object.fromEntries(MAPS.map((m) => [m.id, presetFile(p, m.id).path.replaceAll("{name}", sample)])) : {});
  const clashes = $derived.by(() => {
    const seen = new Map<string, number>();
    for (const f of Object.values(files)) seen.set(f, (seen.get(f) ?? 0) + 1);
    return new Set([...seen].filter(([, n]) => n > 1).map(([f]) => f));
  });
  const namingOk = $derived(!!p && (p.naming.includes("{suffix}") || p.naming.includes("{map}")));
  const canSave = $derived(!!p && !!p.name.trim() && namingOk && clashes.size === 0 && (!p.pack || !!pack));

  function entry(id: MapId): PresetMap {
    return (p!.maps[id] ??= {});
  }

  function depths(format: ImageFormat): BitDepth[] {
    return IMAGE_FORMATS.find((f) => f.id === format)?.depths ?? ["8"];
  }

  function setFormat(id: MapId, value: string) {
    const e = entry(id);
    if (value) e.format = value as ImageFormat;
    else delete e.format;
    if (e.bit_depth && !depths(e.format ?? p!.format).includes(e.bit_depth)) delete e.bit_depth;
  }

  function setDepth(id: MapId, value: string) {
    const e = entry(id);
    if (value) e.bit_depth = value as BitDepth;
    else delete e.bit_depth;
  }

  function setExport(id: MapId, value: string) {
    const e = entry(id);
    if (value) e.export = value === "on";
    else delete e.export;
  }

  function onDefaultFormat(value: ImageFormat) {
    p!.format = value;
    for (const [id, e] of Object.entries(p!.maps)) {
      if (e?.bit_depth && !e.format && !depths(value).includes(e.bit_depth)) delete p!.maps[id]!.bit_depth;
    }
  }

  function pickHint(id: MapId): string {
    const state = p ? pickedState({ ...p, maps: {} }, pack, id) : undefined;
    return state === undefined ? "Keep" : state ? "On" : "Off (in the packed map)";
  }

  function onKey(e: KeyboardEvent) {
    if (!d || app.packDraft) return;
    if (e.key === "Escape") {
      e.preventDefault();
      app.presetDraft = null;
    } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && canSave) {
      e.preventDefault();
      void app.savePreset();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

{#if d && p}
  <div class="scrim" role="presentation" onclick={() => (app.presetDraft = null)}></div>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Export profile">
    <header>
      <div>
        <h2>{d.original ? "Edit export profile" : "New export profile"}</h2>
        <p class="faint">Saved as JSON in <code>{app.info?.export_presets_dir}</code></p>
      </div>
      <button class="btn ghost icon" onclick={() => (app.presetDraft = null)} aria-label="Close"><Icon name="x" /></button>
    </header>

    <div class="body scroll">
      <div class="form">
        <label for="ep-name">Name</label>
        <input id="ep-name" bind:value={p.name} spellcheck="false" />

        <label for="ep-desc">Description</label>
        <input id="ep-desc" bind:value={p.description} placeholder="Optional" />

        <span class="lbl">Normal map</span>
        <div class="segmented" role="radiogroup" aria-label="Normal map convention">
          <button role="radio" aria-checked={p.normal_format === "opengl"} class:on={p.normal_format === "opengl"} onclick={() => (p.normal_format = "opengl")} title="Green channel points up (Blender, Unity, Godot, glTF)">OpenGL (Y+)</button>
          <button role="radio" aria-checked={p.normal_format === "directx"} class:on={p.normal_format === "directx"} onclick={() => (p.normal_format = "directx")} title="Green channel points down (Unreal, 3ds Max)">DirectX (Y−)</button>
        </div>

        <label for="ep-pack">Packing</label>
        <div class="stack">
          <div class="pack-row">
            <select id="ep-pack" value={p.pack ?? ""} onchange={(e) => { const v = e.currentTarget.value; if (v) p.pack = v; else delete p.pack; }}>
              <option value="">None, separate maps</option>
              <optgroup label="Built-in">
                {#each app.packProfiles.filter((l) => l.builtin) as l (l.id)}
                  <option value={l.id} title={describeChannels(l.channels)}>{l.name}</option>
                {/each}
              </optgroup>
              {#if app.packProfiles.some((l) => !l.builtin)}
                <optgroup label="Custom">
                  {#each app.packProfiles.filter((l) => !l.builtin) as l (l.id)}
                    <option value={l.id} title={describeChannels(l.channels)}>{l.name}</option>
                  {/each}
                </optgroup>
              {/if}
              {#if p.pack && !pack}<option value={p.pack}>{p.pack} (missing)</option>{/if}
            </select>
            <button class="btn ghost icon" onclick={() => app.editPackProfile(pack?.id)} disabled={!pack} title={pack?.builtin ? "Customize a copy of this packing" : "Edit this packing"} aria-label="Edit packing profile"><Icon name="edit" size={14} /></button>
            <button class="btn ghost icon" onclick={() => app.editPackProfile()} title="New packing profile" aria-label="New packing profile"><Icon name="plus" size={14} /></button>
          </div>
          {#if pack}
            <span class="faint small">{describeChannels(pack.channels)}</span>
          {:else if p.pack}
            <span class="err small">There is no packing profile '{p.pack}'.</span>
          {/if}
        </div>

        <label for="ep-naming">File names</label>
        <div class="stack">
          <input id="ep-naming" class="mono" class:bad={!namingOk} bind:value={p.naming} spellcheck="false" />
          <span class="faint small">
            <code>{"{name}"}</code> material, <code>{"{suffix}"}</code> map suffix, <code>{"{map}"}</code> map id.
            {#if !namingOk}<span class="err">Needs {"{suffix}"} or {"{map}"}.</span>{/if}
          </span>
        </div>

        <label for="ep-format">Image format</label>
        <select id="ep-format" value={p.format} onchange={(e) => onDefaultFormat(e.currentTarget.value as ImageFormat)}>
          {#each IMAGE_FORMATS as f (f.id)}
            <option value={f.id}>{f.label}</option>
          {/each}
        </select>
      </div>

      <table>
        <thead>
          <tr>
            <th>Map</th>
            <th>Suffix</th>
            <th>Format</th>
            <th>Bit depth</th>
            <th title="Whether the map is turned on when you pick this profile">When picked</th>
            <th>File</th>
          </tr>
        </thead>
        <tbody>
          {#each maps as m (m.id)}
            {@const e = p.maps[m.id]}
            {@const fmt = e?.format ?? p.format}
            <tr>
              <td>{m.label}</td>
              <td><input class="mono" value={e?.suffix ?? ""} placeholder={m.id} spellcheck="false" aria-label="{m.label} suffix" oninput={(ev) => (entry(m.id).suffix = ev.currentTarget.value)} /></td>
              <td>
                <select value={e?.format ?? ""} aria-label="{m.label} format" onchange={(ev) => setFormat(m.id, ev.currentTarget.value)}>
                  <option value="">Default</option>
                  {#each IMAGE_FORMATS as f (f.id)}<option value={f.id}>{f.label}</option>{/each}
                </select>
              </td>
              <td>
                <select value={e?.bit_depth ?? ""} aria-label="{m.label} bit depth" onchange={(ev) => setDepth(m.id, ev.currentTarget.value)} disabled={depths(fmt).length === 1}>
                  <option value="">{depths(fmt).length === 1 ? `${depths(fmt)[0]}-bit` : "Auto"}</option>
                  {#if depths(fmt).length > 1}
                    {#each depths(fmt) as b (b)}<option value={b}>{b}-bit</option>{/each}
                  {/if}
                </select>
              </td>
              <td>
                {#if m.id === "packed"}
                  <span class="faint small">On</span>
                {:else}
                  <select value={e?.export === undefined ? "" : e.export ? "on" : "off"} aria-label="{m.label} when picked" onchange={(ev) => setExport(m.id, ev.currentTarget.value)}>
                    <option value="">{pickHint(m.id)}</option>
                    <option value="on">On</option>
                    <option value="off">Off</option>
                  </select>
                {/if}
              </td>
              <td class="file mono" class:err={clashes.has(files[m.id])} title={clashes.has(files[m.id]) ? "Another map has the same file name" : files[m.id]}>{files[m.id]}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>

    <footer>
      {#if d.original}
        <button class="btn ghost danger" onclick={() => void app.deletePreset(d.original!)}><Icon name="trash" size={14} /> Delete</button>
      {/if}
      <span class="spacer"></span>
      <button class="btn" onclick={() => (app.presetDraft = null)}>Cancel</button>
      <button class="btn primary" onclick={() => void app.savePreset()} disabled={!canSave}>Save profile <span class="kbd">Ctrl Enter</span></button>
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
    width: min(860px, calc(100vw - 40px));
    max-height: calc(100vh - 80px);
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
    user-select: text;
  }

  .body {
    padding: 14px 16px;
    min-height: 0;
  }

  .form {
    display: grid;
    grid-template-columns: 110px 1fr;
    align-items: center;
    gap: 8px 12px;
    margin-bottom: 16px;
  }

  .form label,
  .lbl {
    color: var(--muted);
    font-size: var(--fs-label);
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .small {
    font-size: var(--fs-meta);
  }

  .pack-row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .pack-row select {
    flex: 1;
    min-width: 0;
  }

  .mono {
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
    font-size: var(--fs-label);
  }

  .err {
    color: var(--danger);
  }

  input.bad {
    border-color: var(--danger);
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

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-label);
  }

  th {
    text-align: left;
    font-weight: 500;
    color: var(--muted);
    padding: 0 6px 6px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  td {
    padding: 3px 6px;
    white-space: nowrap;
  }

  td input,
  td select {
    width: 100%;
    min-width: 0;
  }

  td:nth-child(2) {
    width: 22%;
  }

  .file {
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--muted);
  }

  .file.err {
    color: var(--danger);
  }

  footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 16px;
    border-top: 1px solid var(--line);
  }

  .spacer {
    flex: 1;
  }

  .danger {
    color: var(--danger);
  }
</style>
