<script lang="ts">
  import { app } from "../store.svelte";
  import { MAPS } from "../material";
  import Icon from "./Icon.svelte";

  interface Command {
    id: string;
    title: string;
    group: string;
    keys?: string;
    hint?: string;
    run: () => void;
  }

  let query = $state("");
  let index = $state(0);
  let input: HTMLInputElement | undefined = $state();
  let list: HTMLDivElement | undefined = $state();

  const commands = $derived.by<Command[]>(() => {
    const c: Command[] = [];
    const mat = !!app.material;
    c.push({ id: "open", title: "Open image", group: "File", keys: "Ctrl O", run: () => void app.openDialog("image") });
    c.push({ id: "open-recipe", title: "Open recipe", group: "File", run: () => void app.openDialog("recipe") });
    if (mat) {
      c.push({ id: "export", title: "Export maps", group: "File", keys: "Ctrl E", run: () => void app.exportMaterial() });
      c.push({ id: "export-to", title: "Export maps to a folder…", group: "File", run: () => void app.exportMaterial(true) });
      c.push({ id: "batch", title: "Batch a folder…", group: "File", hint: "Apply this material to every image in a folder", run: () => void app.batchFolder() });
      c.push({ id: "material-graph", title: "Edit the material as a node graph", group: "Workspace", run: () => app.materialToGraph() });
    }
    if (app.sky.doc) {
      c.push({ id: "sky-export", title: "Export sky", group: "Sky", keys: app.workspace === "sky" ? "Ctrl E" : undefined, run: () => void app.sky.exportSky() });
      c.push({ id: "sky-export-to", title: "Export sky to a folder…", group: "Sky", run: () => void app.sky.exportSky(true) });
      c.push({ id: "sky-repair", title: app.sky.doc.repair.enabled ? "Stop repairing the sky" : "Repair the sky's seams and poles", group: "Sky", run: () => app.sky.toggleRepair() });
      if (app.sky.cloudPending) c.push({ id: "sky-cloud", title: "Run the sky with cloud steps", group: "Sky", run: () => void app.sky.runCloud() });
    }
    c.push({
      id: "sky-open",
      title: "Make a sky from an image…",
      group: "Sky",
      hint: "Panorama, cube map, mirror ball or photo",
      run: () => {
        app.setWorkspace("sky");
        void app.openDialog("image");
      },
    });
    if (app.workspace === "graph") {
      c.push({ id: "graph-new", title: "New node graph", group: "Graph", run: () => app.graph.newGraph() });
      if (app.graph.doc) {
        c.push({ id: "graph-export", title: "Export graph outputs", group: "Graph", keys: "Ctrl E", run: () => void app.exportGraph() });
        c.push({ id: "graph-tidy", title: "Tidy the layout", group: "Graph", run: () => app.graph.tidy() });
      }
    }
    if (mat || app.bake.low || app.graph.doc || app.sky.doc) {
      c.push({ id: "save-recipe", title: "Save as recipe", group: "File", keys: "Ctrl S", hint: "Re-run it later with sigmaray run", run: () => void app.saveRecipe() });
      c.push({ id: "copy-recipe", title: "Copy recipe", group: "File", hint: "TOML for the CLI or an agent", run: () => void app.copyRecipe() });
    }
    c.push({ id: "ws-material", title: "Go to Material", group: "Workspace", run: () => app.setWorkspace("material") });
    c.push({ id: "ws-sky", title: "Go to Sky", group: "Workspace", hint: "Seamless skies and projection conversion", run: () => app.setWorkspace("sky") });
    c.push({ id: "ws-bake", title: "Go to Bake", group: "Workspace", run: () => app.setWorkspace("bake") });
    c.push({ id: "ws-graph", title: "Go to Graph", group: "Workspace", hint: "Edit any recipe as a node graph", run: () => app.setWorkspace("graph") });
    c.push({ id: "ws-models", title: "Go to Models & keys", group: "Workspace", run: () => app.setWorkspace("models") });
    if (app.bake.low && app.bake.high) c.push({ id: "bake", title: "Bake", group: "Bake", keys: "Ctrl B", run: () => void app.runBake() });
    c.push({ id: "bake-low", title: "Choose the low-poly mesh", group: "Bake", run: () => void app.openDialog("mesh", "low") });
    c.push({ id: "bake-high", title: "Choose the high-poly mesh", group: "Bake", run: () => void app.openDialog("mesh", "high") });
    if (mat) {
      c.push({ id: "full-set", title: "Generate full PBR set", group: "Material", run: () => app.generateAll() });
      c.push({ id: "crop", title: app.material!.crop ? "Edit the source crop" : "Crop the source", group: "Material", hint: "Aspect locks, power-of-two sizes and snapping", run: () => (app.cropOpen = true) });
      if (app.material!.crop) c.push({ id: "crop-remove", title: "Remove the source crop", group: "Material", run: () => app.setCrop(null) });
      c.push({ id: "tileable", title: app.material!.tiling.enabled ? "Stop making tileable" : "Make tileable", group: "Material", run: () => app.toggleStep("tiling") });
      if (app.cloudPending) c.push({ id: "cloud", title: "Run with cloud steps", group: "Material", run: () => void app.runCloud() });
      for (const m of MAPS) {
        c.push({ id: `sel-${m.id}`, title: `Show ${m.label.toLowerCase()}`, group: "Maps", hint: m.hint, run: () => app.select(m.id) });
        c.push({ id: `tog-${m.id}`, title: `${app.material!.maps[m.id].enabled ? "Don't export" : "Export"} ${m.label.toLowerCase()}`, group: "Maps", run: () => app.toggleStep(m.id) });
      }
      for (const p of app.presets) c.push({ id: `preset-${p.id}`, title: `Export for ${p.name}`, group: "Presets", hint: p.description, run: () => app.setPreset(p.id) });
    }
    c.push({ id: "preset-new", title: "New export profile", group: "Presets", hint: "Naming, image format and normal convention", run: () => app.editPreset() });
    if (app.info) c.push({ id: "preset-edit", title: app.preset()?.builtin ? `Customize ${app.preset()?.name}` : `Edit ${app.preset()?.name}`, group: "Presets", run: () => app.editPreset(app.preset()?.id) });
    c.push({ id: "pack-new", title: "New packing profile", group: "Presets", hint: "Which maps go into the R, G, B and A channels", run: () => app.editPackProfile() });
    for (const p of app.packProfiles.filter((q) => !q.builtin)) c.push({ id: `pack-edit-${p.id}`, title: `Edit packing ${p.name}`, group: "Presets", run: () => app.editPackProfile(p.id) });
    for (const [mode, label, key] of [["2d", "2D", "1"], ["3d", "3D", "2"], ["tile", "Tile", "3"], ["compare", "Compare", "4"]] as const) {
      c.push({ id: `view-${mode}`, title: `${label} view`, group: "View", keys: key, run: () => (app.view.mode = mode) });
    }
    if (mat) c.push({ id: "pin", title: "Pin for comparison", group: "View", keys: "P", run: () => void app.pinCompare() });
    c.push({ id: "refine", title: app.view.refine ? "Stop refining to full resolution" : "Refine previews to full resolution", group: "View", run: () => { app.view.refine = !app.view.refine; app.savePrefs(); } });
    c.push({ id: "theme", title: app.theme === "dark" ? "Light theme" : "Dark theme", group: "View", run: () => app.setTheme(app.theme === "dark" ? "light" : "dark") });
    c.push({ id: "log", title: app.logOpen ? "Hide the log" : "Show the log", group: "View", run: () => (app.logOpen = !app.logOpen) });
    if (app.history.canUndo) c.push({ id: "undo", title: `Undo ${app.history.undoLabel}`, group: "Edit", keys: "Ctrl Z", run: () => app.undo() });
    if (app.history.canRedo) c.push({ id: "redo", title: `Redo ${app.history.redoLabel}`, group: "Edit", keys: "Ctrl Shift Z", run: () => app.redo() });
    return c;
  });

  /** Subsequence match; consecutive letters and word starts score higher. */
  function score(text: string, q: string): number {
    if (!q) return 1;
    const t = text.toLowerCase();
    let s = 0;
    let at = 0;
    let run = 0;
    for (const ch of q.toLowerCase()) {
      if (ch === " ") continue;
      const i = t.indexOf(ch, at);
      if (i < 0) return 0;
      run = i === at ? run + 1 : 0;
      s += 1 + run * 2 + (i === 0 || t[i - 1] === " " ? 3 : 0);
      at = i + 1;
    }
    return s - t.length * 0.01;
  }

  const results = $derived(
    commands
      .map((c) => ({ c, s: Math.max(score(c.title, query), score(`${c.group} ${c.title}`, query) * 0.8) }))
      .filter((x) => x.s > 0)
      .sort((a, b) => (query ? b.s - a.s : 0))
      .slice(0, 60)
      .map((x) => x.c),
  );

  $effect(() => {
    void query;
    index = 0;
  });

  $effect(() => {
    if (app.paletteOpen) {
      query = "";
      queueMicrotask(() => input?.focus());
    }
  });

  $effect(() => {
    list?.querySelector(`[data-i="${index}"]`)?.scrollIntoView({ block: "nearest" });
  });

  function run(c: Command) {
    app.paletteOpen = false;
    c.run();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      index = Math.min(results.length - 1, index + 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      index = Math.max(0, index - 1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (results[index]) run(results[index]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      app.paletteOpen = false;
    }
  }
</script>

{#if app.paletteOpen}
  <div class="scrim" role="presentation" onclick={() => (app.paletteOpen = false)}></div>
  <div class="palette" role="dialog" aria-label="Commands" aria-modal="true">
    <div class="field">
      <Icon name="search" size={15} />
      <input bind:this={input} bind:value={query} onkeydown={onKey} placeholder="Type a command" spellcheck="false" aria-label="Search commands" />
    </div>
    <div class="list scroll" bind:this={list} role="listbox">
      {#each results as c, i (c.id)}
        <button class="item" class:on={i === index} data-i={i} role="option" aria-selected={i === index} onclick={() => run(c)} onmousemove={() => (index = i)}>
          <span class="title">{c.title}</span>
          {#if c.hint}<span class="hint">{c.hint}</span>{/if}
          <span class="group">{c.group}</span>
          {#if c.keys}<span class="kbd">{c.keys}</span>{/if}
        </button>
      {:else}
        <p class="none">No command matches “{query}”.</p>
      {/each}
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.25);
    z-index: 60;
  }

  .palette {
    position: fixed;
    top: 72px;
    left: 50%;
    transform: translateX(-50%);
    width: min(620px, calc(100vw - 40px));
    max-height: min(520px, calc(100vh - 120px));
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    box-shadow: var(--shadow);
    z-index: 61;
    overflow: hidden;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--line);
    color: var(--muted);
  }

  .field input {
    flex: 1;
    border: 0;
    background: none;
    padding: 0;
    font-size: var(--fs-title);
  }

  .list {
    padding: 6px;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-radius: var(--radius-m);
    background: none;
    text-align: left;
  }

  .item.on {
    background: var(--accent-soft);
  }

  .title {
    white-space: nowrap;
  }

  .hint {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--faint);
    font-size: var(--fs-label);
  }

  .group {
    margin-left: auto;
    color: var(--faint);
    font-size: var(--fs-meta);
  }

  .none {
    padding: 14px;
    margin: 0;
    color: var(--muted);
  }
</style>
