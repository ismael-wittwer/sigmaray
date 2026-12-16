<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { app } from "../store.svelte";
  import { inputPath } from "../graph.svelte";
  import { IMAGE_EXTENSIONS, MESH_EXTENSIONS } from "../api";
  import type { OpInfo } from "../types";
  import Icon from "./Icon.svelte";

  const g = app.graph;
  let query = $state("");

  const library = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const groups = new Map<string, OpInfo[]>();
    for (const op of app.ops.values()) {
      const hay = `${op.name} ${op.id} ${op.category} ${op.aliases.join(" ")} ${op.description}`.toLowerCase();
      if (q && !q.split(/\s+/).every((w) => hay.includes(w))) continue;
      groups.set(op.category, [...(groups.get(op.category) ?? []), op]);
    }
    return [...groups.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([cat, ops]) => ({ cat, ops: ops.sort((a, b) => a.name.localeCompare(b.name)) }));
  });

  const inputs = $derived(g.doc ? Object.entries(g.doc.recipe.inputs) : []);
  const outputs = $derived(g.doc?.recipe.outputs ?? []);

  async function addInput() {
    const path = await open({ multiple: false, title: "Add an input", filters: [{ name: "Images and meshes", extensions: [...IMAGE_EXTENSIONS, ...MESH_EXTENSIONS] }] });
    if (typeof path === "string") g.addInput(path);
  }

  function add(op: OpInfo) {
    g.addNode(op.id, g.besideSelection());
  }
</script>

<aside class="panel">
  <header>
    {#if g.doc}
      <input class="name" aria-label="Recipe name" bind:value={g.doc.recipe.name} onchange={() => app.commit("rename graph")} spellcheck="false" />
      <p class="faint">{g.doc.recipe.nodes.length} nodes · {outputs.length} exports · <code>{"{name}"}</code> in file names</p>
    {:else}
      <h2>Node graph</h2>
      <p class="faint">Nothing open yet</p>
    {/if}
  </header>

  <div class="body scroll">
    <section>
      <div class="section-head">
        <h3 class="section-title">Inputs</h3>
        <button class="btn icon ghost" onclick={addInput} title="Add an image or mesh input" aria-label="Add an input"><Icon name="plus" size={14} /></button>
      </div>
      {#each inputs as [name, spec] (name)}
        {@const thumb = g.sources[name]}
        <button class="item" class:on={g.sel?.kind === "input" && g.sel.name === name} onclick={() => (g.sel = { kind: "input", name })}>
          {#if thumb}<img src={thumb} alt="" />{:else}<span class="ph"><Icon name="image" size={14} /></span>{/if}
          <span class="text"><span>{name}</span><span class="faint path" title={inputPath(spec)}>{inputPath(spec) ?? "value"}</span></span>
        </button>
      {:else}
        <button class="add" onclick={addInput}><Icon name="image" size={14} /> Add an image or mesh</button>
      {/each}
    </section>

    <section>
      <h3 class="section-title">Add a node</h3>
      <input class="search" type="search" placeholder="Search {app.ops.size} ops" bind:value={query} aria-label="Search ops" />
      {#each library as grp (grp.cat)}
        <h4>{grp.cat}</h4>
        {#each grp.ops as op (op.id)}
          <button class="op" onclick={() => add(op)} title="{op.description}

{op.versioned_id}">
            <span>{op.name}</span>
            {#if op.capabilities.includes("ai-local") || op.capabilities.includes("network")}<Icon name={op.capabilities.includes("network") ? "cloud" : "sparkle"} size={12} />{/if}
          </button>
        {/each}
      {:else}
        <p class="faint none">No op matches “{query}”.</p>
      {/each}
    </section>
  </div>

  <div class="foot">
    {#if app.graphOutputDir}
      <button class="folder" onclick={() => app.exportGraph(true)} title="Change the export folder"><Icon name="folder" size={14} /><span>{app.graphOutputDir}</span></button>
    {/if}
    {#if g.cloud.length}
      <button class="btn wide" onclick={() => g.runCloud()} title="Live previews skip cloud nodes. This runs them once, after asking."><Icon name="cloud" /> Run {g.cloud.length} cloud {g.cloud.length === 1 ? "node" : "nodes"}</button>
    {/if}
    <div class="two">
      <button class="btn" onclick={() => app.saveRecipe()} disabled={!g.doc}><Icon name="download" /> Save recipe</button>
      <button class="btn" onclick={() => app.copyRecipe()} disabled={!g.doc} title="Copy the recipe as TOML for the CLI or an agent"><Icon name="copy" /> Copy</button>
    </div>
    <button class="btn primary wide" onclick={() => app.exportGraph()} disabled={!outputs.length}>
      <Icon name="export" />
      {outputs.length ? `Export ${outputs.length} ${outputs.length === 1 ? "file" : "files"}` : "No exports yet"}
      <span class="kbd">Ctrl E</span>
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

  header {
    padding: 12px 14px 10px;
    border-bottom: 1px solid var(--line);
  }

  header h2 {
    margin: 0;
    font-size: var(--fs-title);
  }

  header p {
    margin: 3px 0 0;
    font-size: var(--fs-meta);
  }

  .name {
    width: 100%;
    margin: -3px 0 0 -5px;
    padding: 2px 4px;
    border: 1px solid transparent;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    font: inherit;
    font-size: var(--fs-title);
    font-weight: 600;
  }

  .name:hover,
  .name:focus {
    border-color: var(--line-strong);
    outline: none;
  }

  .body {
    flex: 1;
    min-height: 0;
    padding: 6px 10px 12px;
  }

  section + section {
    margin-top: 12px;
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .section-title {
    margin: 8px 4px 6px;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 4px;
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    text-align: left;
  }

  .item:hover {
    background: var(--hover);
  }

  .item.on {
    background: var(--accent-soft);
  }

  .item img,
  .ph {
    width: 30px;
    height: 30px;
    border-radius: 3px;
    object-fit: cover;
    flex: none;
  }

  .ph {
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--raised);
    color: var(--faint);
  }

  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    font-size: var(--fs-label);
  }

  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
    font-size: var(--fs-meta);
  }

  .add {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 8px;
    border: 1px dashed var(--line-strong);
    border-radius: var(--radius-s);
    background: none;
    color: var(--muted);
    font-size: var(--fs-label);
  }

  .add:hover {
    color: var(--text);
    border-color: var(--accent);
  }

  .search {
    width: 100%;
    margin-bottom: 4px;
    padding: 5px 8px;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    background: var(--bg);
    color: var(--text);
    font: inherit;
    font-size: var(--fs-label);
  }

  .search:focus {
    outline: none;
    border-color: var(--accent);
  }

  h4 {
    margin: 10px 4px 2px;
    font-size: var(--fs-meta);
    font-weight: 500;
    color: var(--faint);
    text-transform: capitalize;
  }

  .op {
    display: flex;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    padding: 4px 6px;
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--muted);
    font-size: var(--fs-label);
    text-align: left;
  }

  .op:hover {
    background: var(--hover);
    color: var(--text);
  }

  .none {
    margin: 6px 4px;
    font-size: var(--fs-label);
  }

  .foot {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-top: 1px solid var(--line);
  }

  .two {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 6px;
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
</style>
