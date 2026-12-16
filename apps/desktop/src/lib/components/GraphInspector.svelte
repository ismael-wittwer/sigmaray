<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { app } from "../store.svelte";
  import { inputPath, opId } from "../graph.svelte";
  import { fields, groupFields, prettify } from "../schema";
  import { IMAGE_EXTENSIONS, MESH_EXTENSIONS, mediaUrl } from "../api";
  import Field from "./Field.svelte";
  import Icon from "./Icon.svelte";

  const g = app.graph;
  let port = $state<string | null>(null);

  const node = $derived(g.sel?.kind === "node" ? g.node(g.sel.id) : undefined);
  const op = $derived(node ? app.op(opId(node.op)) : undefined);
  const groups = $derived(op ? groupFields(fields(op)) : []);
  const imageOuts = $derived(op?.outputs.filter((p) => p.type === "image") ?? []);
  const shown = $derived(imageOuts.find((p) => p.name === port) ?? imageOuts[0]);
  const preview = $derived(node && shown ? g.values[g.valueKey(node.id, shown.name)] : undefined);
  const missing = $derived(op && node ? op.inputs.filter((p) => p.required && !node.inputs[p.name]) : []);
  const otherValues = $derived(
    node && op
      ? op.outputs
          .filter((p) => p.type !== "image")
          .map((p) => ({ p, v: g.values[g.valueKey(node.id, p.name)] }))
          .filter((x) => x.v && (x.v.type === "scalar" || x.v.type === "text" || x.v.type === "json"))
      : [],
  );
  const output = $derived(g.sel?.kind === "output" ? g.doc?.recipe.outputs[g.sel.index] : undefined);
  const input = $derived(g.sel?.kind === "input" ? { name: g.sel.name, spec: g.doc?.recipe.inputs[g.sel.name] } : undefined);

  $effect(() => {
    void g.sel;
    port = null;
  });

  async function replaceInput(name: string) {
    const path = await open({ multiple: false, title: `Replace ${name}`, filters: [{ name: "Images and meshes", extensions: [...IMAGE_EXTENSIONS, ...MESH_EXTENSIONS] }] });
    if (typeof path === "string") g.setInputPath(name, path);
  }

  function toggleExport(item: string, name: string, on: boolean) {
    if (on) g.addOutput({ item, port: name });
    else {
      g.removeOutputFor({ item, port: name });
      app.commit("remove export");
    }
    if (node) g.sel = { kind: "node", id: node.id };
  }

  function summary(v: { type: string; value?: unknown }): string {
    if (v.type === "scalar") return Number(v.value).toFixed(3);
    const s = typeof v.value === "string" ? v.value : JSON.stringify(v.value);
    return s.length > 160 ? `${s.slice(0, 160)}…` : s;
  }
</script>

<aside class="inspector">
  {#if node && op}
    <header>
      <h2>{op.name}</h2>
      <p class="op"><code>{node.id}</code> <span class="faint">{op.versioned_id}</span></p>
    </header>
    <div class="body scroll">
      {#if imageOuts.length}
        <div class="preview">
          {#if preview?.type === "image"}
            <img src={mediaUrl(preview.path)} alt="{op.name} {shown?.name}" />
          {:else}
            <span class="faint">{g.blocked.has(node.id) ? "Connect the required inputs to preview" : "Rendering…"}</span>
          {/if}
        </div>
        {#if imageOuts.length > 1}
          <div class="ports" role="tablist" aria-label="Output">
            {#each imageOuts as p (p.name)}
              <button role="tab" aria-selected={shown?.name === p.name} class:on={shown?.name === p.name} onclick={() => (port = p.name)}>{prettify(p.name)}</button>
            {/each}
          </div>
        {/if}
      {/if}

      {#if g.errors[node.id]}
        <p class="note error"><Icon name="warning" size={14} /> {g.errors[node.id]}</p>
      {:else if missing.length}
        <p class="note warn"><Icon name="info" size={14} /> Connect {missing.map((p) => prettify(p.name)).join(" and ")} to run this node.</p>
      {:else if g.held.has(node.id)}
        <p class="note warn">
          <Icon name="cloud" size={14} />
          <span>
            {g.cloud.some((s) => s.node === node.id) ? "This node calls a cloud provider" : "This node reads from a cloud node"}, so live previews skip it.
            <button class="link" onclick={() => g.runCloud()}>Run cloud nodes</button>
          </span>
        </p>
      {/if}

      {#if op.description}<p class="help">{op.description}</p>{/if}

      {#if otherValues.length}
        <dl class="facts">
          {#each otherValues as { p, v } (p.name)}
            <dt>{prettify(p.name)}</dt>
            <dd title={summary(v as { type: string; value?: unknown })}>{summary(v as { type: string; value?: unknown })}</dd>
          {/each}
        </dl>
      {/if}

      {#if imageOuts.length}
        <section class="grouped">
          <h3 class="section-title">Export</h3>
          {#each imageOuts as p (p.name)}
            {@const on = g.exportsPort(node.id, p.name)}
            <label class="check">
              <input type="checkbox" checked={on} onchange={(e) => toggleExport(node.id, p.name, e.currentTarget.checked)} />
              <span>{prettify(p.name)}</span>
              {#if on}<span class="faint file">{g.doc?.recipe.outputs.find((o) => o.from === `${node.id}.${p.name}`)?.path}</span>{/if}
            </label>
          {/each}
        </section>
      {/if}

      {#each groups as grp (grp.group)}
        <section class="grouped">
          {#if grp.group}<h3 class="section-title">{grp.group}</h3>{:else}<h3 class="section-title">Settings</h3>{/if}
          {#each grp.fields as f (f.key)}
            <Field field={f} value={node.params[f.key]} onchange={(v) => g.setParam(node.id, f.key, v)} oncommit={() => app.commit(`${op.name.toLowerCase()} ${f.key.replace(/_/g, " ")}`)} />
          {/each}
        </section>
      {/each}
    </div>
    <footer>
      <button class="btn ghost" onclick={() => g.resetParams(node.id)} title="Reset every setting of this node"><Icon name="reset" /> Reset</button>
      <button class="btn ghost" onclick={() => g.duplicateSelected()} title="Duplicate (Ctrl D)"><Icon name="copy" /> Duplicate</button>
      <button class="btn ghost" onclick={() => g.removeSelected()} title="Delete (Del)"><Icon name="trash" /> Delete</button>
    </footer>
  {:else if input?.spec !== undefined}
    {@const path = inputPath(input.spec)}
    <header>
      <h2>Input <code>{input.name}</code></h2>
      <p class="op">Referenced by nodes as <code>{input.name}</code></p>
    </header>
    <div class="body scroll">
      {#if g.sources[input.name]}<div class="preview"><img src={g.sources[input.name]} alt={input.name} /></div>{/if}
      {#if g.errors[`in:${input.name}`]}<p class="note error"><Icon name="warning" size={14} /> {g.errors[`in:${input.name}`]}</p>{/if}
      <dl class="facts">
        <dt>File</dt>
        <dd title={path}>{path ?? "inline value"}</dd>
      </dl>
      <p class="help">Batch runs replace this file: <code>sigmaray batch recipe.toml textures/ --input {input.name}</code></p>
      <button class="btn wide" onclick={() => replaceInput(input.name)}><Icon name="open" /> Replace file</button>
    </div>
    <footer>
      <span></span>
      <button class="btn ghost" onclick={() => g.removeSelected()}><Icon name="trash" /> Delete</button>
    </footer>
  {:else if output && g.sel?.kind === "output"}
    {@const index = g.sel.index}
    <header>
      <h2>Export</h2>
      <p class="op">from <code>{output.from}</code></p>
    </header>
    <div class="body scroll">
      <label class="text">
        <span>File name</span>
        <input value={output.path} spellcheck="false" onchange={(e) => { output.path = e.currentTarget.value || "{name}.png"; app.commit("rename export"); }} />
      </label>
      <p class="help"><code>{"{name}"}</code> is the recipe name, or the file name in batch runs. The extension picks the format (png, tif, exr, jpg, tga).</p>
      <label class="text">
        <span>Bit depth</span>
        <select value={output.bit_depth ?? ""} onchange={(e) => { const v = e.currentTarget.value; if (v) output.bit_depth = v; else delete output.bit_depth; app.commit("export bit depth"); }}>
          <option value="">Automatic</option>
          <option value="8">8-bit</option>
          <option value="16">16-bit</option>
          <option value="32">32-bit float</option>
        </select>
      </label>
    </div>
    <footer>
      <span></span>
      <button class="btn ghost" onclick={() => g.removeOutput(index)}><Icon name="trash" /> Remove</button>
    </footer>
  {:else}
    <div class="empty">
      <h2>Node graph</h2>
      <p class="help">Select a node to edit its settings and preview its output.</p>
      <dl class="keys">
        <dt><span class="kbd">Tab</span> or double-click</dt><dd>Add a node</dd>
        <dt>Drag a port</dt><dd>Connect, or drop on empty space to add a node</dd>
        <dt>Drag an input</dt><dd>Disconnect it</dd>
        <dt><span class="kbd">Del</span></dt><dd>Delete the selection</dd>
        <dt><span class="kbd">Ctrl D</span></dt><dd>Duplicate</dd>
        <dt><span class="kbd">F</span></dt><dd>Frame everything</dd>
        <dt>Wheel, drag</dt><dd>Zoom, pan</dd>
      </dl>
    </div>
  {/if}
</aside>

<style>
  .inspector {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--panel);
    border-left: 1px solid var(--line);
  }

  header {
    padding: 14px 16px 10px;
    border-bottom: 1px solid var(--line);
  }

  h2 {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 600;
  }

  .op {
    margin: 2px 0 0;
    font-size: var(--fs-meta);
    color: var(--muted);
  }

  .body {
    flex: 1;
    min-height: 0;
    padding: 10px 16px 16px;
  }

  .preview {
    display: flex;
    align-items: center;
    justify-content: center;
    aspect-ratio: 1;
    border-radius: var(--radius-s);
    background: repeating-conic-gradient(var(--checker-a) 0 25%, var(--checker-b) 0 50%) 0 0 / 16px 16px;
    overflow: hidden;
    font-size: var(--fs-label);
    text-align: center;
    padding: 0;
  }

  .preview img {
    max-width: 100%;
    max-height: 100%;
  }

  .ports {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 6px;
  }

  .ports button {
    padding: 2px 8px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: none;
    color: var(--muted);
    font-size: var(--fs-meta);
  }

  .ports button.on {
    border-color: var(--accent);
    color: var(--text);
    background: var(--accent-soft);
  }

  .note {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    margin: 10px 0 0;
    padding: 6px 8px;
    border-radius: var(--radius-s);
    font-size: var(--fs-label);
    line-height: 1.45;
    user-select: text;
  }

  .note.error {
    background: color-mix(in srgb, var(--danger) 14%, transparent);
  }

  .note.warn {
    background: color-mix(in srgb, var(--warn) 14%, transparent);
  }

  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: inherit;
  }

  .help {
    margin: 10px 0 8px;
    font-size: var(--fs-label);
    color: var(--muted);
    line-height: 1.5;
    user-select: text;
  }

  section.grouped {
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 3px 0;
    font-size: var(--fs-label);
  }

  .check .file {
    margin-left: auto;
    font-size: var(--fs-meta);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .text {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 6px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .text input,
  .text select {
    padding: 5px 8px;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    background: var(--bg);
    color: var(--text);
    font: inherit;
  }

  .text input:focus,
  .text select:focus {
    outline: none;
    border-color: var(--accent);
  }

  .facts {
    display: grid;
    grid-template-columns: 90px 1fr;
    gap: 6px 10px;
    margin: 10px 0;
    font-size: var(--fs-label);
  }

  .facts dt {
    color: var(--muted);
  }

  .facts dd {
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }

  footer {
    display: flex;
    justify-content: space-between;
    padding: 8px 10px;
    border-top: 1px solid var(--line);
  }

  .empty {
    padding: 18px 16px;
  }

  .keys {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 8px 12px;
    margin: 14px 0 0;
    font-size: var(--fs-label);
  }

  .keys dt {
    color: var(--text);
    white-space: nowrap;
  }

  .keys dd {
    margin: 0;
    color: var(--muted);
  }
</style>
