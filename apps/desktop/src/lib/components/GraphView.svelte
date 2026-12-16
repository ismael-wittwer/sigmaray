<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { app } from "../store.svelte";
  import { HEADER, NODE_W, portPos, ROW, THUMB, type Item, type Port, type Pos } from "../graph.svelte";
  import { IMAGE_EXTENSIONS, MESH_EXTENSIONS } from "../api";
  import type { OpInfo } from "../types";
  import Icon from "./Icon.svelte";

  const g = app.graph;
  let el = $state<HTMLDivElement>();
  let wire = $state<{ from: Port; start: Pos; end: Pos; hover: Port | null } | null>(null);
  let menu = $state<{ x: number; y: number; at: Pos; from?: Port; query: string; index: number } | null>(null);
  let pointer = { x: 0, y: 0 };

  const posOf = (id: string): Pos => g.doc?.pos[id] ?? { x: 0, y: 0 };
  const isSel = (it: Item) => {
    const s = g.sel;
    return !!s && ((s.kind === "node" && s.id === it.id) || (s.kind === "input" && `in:${s.name}` === it.id) || (s.kind === "output" && `out:${s.index}` === it.id));
  };
  const selId = $derived(g.sel ? (g.sel.kind === "node" ? g.sel.id : g.sel.kind === "input" ? `in:${g.sel.name}` : `out:${g.sel.index}`) : null);

  function toWorld(cx: number, cy: number): Pos {
    const r = el!.getBoundingClientRect();
    return { x: (cx - r.left - g.view.x) / g.view.k, y: (cy - r.top - g.view.y) / g.view.k };
  }

  function drag(move: (e: PointerEvent) => void, up: (e: PointerEvent) => void) {
    const m = (e: PointerEvent) => move(e);
    const u = (e: PointerEvent) => {
      window.removeEventListener("pointermove", m);
      window.removeEventListener("pointerup", u);
      up(e);
    };
    window.addEventListener("pointermove", m);
    window.addEventListener("pointerup", u);
  }

  function onCanvasDown(e: PointerEvent) {
    if (e.button !== 0 && e.button !== 1) return;
    menu = null;
    el?.focus();
    const sx = e.clientX;
    const sy = e.clientY;
    const ox = g.view.x;
    const oy = g.view.y;
    let moved = false;
    drag(
      (m) => {
        if (Math.abs(m.clientX - sx) + Math.abs(m.clientY - sy) > 3) moved = true;
        g.view.x = ox + m.clientX - sx;
        g.view.y = oy + m.clientY - sy;
      },
      () => {
        if (!moved) g.sel = null;
      },
    );
  }

  function select(it: Item) {
    g.sel = it.kind === "node" ? { kind: "node", id: it.id } : it.kind === "input" ? { kind: "input", name: it.title } : { kind: "output", index: Number(it.id.slice(4)) };
  }

  function onNodeDown(e: PointerEvent, it: Item) {
    if (e.button !== 0) return;
    e.stopPropagation();
    menu = null;
    el?.focus();
    select(it);
    const start = { ...posOf(it.id) };
    const sx = e.clientX;
    const sy = e.clientY;
    let moved = false;
    drag(
      (m) => {
        const dx = (m.clientX - sx) / g.view.k;
        const dy = (m.clientY - sy) / g.view.k;
        if (Math.abs(dx) + Math.abs(dy) > 2) moved = true;
        if (moved) g.move(it.id, { x: Math.round((start.x + dx) / 4) * 4, y: Math.round((start.y + dy) / 4) * 4 });
      },
      () => {
        if (moved) app.commit("move node");
      },
    );
  }

  function portAt(cx: number, cy: number): Port | null {
    const d = (document.elementFromPoint(cx, cy) as HTMLElement | null)?.closest<HTMLElement>("[data-port]");
    if (!d) return null;
    const it = g.item(d.dataset.item!);
    const list = d.dataset.dir === "out" ? it?.outs : it?.ins;
    return list?.find((p) => p.name === d.dataset.port) ?? null;
  }

  function onPortDown(e: PointerEvent, p: Port) {
    if (e.button !== 0) return;
    e.stopPropagation();
    menu = null;
    let from = p;
    let detached = false;
    if (p.dir === "in") {
      const s = p.ref ? g.source(p.ref) : null;
      const src = s ? g.item(s.item)?.outs.find((o) => o.name === s.port) : undefined;
      if (!src) return;
      from = src;
      g.disconnect({ item: p.item, port: p.name }, false);
      detached = true;
    }
    const it = g.item(from.item);
    if (!it) return;
    wire = { from, start: portPos(it, posOf(from.item), "out", from.name), end: toWorld(e.clientX, e.clientY), hover: null };
    drag(
      (m) => {
        if (!wire) return;
        wire.end = toWorld(m.clientX, m.clientY);
        const h = portAt(m.clientX, m.clientY);
        wire.hover = h && g.canConnect(from, h) ? h : null;
      },
      (u) => {
        const target = portAt(u.clientX, u.clientY);
        wire = null;
        if (target && g.canConnect(from, target)) g.connect(from, target);
        else if (detached) app.commit("disconnect");
        else if (!target) openMenu(u.clientX, u.clientY, from);
      },
    );
  }

  function onWheel(e: WheelEvent) {
    e.preventDefault();
    const r = el!.getBoundingClientRect();
    const mx = e.clientX - r.left;
    const my = e.clientY - r.top;
    const k = Math.min(2, Math.max(0.25, g.view.k * Math.exp(-e.deltaY * 0.0015)));
    const wx = (mx - g.view.x) / g.view.k;
    const wy = (my - g.view.y) / g.view.k;
    g.view.x = mx - wx * k;
    g.view.y = my - wy * k;
    g.view.k = k;
  }

  function frame() {
    if (!el || !g.doc || !g.items.length) return;
    let x0 = Infinity;
    let y0 = Infinity;
    let x1 = -Infinity;
    let y1 = -Infinity;
    for (const it of g.items) {
      const p = posOf(it.id);
      x0 = Math.min(x0, p.x);
      y0 = Math.min(y0, p.y);
      x1 = Math.max(x1, p.x + NODE_W);
      y1 = Math.max(y1, p.y + HEADER + (it.thumb ? THUMB : 0) + (it.ins.length + it.outs.length) * ROW + 8);
    }
    const r = el.getBoundingClientRect();
    const k = Math.min(1.2, Math.max(0.25, Math.min((r.width - 80) / (x1 - x0), (r.height - 80) / (y1 - y0))));
    g.view.k = k;
    g.view.x = (r.width - (x1 - x0) * k) / 2 - x0 * k;
    g.view.y = (r.height - (y1 - y0) * k) / 2 - y0 * k;
  }

  $effect(() => {
    void g.frameRequest;
    requestAnimationFrame(frame);
  });

  onMount(() => {
    el!.addEventListener("wheel", onWheel, { passive: false });
    return () => el?.removeEventListener("wheel", onWheel);
  });

  // ---------- add menu ----------

  type Entry = { kind: "op"; op: OpInfo } | { kind: "input" } | { kind: "export" };

  function openMenu(cx: number, cy: number, from?: Port) {
    const r = el!.getBoundingClientRect();
    menu = { x: Math.min(cx - r.left, r.width - 280), y: Math.min(cy - r.top, r.height - 340), at: toWorld(cx, cy), from, query: "", index: 0 };
  }

  function score(q: string, s: string): number {
    if (!q) return 1;
    const t = s.toLowerCase();
    if (t.includes(q)) return 10 - t.indexOf(q) / 100;
    let i = 0;
    for (const c of t) if (c === q[i]) i++;
    return i === q.length ? 1 : 0;
  }

  const entries = $derived.by<Entry[]>(() => {
    if (!menu) return [];
    const q = menu.query.trim().toLowerCase();
    const from = menu.from;
    const ops = [...app.ops.values()]
      .filter((op) => !from || op.inputs.some((p) => p.type === from.type))
      .map((op) => ({ op, s: Math.max(score(q, op.name), score(q, op.id) * 0.9, score(q, op.category) * 0.5, ...op.aliases.map((a) => score(q, a))) }))
      .filter((x) => x.s > 0)
      .sort((a, b) => b.s - a.s || a.op.category.localeCompare(b.op.category) || a.op.name.localeCompare(b.op.name))
      .map((x): Entry => ({ kind: "op", op: x.op }));
    const extra: Entry[] = [];
    if (from?.type === "image" && score(q, "export output file") > 0) extra.push({ kind: "export" });
    if (!from && score(q, "image input file mesh") > 0) extra.push({ kind: "input" });
    return [...extra, ...ops].slice(0, 60);
  });

  async function pick(entry: Entry) {
    const m = menu;
    menu = null;
    if (!m) return;
    if (entry.kind === "op") g.addNode(entry.op.id, m.at, m.from ? { item: m.from.item, port: m.from.name, type: m.from.type } : undefined);
    else if (entry.kind === "export" && m.from) g.addOutput({ item: m.from.item, port: m.from.name }, m.at);
    else if (entry.kind === "input") {
      const path = await open({ multiple: false, title: "Add an input", filters: [{ name: "Images and meshes", extensions: [...IMAGE_EXTENSIONS, ...MESH_EXTENSIONS] }] });
      if (typeof path === "string") g.addInput(path, m.at);
    }
    el?.focus();
  }

  function onMenuKey(e: KeyboardEvent) {
    if (!menu) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      menu.index = (menu.index + (e.key === "ArrowDown" ? 1 : -1) + entries.length) % Math.max(1, entries.length);
      document.getElementById(`gm-${menu.index}`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (entries[menu.index]) void pick(entries[menu.index]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      menu = null;
      el?.focus();
    }
  }

  function onKey(e: KeyboardEvent) {
    if (app.paletteOpen || menu) return;
    if ((e.target as HTMLElement).closest("input, textarea, select, [contenteditable]")) return;
    const k = e.key.toLowerCase();
    if (k === "delete" || k === "backspace") {
      if (g.sel) {
        e.preventDefault();
        g.removeSelected();
      }
    } else if (k === "tab" || (k === "a" && e.shiftKey)) {
      e.preventDefault();
      const r = el!.getBoundingClientRect();
      const inside = pointer.x > r.left && pointer.x < r.right && pointer.y > r.top && pointer.y < r.bottom;
      openMenu(inside ? pointer.x : r.left + r.width / 2 - 130, inside ? pointer.y : r.top + r.height / 3);
    } else if (k === "f" && !e.ctrlKey && !e.metaKey) {
      frame();
    } else if (k === "d" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      g.duplicateSelected();
    }
  }

  function curve(a: Pos, b: Pos): string {
    const dx = Math.max(40, Math.abs(b.x - a.x) / 2);
    return `M${a.x},${a.y} C${a.x + dx},${a.y} ${b.x - dx},${b.y} ${b.x},${b.y}`;
  }

  function hue(s: string): number {
    let h = 0;
    for (const c of s) h = (h * 31 + c.charCodeAt(0)) % 360;
    return h;
  }

  const edgePaths = $derived(
    g.edges.flatMap((e) => {
      const a = g.item(e.from.item);
      const b = g.item(e.to.item);
      if (!a || !b) return [];
      const hot = selId === e.from.item || selId === e.to.item;
      return [{ key: `${e.from.item}.${e.from.port}>${e.to.item}.${e.to.port}`, d: curve(portPos(a, posOf(a.id), "out", e.from.port), portPos(b, posOf(b.id), "in", e.to.port)), type: e.type, hot }];
    }),
  );
</script>

<svelte:window onkeydown={onKey} onpointermove={(e) => (pointer = { x: e.clientX, y: e.clientY })} />

<section class="graph" aria-label="Node graph">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    class="canvas"
    bind:this={el}
    tabindex="0"
    role="application"
    aria-label="Node graph canvas. Tab adds a node, Delete removes the selection, F frames everything."
    onpointerdown={onCanvasDown}
    ondblclick={(e) => openMenu(e.clientX, e.clientY)}
    oncontextmenu={(e) => {
      e.preventDefault();
      openMenu(e.clientX, e.clientY);
    }}
    style:--grid="{24 * g.view.k}px"
    style:background-position="{g.view.x}px {g.view.y}px"
  >
    <div class="world" style:transform="translate({g.view.x}px, {g.view.y}px) scale({g.view.k})">
      <svg class="edges" width="1" height="1" aria-hidden="true">
        {#each edgePaths as p (p.key)}
          <path d={p.d} class="edge {p.type}" class:hot={p.hot} />
        {/each}
        {#if wire}
          <path d={curve(wire.start, wire.hover ? portPos(g.item(wire.hover.item)!, posOf(wire.hover.item), "in", wire.hover.name) : wire.end)} class="edge live {wire.from.type}" />
        {/if}
      </svg>

      {#each g.items as it (it.id)}
        {@const p = posOf(it.id)}
        {@const thumb = g.thumbOf(it)}
        {@const err = g.errors[it.id]}
        {@const blocked = g.blocked.has(it.id)}
        <div
          class="node {it.kind}"
          class:selected={isSel(it)}
          class:blocked
          class:running={g.running === it.id}
          class:failed={!!err}
          style:left="{p.x}px"
          style:top="{p.y}px"
          style:width="{NODE_W}px"
          style:--cat="hsl({hue(it.op?.category ?? it.kind)} 55% 62%)"
          role="button"
          tabindex="-1"
          aria-label="{it.title} ({it.subtitle})"
          onpointerdown={(e) => onNodeDown(e, it)}
          ondblclick={(e) => e.stopPropagation()}
        >
          <header style:height="{HEADER}px" title={it.op?.description ?? it.subtitle}>
            <Icon name={it.kind === "input" ? (it.outs[0]?.type === "mesh" ? "mesh" : "image") : it.kind === "output" ? "export" : "dot"} size={14} />
            <span class="title">{it.title}</span>
            {#if err}<span class="err" title={err}><Icon name="warning" size={13} /></span>{:else}<span class="sub">{it.kind === "output" ? "" : it.subtitle}</span>{/if}
          </header>
          {#if it.thumb}
            <div class="thumb" style:height="{THUMB}px">
              {#if thumb}<img src={thumb} alt="" draggable="false" />{:else}<span class="faint">{blocked ? "Connect the inputs" : g.held.has(it.id) ? "Waits for Run cloud nodes" : "…"}</span>{/if}
            </div>
          {/if}
          {#each it.outs as port (port.name)}
            <div class="row out" style:height="{ROW}px">
              <span class="label">{port.label}</span>
              <span
                class="dot {port.type}"
                class:target={wire?.hover === port}
                data-port={port.name}
                data-item={it.id}
                data-dir="out"
                role="button"
                tabindex="-1"
                aria-label="Output {port.label}. Drag to connect."
                onpointerdown={(e) => onPortDown(e, port)}
              ></span>
            </div>
          {/each}
          {#each it.ins as port (port.name)}
            <div class="row in" style:height="{ROW}px">
              <span
                class="dot {port.type}"
                class:open={!port.ref}
                class:missing={port.required && !port.ref}
                class:can={!!wire && g.canConnect(wire.from, port)}
                class:target={wire?.hover === port}
                data-port={port.name}
                data-item={it.id}
                data-dir="in"
                role="button"
                tabindex="-1"
                aria-label="Input {port.label}{port.ref ? `, connected to ${port.ref}. Drag to disconnect.` : ''}"
                onpointerdown={(e) => onPortDown(e, port)}
              ></span>
              <span class="label" class:missing={port.required && !port.ref} title={it.kind === "output" ? it.subtitle : undefined}>{port.label}{#if port.required && !port.ref && it.kind === "node"}<span class="req"> required</span>{/if}</span>
            </div>
          {/each}
        </div>
      {/each}
    </div>

    {#if !g.doc || !g.items.length}
      <div class="empty">
        <Icon name="layers" size={28} />
        <h2>Build a material as a node graph</h2>
        <p class="muted">Every op is a node. Connect outputs to inputs, tick Export on the maps you want, and save it as a recipe the CLI and agents can run.</p>
        <div class="actions">
          {#if app.material}<button class="btn primary" onclick={() => app.materialToGraph()}><Icon name="layers" /> Start from {app.material.name}</button>{/if}
          <button class="btn" onclick={() => openMenu((el?.getBoundingClientRect().left ?? 0) + 120, (el?.getBoundingClientRect().top ?? 0) + 120)}><Icon name="plus" /> Add a node</button>
          <button class="btn" onclick={() => app.openDialog("recipe")}><Icon name="open" /> Open a recipe</button>
        </div>
        <p class="faint hint">Double-click or press Tab to add a node. Drag between ports to connect.</p>
      </div>
    {/if}

    {#if menu}
      <div class="menu" style:left="{menu.x}px" style:top="{menu.y}px" role="dialog" aria-label="Add a node" tabindex="-1" onpointerdown={(e) => e.stopPropagation()}>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          autofocus
          placeholder={menu.from ? `Add a node that takes ${menu.from.type === "image" ? "an image" : `a ${menu.from.type}`}` : "Add a node"}
          bind:value={menu.query}
          oninput={() => menu && (menu.index = 0)}
          onkeydown={onMenuKey}
          onblur={() => setTimeout(() => (menu = document.activeElement?.closest(".menu") ? menu : null), 120)}
        />
        <ul class="scroll">
          {#each entries as entry, i (entry.kind === "op" ? entry.op.id : entry.kind)}
            <li>
              <button id="gm-{i}" class:on={i === menu.index} onmouseenter={() => menu && (menu.index = i)} onclick={() => pick(entry)}>
                {#if entry.kind === "op"}
                  <span class="cat" style:--cat="hsl({hue(entry.op.category)} 55% 62%)"></span>
                  <span class="name">{entry.op.name}</span>
                  <span class="faint">{entry.op.category}</span>
                {:else if entry.kind === "export"}
                  <Icon name="export" size={14} /><span class="name">Export to a file</span>
                {:else}
                  <Icon name="image" size={14} /><span class="name">Image or mesh input…</span>
                {/if}
              </button>
            </li>
          {:else}
            <li class="none faint">No matching op</li>
          {/each}
        </ul>
      </div>
    {/if}

    {#if g.doc && g.items.length}
      <div class="tools">
        <button class="btn icon ghost" onclick={() => openMenu((el?.getBoundingClientRect().left ?? 0) + 60, (el?.getBoundingClientRect().top ?? 0) + 60)} title="Add a node (Tab)" aria-label="Add a node"><Icon name="plus" /></button>
        <button class="btn icon ghost" onclick={() => g.tidy()} title="Tidy the layout" aria-label="Tidy the layout"><Icon name="grid" /></button>
        <button class="btn icon ghost" onclick={frame} title="Frame everything (F)" aria-label="Frame everything"><Icon name="target" /></button>
        <span class="zoom faint">{Math.round(g.view.k * 100)}%</span>
      </div>
    {/if}
  </div>
</section>

<style>
  .graph {
    position: relative;
    min-width: 0;
    min-height: 0;
    display: flex;
  }

  .canvas {
    position: relative;
    flex: 1;
    overflow: hidden;
    outline: none;
    background-color: var(--bg);
    background-image: radial-gradient(circle, var(--line) 1px, transparent 1.2px);
    background-size: var(--grid) var(--grid);
    cursor: default;
    user-select: none;
  }

  .world {
    position: absolute;
    left: 0;
    top: 0;
    transform-origin: 0 0;
  }

  .edges {
    position: absolute;
    overflow: visible;
    pointer-events: none;
  }

  .edge {
    fill: none;
    stroke: var(--line-strong);
    stroke-width: 2;
    opacity: 0.9;
  }

  .edge.image {
    stroke: color-mix(in srgb, var(--accent) 55%, var(--line-strong));
  }

  .edge.mesh {
    stroke: color-mix(in srgb, var(--ok) 60%, var(--line-strong));
  }

  .edge.scalar,
  .edge.json,
  .edge.text {
    stroke: color-mix(in srgb, var(--warn) 55%, var(--line-strong));
  }

  .edge.hot {
    stroke-width: 2.6;
    opacity: 1;
    stroke: var(--accent);
  }

  .edge.live {
    stroke-dasharray: 6 4;
    stroke: var(--accent);
  }

  .node {
    position: absolute;
    border-radius: var(--radius-m);
    background: var(--panel);
    box-shadow:
      0 0 0 1px var(--line-strong),
      0 4px 14px rgba(0, 0, 0, 0.25);
    font-size: var(--fs-label);
    padding-bottom: 8px;
  }

  .node.selected {
    box-shadow:
      0 0 0 2px var(--accent),
      0 6px 20px rgba(0, 0, 0, 0.35);
  }

  .node.running header {
    background: linear-gradient(90deg, var(--accent-soft), transparent);
  }

  .node.failed {
    box-shadow:
      0 0 0 1.5px var(--danger),
      0 4px 14px rgba(0, 0, 0, 0.25);
  }

  .node.blocked .thumb {
    opacity: 0.55;
  }

  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 8px;
    border-bottom: 1px solid var(--line);
    border-top: 2px solid var(--cat);
    border-radius: var(--radius-m) var(--radius-m) 0 0;
    cursor: grab;
    color: var(--muted);
  }

  .node.input header,
  .node.output header {
    border-top-color: var(--line-strong);
  }

  .title {
    color: var(--text);
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sub {
    margin-left: auto;
    color: var(--faint);
    font-size: var(--fs-meta);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 70px;
  }

  .err {
    margin-left: auto;
    display: flex;
    color: var(--danger);
  }

  .thumb {
    display: flex;
    align-items: center;
    justify-content: center;
    margin: 6px 8px 0;
    border-radius: var(--radius-s);
    background: repeating-conic-gradient(var(--checker-a) 0 25%, var(--checker-b) 0 50%) 0 0 / 12px 12px;
    overflow: hidden;
  }

  .thumb img {
    max-width: 100%;
    max-height: 100%;
    image-rendering: auto;
  }

  .thumb span {
    font-size: var(--fs-meta);
  }

  .row {
    position: relative;
    display: flex;
    align-items: center;
    padding: 0 12px;
    color: var(--muted);
  }

  .row.out {
    justify-content: flex-end;
  }

  .label {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .label.missing {
    color: var(--warn);
  }

  .req {
    color: var(--faint);
    font-size: var(--fs-meta);
  }

  .dot {
    position: absolute;
    top: 50%;
    width: 11px;
    height: 11px;
    margin-top: -5.5px;
    border-radius: 50%;
    background: color-mix(in srgb, var(--accent) 75%, var(--panel));
    box-shadow: 0 0 0 2px var(--panel);
    cursor: crosshair;
  }

  .row.out .dot {
    right: -5.5px;
  }

  .row.in .dot {
    left: -5.5px;
  }

  .dot.mesh {
    background: var(--ok);
  }

  .dot.scalar,
  .dot.json,
  .dot.text {
    background: var(--warn);
  }

  .dot.open {
    background: var(--panel);
    box-shadow:
      0 0 0 2px var(--panel),
      inset 0 0 0 1.5px var(--line-strong);
  }

  .dot.missing {
    box-shadow:
      0 0 0 2px var(--panel),
      inset 0 0 0 1.5px var(--warn);
  }

  .dot.can {
    box-shadow:
      0 0 0 2px var(--panel),
      0 0 0 4px var(--accent-soft),
      inset 0 0 0 1.5px var(--accent);
  }

  .dot.target,
  .dot:hover {
    transform: scale(1.3);
  }

  .empty {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    text-align: center;
    pointer-events: none;
    color: var(--muted);
  }

  .empty h2 {
    margin: 8px 0 0;
    font-size: var(--fs-lead);
    color: var(--text);
  }

  .empty p {
    max-width: 440px;
    margin: 0;
    line-height: 1.5;
  }

  .empty .actions {
    display: flex;
    gap: 8px;
    margin: 14px 0 6px;
    pointer-events: auto;
  }

  .empty .hint {
    font-size: var(--fs-label);
  }

  .menu {
    position: absolute;
    z-index: 5;
    width: 270px;
    display: flex;
    flex-direction: column;
    border-radius: var(--radius-m);
    background: var(--raised);
    border: 1px solid var(--line-strong);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .menu input {
    border: 0;
    border-bottom: 1px solid var(--line);
    padding: 9px 10px;
    background: transparent;
    color: var(--text);
    font: inherit;
    outline: none;
  }

  .menu ul {
    list-style: none;
    margin: 0;
    padding: 4px;
    max-height: 300px;
  }

  .menu li button {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 5px 8px;
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    text-align: left;
    font-size: var(--fs-label);
  }

  .menu li button.on {
    background: var(--accent-soft);
  }

  .menu .name {
    flex: 1;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .menu .cat {
    width: 8px;
    height: 8px;
    border-radius: 2px;
    background: var(--cat);
    flex: none;
  }

  .menu .none {
    padding: 8px;
    font-size: var(--fs-label);
  }

  .tools {
    position: absolute;
    left: 10px;
    bottom: 10px;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: var(--radius-m);
    background: var(--panel);
    border: 1px solid var(--line);
  }

  .zoom {
    min-width: 42px;
    text-align: center;
    font-size: var(--fs-meta);
    font-variant-numeric: tabular-nums;
  }
</style>
