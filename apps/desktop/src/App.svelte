<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { app, type MeshSlot } from "./lib/store.svelte";
  import { extension, IMAGE_EXTENSIONS, MESH_EXTENSIONS } from "./lib/api";
  import TopBar from "./lib/components/TopBar.svelte";
  import MaterialPanel from "./lib/components/MaterialPanel.svelte";
  import BakePanel from "./lib/components/BakePanel.svelte";
  import SkyPanel from "./lib/components/SkyPanel.svelte";
  import Viewport from "./lib/components/Viewport.svelte";
  import Inspector from "./lib/components/Inspector.svelte";
  import GraphPanel from "./lib/components/GraphPanel.svelte";
  import GraphView from "./lib/components/GraphView.svelte";
  import GraphInspector from "./lib/components/GraphInspector.svelte";
  import ModelsView from "./lib/components/ModelsView.svelte";
  import JobBar from "./lib/components/JobBar.svelte";
  import Palette from "./lib/components/Palette.svelte";
  import ExportProfileDialog from "./lib/components/ExportProfileDialog.svelte";
  import PackProfileDialog from "./lib/components/PackProfileDialog.svelte";
  import CropDialog from "./lib/components/CropDialog.svelte";
  import Toasts from "./lib/components/Toasts.svelte";
  import Icon from "./lib/components/Icon.svelte";

  let drag = $state<{ kind: "image" | "mesh" | "recipe" | "other"; count: number } | null>(null);
  let dropZone: HTMLElement | null = null;

  function kindOf(paths: string[]): "image" | "mesh" | "recipe" | "other" {
    const ext = paths.map(extension);
    if (ext.some((e) => MESH_EXTENSIONS.includes(e))) return "mesh";
    if (ext.some((e) => IMAGE_EXTENSIONS.includes(e))) return "image";
    if (ext.some((e) => e === "toml" || e === "json")) return "recipe";
    return "other";
  }

  function zoneAt(x: number, y: number): HTMLElement | null {
    const el = document.elementFromPoint(x / window.devicePixelRatio, y / window.devicePixelRatio);
    return (el?.closest("[data-drop]") as HTMLElement | null) ?? null;
  }

  function highlight(z: HTMLElement | null) {
    if (z === dropZone) return;
    dropZone?.classList.remove("drop-target");
    dropZone = z;
    dropZone?.classList.add("drop-target");
  }

  function onKey(e: KeyboardEvent) {
    const mod = e.ctrlKey || e.metaKey;
    const typing = (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]");
    if (e.key === "Escape" && app.logOpen && !app.paletteOpen) app.logOpen = false;
    if (!mod) return;
    const k = e.key.toLowerCase();
    if (k === "k") {
      e.preventDefault();
      app.paletteOpen = !app.paletteOpen;
    } else if (k === "o") {
      e.preventDefault();
      void (app.workspace === "bake" ? app.openDialog("mesh", app.bake.low ? "high" : "low") : app.workspace === "graph" ? app.openDialog("recipe") : app.openDialog("image"));
    } else if (k === "e") {
      e.preventDefault();
      void (app.workspace === "bake" ? app.exportBake() : app.workspace === "graph" ? app.exportGraph(e.shiftKey) : app.workspace === "sky" ? app.sky.exportSky(e.shiftKey) : app.exportMaterial(e.shiftKey));
    } else if (k === "s") {
      e.preventDefault();
      void app.saveRecipe();
    } else if (k === "b") {
      e.preventDefault();
      if (app.workspace !== "bake") app.setWorkspace("bake");
      else void app.runBake();
    } else if (!typing && k === "z") {
      e.preventDefault();
      if (e.shiftKey) app.redo();
      else app.undo();
    } else if (!typing && k === "y") {
      e.preventDefault();
      app.redo();
    }
  }

  onMount(() => {
    app.setTheme(app.theme);
    if (import.meta.env.DEV) (window as unknown as { sigmaray: typeof app }).sigmaray = app;
    void app.boot();
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter") {
          drag = { kind: kindOf(p.paths), count: p.paths.length };
          highlight(zoneAt(p.position.x, p.position.y));
        } else if (p.type === "over") {
          highlight(zoneAt(p.position.x, p.position.y));
        } else if (p.type === "drop") {
          const slot = (zoneAt(p.position.x, p.position.y)?.dataset.drop as MeshSlot | undefined) ?? undefined;
          highlight(null);
          drag = null;
          void app.openPaths(p.paths, slot);
        } else {
          highlight(null);
          drag = null;
        }
      })
      .then((u) => (unlisten = u));
    return () => unlisten?.();
  });

  const dragText = $derived(
    !drag
      ? ""
      : drag.kind === "mesh"
        ? drag.count > 1
          ? "Drop to load the meshes. Names with low and high pick their slots."
          : "Drop on a slot, or anywhere to fill the next free one"
        : drag.kind === "image"
          ? app.workspace === "sky"
            ? "Drop to make a sky from this image"
            : "Drop to make a material from this image"
          : drag.kind === "recipe"
            ? "Drop to open the recipe"
            : "Sigmaray can't open this file",
  );
</script>

<svelte:window onkeydown={onKey} />

<div class="app" class:models={app.workspace === "models"}>
  <TopBar />
  <main>
    {#if app.bootError}
      <div class="boot-error">
        <Icon name="warning" size={22} />
        <h1>The engine didn't start</h1>
        <p class="muted">{app.bootError}</p>
        <button class="btn" onclick={() => location.reload()}>Try again</button>
      </div>
    {:else if app.workspace === "models"}
      <ModelsView />
    {:else if app.workspace === "graph"}
      <GraphPanel />
      <GraphView />
      <GraphInspector />
    {:else}
      {#if app.workspace === "bake"}<BakePanel />{:else if app.workspace === "sky"}<SkyPanel />{:else}<MaterialPanel />{/if}
      <Viewport />
      <Inspector />
    {/if}
  </main>
  <JobBar />
</div>

{#if drag}
  <div class="drop" class:bad={drag.kind === "other"}>
    <div class="drop-card">
      <Icon name={drag.kind === "mesh" ? "mesh" : drag.kind === "image" ? "image" : drag.kind === "recipe" ? "layers" : "warning"} size={20} />
      <span>{dragText}</span>
    </div>
  </div>
{/if}

<Palette />
<ExportProfileDialog />
<PackProfileDialog />
<CropDialog />
<Toasts />

<style>
  .app {
    position: relative;
    display: grid;
    grid-template-rows: var(--top) 1fr var(--bar);
    height: 100%;
  }

  main {
    display: grid;
    grid-template-columns: var(--left) 1fr var(--right);
    min-height: 0;
  }

  .models main {
    grid-template-columns: 1fr;
  }

  .boot-error {
    grid-column: 1 / -1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    text-align: center;
    color: var(--danger);
  }

  .boot-error h1 {
    margin: 6px 0 0;
    font-size: var(--fs-lead);
    color: var(--text);
  }

  .boot-error p {
    max-width: 520px;
    margin: 0 0 10px;
    user-select: text;
  }

  .drop {
    position: fixed;
    inset: 0;
    pointer-events: none;
    z-index: 70;
    box-shadow: inset 0 0 0 2px var(--accent);
    display: flex;
    align-items: flex-end;
    justify-content: center;
    padding-bottom: 64px;
  }

  .drop.bad {
    box-shadow: inset 0 0 0 2px var(--danger);
  }

  .drop-card {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 16px;
    border-radius: var(--radius-m);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow);
  }
</style>
