<script lang="ts">
  import { app, type Workspace } from "../store.svelte";
  import Icon from "./Icon.svelte";

  const TABS: { id: Workspace; label: string }[] = [
    { id: "material", label: "Material" },
    { id: "sky", label: "Sky" },
    { id: "bake", label: "Bake" },
    { id: "graph", label: "Graph" },
    { id: "models", label: "Models & keys" },
  ];
</script>

<header class="top">
  <div class="brand" title="Sigmaray {app.info?.version ?? ''}">
    <svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
      <circle cx="9" cy="9" r="7.5" fill="none" stroke="var(--accent)" stroke-width="1.5" />
      <path d="M9 1.5 A7.5 7.5 0 0 1 9 16.5" fill="var(--accent)" opacity="0.35" />
      <circle cx="9" cy="9" r="2" fill="var(--accent)" />
    </svg>
    <span>Sigmaray</span>
  </div>

  <nav class="tabs" aria-label="Workspace">
    {#each TABS as t (t.id)}
      <button class:on={app.workspace === t.id} aria-current={app.workspace === t.id ? "page" : undefined} onclick={() => app.setWorkspace(t.id)}>{t.label}</button>
    {/each}
  </nav>

  <button class="search" onclick={() => (app.paletteOpen = true)} title="Search commands">
    <Icon name="search" size={14} />
    <span>Search commands</span>
    <span class="kbd">Ctrl K</span>
  </button>

  <div class="actions">
    <button class="btn icon ghost" onclick={() => app.undo()} disabled={!app.history.canUndo} title={app.history.canUndo ? `Undo ${app.history.undoLabel} (Ctrl Z)` : "Nothing to undo"} aria-label="Undo"><Icon name="undo" /></button>
    <button class="btn icon ghost" onclick={() => app.redo()} disabled={!app.history.canRedo} title={app.history.canRedo ? `Redo ${app.history.redoLabel} (Ctrl Shift Z)` : "Nothing to redo"} aria-label="Redo"><Icon name="redo" /></button>
    <button class="btn icon ghost" onclick={() => app.saveRecipe()} disabled={app.workspace === "material" ? !app.material : app.workspace === "graph" ? !app.graph.doc : app.workspace === "sky" ? !app.sky.doc : !app.bake.low} title="Save as a recipe for the CLI (Ctrl S)" aria-label="Save recipe"><Icon name="download" /></button>
    <button class="btn icon ghost" onclick={() => app.setTheme(app.theme === "dark" ? "light" : "dark")} title="Switch to {app.theme === 'dark' ? 'light' : 'dark'} theme" aria-label="Toggle theme"><Icon name={app.theme === "dark" ? "sun" : "moon"} /></button>
  </div>
</header>

<style>
  .top {
    display: grid;
    grid-template-columns: var(--left) 1fr auto 1fr;
    align-items: center;
    height: var(--top);
    padding: 0 8px 0 14px;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    font-size: var(--fs-title);
    letter-spacing: -0.01em;
  }

  .tabs {
    display: flex;
    gap: 2px;
  }

  .tabs button {
    border: 0;
    background: none;
    color: var(--muted);
    padding: 6px 12px;
    border-radius: var(--radius-m);
    font-weight: 500;
  }

  .tabs button:hover {
    color: var(--text);
    background: var(--hover);
  }

  .tabs button.on {
    color: var(--text);
    background: var(--raised);
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 300px;
    padding: 5px 8px;
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    background: var(--bg);
    color: var(--faint);
    font-size: var(--fs-label);
  }

  .search span:nth-child(2) {
    flex: 1;
    text-align: left;
  }

  .search:hover {
    border-color: var(--line-strong);
    color: var(--muted);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 2px;
  }
</style>
