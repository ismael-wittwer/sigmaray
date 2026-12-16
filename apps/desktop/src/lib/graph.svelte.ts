import { api, dirname, errorMessage, extension, MESH_EXTENSIONS, stem, thumbUrl } from "./api";
import { cloudSteps, withoutCloud } from "./cloud";
import { prettify } from "./schema";
import type { Store } from "./store.svelte";
import type { JobDone, JobEvent, OpInfo, PortSpec, Recipe, RecipeNode, ValueView } from "./types";

export const NODE_W = 188;
export const HEADER = 30;
export const ROW = 22;
export const THUMB = 108;
const GAP_X = 72;
const GAP_Y = 28;

export type PortType = PortSpec["type"];
export interface Pos {
  x: number;
  y: number;
}
/** A node id, `in:<input name>` or `out:<output index>`. */
export type ItemId = string;
export type GraphSel = { kind: "node"; id: string } | { kind: "input"; name: string } | { kind: "output"; index: number } | null;

export interface GraphDoc {
  recipe: Recipe;
  pos: Record<ItemId, Pos>;
  path: string | null;
}

export interface Port {
  item: ItemId;
  name: string;
  dir: "in" | "out";
  type: PortType;
  label: string;
  required?: boolean;
  ref?: string;
}

export interface Item {
  id: ItemId;
  kind: "node" | "input" | "output";
  title: string;
  subtitle: string;
  ins: Port[];
  outs: Port[];
  thumb: boolean;
  op?: OpInfo;
}

export interface Edge {
  from: { item: ItemId; port: string };
  to: { item: ItemId; port: string };
  type: PortType;
}

export const opId = (op: string) => op.split("@")[0];
const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v));
const absolute = (p: string) => /^([a-zA-Z]:|[\\/])/.test(p);

export function inputPath(spec: Recipe["inputs"][string]): string | undefined {
  return typeof spec === "string" ? spec : spec?.path;
}

function inputType(spec: Recipe["inputs"][string]): PortType {
  const path = inputPath(spec);
  if (path) return MESH_EXTENSIONS.includes(extension(path)) ? "mesh" : "image";
  const value = typeof spec === "object" ? spec.value : undefined;
  return typeof value === "number" ? "scalar" : typeof value === "string" ? "text" : "json";
}

export function itemHeight(it: Item): number {
  return HEADER + (it.thumb ? THUMB : 0) + (it.outs.length + it.ins.length) * ROW + 8;
}

/** Canvas position of a port's connector dot. Outputs are listed above inputs. */
export function portPos(it: Item, p: Pos, dir: "in" | "out", name: string): Pos {
  const top = p.y + HEADER + (it.thumb ? THUMB : 0);
  if (dir === "out") return { x: p.x + NODE_W, y: top + Math.max(0, it.outs.findIndex((o) => o.name === name)) * ROW + ROW / 2 };
  return { x: p.x, y: top + (it.outs.length + Math.max(0, it.ins.findIndex((i) => i.name === name))) * ROW + ROW / 2 };
}

export class GraphStore {
  doc = $state<GraphDoc | null>(null);
  sel = $state<GraphSel>(null);
  values = $state<Record<string, ValueView>>({});
  errors = $state<Record<string, string>>({});
  running = $state<string | null>(null);
  sources = $state<Record<string, string>>({});
  /** Cloud nodes and what reads from them; live previews skip them until "Run cloud nodes". */
  held = $state<Set<string>>(new Set());
  view = $state({ x: 40, y: 40, k: 1 });
  /** Bumped to ask the canvas to frame everything. */
  frameRequest = $state(0);

  private job: string | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private app: Store) {}

  // ---------- derived structure ----------

  items = $derived.by<Item[]>(() => {
    const doc = this.doc;
    if (!doc) return [];
    const r = doc.recipe;
    const out: Item[] = [];
    for (const [name, spec] of Object.entries(r.inputs)) {
      const type = inputType(spec);
      const path = inputPath(spec);
      out.push({ id: `in:${name}`, kind: "input", title: name, subtitle: path ? stem(path) : "value", ins: [], outs: [{ item: `in:${name}`, name: "value", dir: "out", type, label: type === "image" ? "Image" : prettify(type) }], thumb: type === "image" });
    }
    for (const n of r.nodes) {
      const op = this.app.op(opId(n.op));
      const ins: Port[] = (op?.inputs ?? []).map((p) => ({ item: n.id, name: p.name, dir: "in", type: p.type, label: prettify(p.name), required: p.required, ref: n.inputs[p.name] }));
      for (const [k, ref] of Object.entries(n.inputs)) if (!ins.some((p) => p.name === k)) ins.push({ item: n.id, name: k, dir: "in", type: "image", label: prettify(k), ref });
      const outs: Port[] = (op?.outputs ?? []).map((p) => ({ item: n.id, name: p.name, dir: "out", type: p.type, label: prettify(p.name) }));
      out.push({ id: n.id, kind: "node", title: op?.name ?? n.op, subtitle: n.id, ins, outs, thumb: outs.some((o) => o.type === "image"), op });
    }
    r.outputs.forEach((o, i) => {
      const src = this.source(o.from);
      out.push({ id: `out:${i}`, kind: "output", title: "Export", subtitle: o.path, ins: [{ item: `out:${i}`, name: "from", dir: "in", type: src?.type ?? "image", label: o.path.split(/[\\/]/).pop() ?? o.path, required: true, ref: o.from }], outs: [], thumb: false });
    });
    return out;
  });

  edges = $derived.by<Edge[]>(() => {
    const doc = this.doc;
    if (!doc) return [];
    const list: Edge[] = [];
    for (const n of doc.recipe.nodes) {
      for (const [port, ref] of Object.entries(n.inputs)) {
        const s = this.source(ref);
        if (s) list.push({ from: { item: s.item, port: s.port }, to: { item: n.id, port }, type: s.type });
      }
    }
    doc.recipe.outputs.forEach((o, i) => {
      const s = this.source(o.from);
      if (s) list.push({ from: { item: s.item, port: s.port }, to: { item: `out:${i}`, port: "from" }, type: s.type });
    });
    return list;
  });

  item(id: ItemId): Item | undefined {
    return this.items.find((i) => i.id === id);
  }

  node(id: string): RecipeNode | undefined {
    return this.doc?.recipe.nodes.find((n) => n.id === id);
  }

  /** The graph item and output port a recipe reference (`input`, `node` or `node.port`) points at. */
  source(ref: string): { item: ItemId; port: string; type: PortType } | null {
    const r = this.doc?.recipe;
    if (!r) return null;
    if (ref in r.inputs) return { item: `in:${ref}`, port: "value", type: inputType(r.inputs[ref]) };
    const [id, port] = ref.split(".", 2);
    const n = r.nodes.find((x) => x.id === id);
    if (!n) return null;
    const outs = this.app.op(opId(n.op))?.outputs ?? [];
    const o = port ? outs.find((x) => x.name === port) : outs[0];
    return { item: id, port: o?.name ?? port ?? "out", type: o?.type ?? "image" };
  }

  /** Value key of a port's result (`node.port`). */
  valueKey(item: ItemId, port: string): string {
    return `${item}.${port}`;
  }

  thumbOf(it: Item): string | null {
    if (it.kind === "input") return this.sources[it.title] ?? null;
    if (it.kind !== "node") return null;
    const o = it.outs.find((p) => p.type === "image");
    const v = o ? this.values[this.valueKey(it.id, o.name)] : undefined;
    return v?.type === "image" ? thumbUrl(v.path) : null;
  }

  // ---------- documents ----------

  newGraph() {
    this.load({ version: 1, name: "graph", inputs: {}, nodes: [], outputs: [] }, null);
    this.app.commit("new graph");
  }

  load(recipe: Recipe, path: string | null) {
    const r = clone(recipe);
    r.outputs ??= [];
    r.nodes ??= [];
    r.inputs ??= {};
    const base = path ? dirname(path) : null;
    for (const [name, spec] of Object.entries(r.inputs)) {
      const p = inputPath(spec);
      if (p && base && !absolute(p)) {
        const full = `${base}/${p}`;
        r.inputs[name] = typeof spec === "string" ? full : { ...spec, path: full };
      }
    }
    for (const n of r.nodes) {
      n.inputs ??= {};
      n.params ??= {};
    }
    const pos: Record<ItemId, Pos> = {};
    for (const n of r.nodes) if (n.position) pos[n.id] = { x: n.position[0], y: n.position[1] };
    this.doc = { recipe: r, pos, path };
    this.sel = null;
    this.values = {};
    this.errors = {};
    this.sources = {};
    if (r.nodes.some((n) => !n.position)) this.layout();
    else this.placeMissing();
    for (const name of Object.keys(r.inputs)) void this.loadSource(name);
    this.frameRequest += 1;
    this.schedule(0);
  }

  /** Restore after undo/redo: the document only, keeping thumbnails and results. */
  restore(doc: GraphDoc | null) {
    this.doc = doc;
    if (this.sel?.kind === "node" && !this.node(this.sel.id)) this.sel = null;
    if (doc) for (const name of Object.keys(doc.recipe.inputs)) if (!this.sources[name]) void this.loadSource(name);
    this.schedule(0);
  }

  toRecipe(): Recipe | null {
    const doc = this.doc;
    if (!doc) return null;
    const r = clone(doc.recipe);
    for (const n of r.nodes) {
      const p = doc.pos[n.id];
      if (p) n.position = [Math.round(p.x), Math.round(p.y)];
    }
    return r;
  }

  private async loadSource(name: string) {
    const spec = this.doc?.recipe.inputs[name];
    const path = spec && inputPath(spec);
    if (!path || inputType(spec) !== "image") return;
    try {
      const src = await api.openImage(path);
      this.sources = { ...this.sources, [name]: thumbUrl(`src/${src.id}`) };
    } catch (e) {
      this.errors = { ...this.errors, [`in:${name}`]: errorMessage(e) };
    }
  }

  // ---------- editing ----------

  private unique(base: string): string {
    const r = this.doc!.recipe;
    const taken = (id: string) => id in r.inputs || r.nodes.some((n) => n.id === id);
    const clean = base.replace(/[^A-Za-z0-9_-]/g, "_") || "node";
    if (!taken(clean)) return clean;
    for (let i = 2; ; i++) if (!taken(`${clean}${i}`)) return `${clean}${i}`;
  }

  private ensureDoc() {
    if (!this.doc) this.doc = { recipe: { version: 1, name: "graph", inputs: {}, nodes: [], outputs: [] }, pos: {}, path: null };
    return this.doc;
  }

  addInput(path: string, at?: Pos): string {
    const doc = this.ensureDoc();
    const mesh = MESH_EXTENSIONS.includes(extension(path));
    const name = this.unique(mesh ? "mesh" : "image");
    doc.recipe.inputs[name] = path;
    doc.pos[`in:${name}`] = at ?? this.freeSpot(0);
    void this.loadSource(name);
    this.sel = { kind: "input", name };
    this.app.commit("add input");
    this.schedule();
    return name;
  }

  addNode(id: string, at?: Pos, from?: { item: ItemId; port: string; type: PortType }): string | null {
    const op = this.app.op(id);
    if (!op) return null;
    const doc = this.ensureDoc();
    const nid = this.unique(id.split(".")[0]);
    doc.recipe.nodes.push({ id: nid, op: op.versioned_id, inputs: {}, params: {} });
    doc.pos[nid] = at ?? this.freeSpot(1);
    if (from) {
      const port = op.inputs.find((p) => p.type === from.type && p.required) ?? op.inputs.find((p) => p.type === from.type);
      if (port) this.link(from, { item: nid, port: port.name });
    } else {
      this.autoConnect(nid, op);
    }
    this.sel = { kind: "node", id: nid };
    this.app.commit(`add ${op.name}`);
    this.schedule();
    return nid;
  }

  /** A new node with nothing upstream picks up the selected item's output, or the only image input. */
  private autoConnect(nid: string, op: OpInfo) {
    const sel = this.sel;
    const selItem = sel ? this.item(sel.kind === "node" ? sel.id : sel.kind === "input" ? `in:${sel.name}` : "") : undefined;
    for (const port of op.inputs.filter((p) => p.required)) {
      const fromSel = selItem?.outs.find((o) => o.type === port.type);
      if (fromSel) {
        this.link({ item: fromSel.item, port: fromSel.name }, { item: nid, port: port.name });
        continue;
      }
      const inputs = this.items.filter((i) => i.kind === "input" && i.outs[0].type === port.type);
      if (inputs.length === 1) this.link({ item: inputs[0].id, port: "value" }, { item: nid, port: port.name });
    }
  }

  addOutput(from: { item: ItemId; port: string }, at?: Pos) {
    const doc = this.doc;
    if (!doc) return;
    const ref = this.refFor(from);
    if (doc.recipe.outputs.some((o) => o.from === ref)) return;
    const port = from.port === "value" ? from.item.slice(3) : from.port;
    const node = from.item.startsWith("in:") ? "" : `${from.item}_`;
    doc.recipe.outputs.push({ from: ref, path: `{name}_${node === `${port}_` ? "" : node}${port}.png` });
    const i = doc.recipe.outputs.length - 1;
    const src = this.item(from.item);
    const p = doc.pos[from.item];
    doc.pos[`out:${i}`] = at ?? (p && src ? { x: p.x + NODE_W + GAP_X, y: p.y + src.outs.findIndex((o) => o.name === from.port) * (HEADER + ROW + 18) } : this.freeSpot(2));
    this.sel = { kind: "output", index: i };
    this.app.commit("add export");
  }

  removeOutputFor(from: { item: ItemId; port: string }) {
    const i = this.doc?.recipe.outputs.findIndex((o) => o.from === this.refFor(from)) ?? -1;
    if (i >= 0) this.removeOutput(i);
  }

  exportsPort(item: ItemId, port: string): boolean {
    const ref = this.refFor({ item, port });
    return !!this.doc?.recipe.outputs.some((o) => o.from === ref);
  }

  private refFor(from: { item: ItemId; port: string }): string {
    return from.item.startsWith("in:") ? from.item.slice(3) : `${from.item}.${from.port}`;
  }

  /** Would connecting `from` into `to` create a cycle? */
  private dependsOn(item: ItemId, target: ItemId): boolean {
    if (item === target) return true;
    const n = this.node(item);
    if (!n) return false;
    return Object.values(n.inputs).some((ref) => {
      const s = this.source(ref);
      return !!s && this.dependsOn(s.item, target);
    });
  }

  canConnect(from: Port, to: Port): boolean {
    if (from.dir !== "out" || to.dir !== "in" || from.item === to.item) return false;
    if (to.item.startsWith("out:")) return from.type === "image";
    return from.type === to.type && !this.dependsOn(from.item, to.item);
  }

  private link(from: { item: ItemId; port: string }, to: { item: ItemId; port: string }) {
    const doc = this.doc!;
    const ref = this.refFor(from);
    if (to.item.startsWith("out:")) doc.recipe.outputs[Number(to.item.slice(4))].from = ref;
    else {
      const n = this.node(to.item);
      if (n) n.inputs[to.port] = ref;
    }
  }

  connect(from: Port, to: Port) {
    if (!this.canConnect(from, to)) return;
    this.link({ item: from.item, port: from.name }, { item: to.item, port: to.name });
    this.app.commit("connect");
    this.schedule();
  }

  disconnect(to: { item: ItemId; port: string }, commit = true) {
    if (to.item.startsWith("out:")) this.removeOutput(Number(to.item.slice(4)), commit);
    else {
      const n = this.node(to.item);
      if (!n || !(to.port in n.inputs)) return;
      delete n.inputs[to.port];
      if (commit) this.app.commit("disconnect");
    }
    this.schedule();
  }

  removeOutput(index: number, commit = true) {
    const doc = this.doc;
    if (!doc) return;
    doc.recipe.outputs.splice(index, 1);
    const pos: Record<ItemId, Pos> = {};
    for (const [k, v] of Object.entries(doc.pos)) {
      if (!k.startsWith("out:")) pos[k] = v;
      else {
        const i = Number(k.slice(4));
        if (i < index) pos[k] = v;
        else if (i > index) pos[`out:${i - 1}`] = v;
      }
    }
    doc.pos = pos;
    if (this.sel?.kind === "output") this.sel = null;
    if (commit) this.app.commit("remove export");
  }

  removeSelected() {
    const s = this.sel;
    const doc = this.doc;
    if (!s || !doc) return;
    const r = doc.recipe;
    const refersTo = (ref: string, id: string) => ref === id || ref.startsWith(`${id}.`);
    const drop = (id: string) => {
      for (const n of r.nodes) for (const [k, ref] of Object.entries(n.inputs)) if (refersTo(ref, id)) delete n.inputs[k];
      for (let i = r.outputs.length - 1; i >= 0; i--) if (refersTo(r.outputs[i].from, id)) this.removeOutput(i, false);
    };
    if (s.kind === "node") {
      drop(s.id);
      r.nodes = r.nodes.filter((n) => n.id !== s.id);
      delete doc.pos[s.id];
    } else if (s.kind === "input") {
      drop(s.name);
      delete r.inputs[s.name];
      delete doc.pos[`in:${s.name}`];
    } else {
      this.removeOutput(s.index, false);
    }
    this.sel = null;
    this.app.commit("delete");
    this.schedule();
  }

  duplicateSelected() {
    const s = this.sel;
    if (s?.kind !== "node" || !this.doc) return;
    const n = this.node(s.id)!;
    const id = this.unique(n.id.replace(/\d+$/, ""));
    this.doc.recipe.nodes.push({ ...clone(n), id, position: undefined });
    const p = this.doc.pos[n.id];
    this.doc.pos[id] = p ? { x: p.x + 24, y: p.y + 24 } : this.freeSpot(1);
    this.sel = { kind: "node", id };
    this.app.commit("duplicate node");
    this.schedule();
  }

  setParam(id: string, key: string, value: unknown) {
    const n = this.node(id);
    if (!n) return;
    n.params[key] = value;
    this.schedule();
  }

  resetParams(id: string) {
    const n = this.node(id);
    if (!n) return;
    n.params = {};
    this.app.commit("reset node");
    this.schedule();
  }

  setInputPath(name: string, path: string) {
    const r = this.doc?.recipe;
    if (!r) return;
    const spec = r.inputs[name];
    r.inputs[name] = typeof spec === "object" ? { ...spec, path } : path;
    void this.loadSource(name);
    this.app.commit("replace input");
    this.schedule();
  }

  move(id: ItemId, p: Pos) {
    if (this.doc) this.doc.pos[id] = p;
  }

  // ---------- layout ----------

  /** Where a node added from the library goes: right of the selection, else the next free spot. */
  besideSelection(): Pos | undefined {
    const s = this.sel;
    const id = s?.kind === "node" ? s.id : s?.kind === "input" ? `in:${s.name}` : null;
    const p = id ? this.doc?.pos[id] : undefined;
    if (!p) return undefined;
    const x = p.x + NODE_W + GAP_X;
    let y = p.y;
    for (const it of this.items) {
      const q = this.doc!.pos[it.id];
      if (q && Math.abs(q.x - x) < NODE_W / 2 && q.y < y + 60 && q.y + itemHeight(it) > y) y = q.y + itemHeight(it) + GAP_Y;
    }
    return { x, y };
  }

  private freeSpot(column: number): Pos {
    const doc = this.doc!;
    const x = 40 + column * (NODE_W + GAP_X);
    let y = 40;
    for (const it of this.items) {
      const p = doc.pos[it.id];
      if (p && Math.abs(p.x - x) < NODE_W) y = Math.max(y, p.y + itemHeight(it) + GAP_Y);
    }
    return { x, y };
  }

  private placeMissing() {
    const doc = this.doc!;
    for (const it of this.items) if (!doc.pos[it.id]) doc.pos[it.id] = this.freeSpot(it.kind === "input" ? 0 : it.kind === "output" ? 3 : 1);
  }

  /** Columns by dependency depth: inputs, then nodes, then exports. */
  layout() {
    const doc = this.doc;
    if (!doc) return;
    const depth = new Map<ItemId, number>();
    const visit = (id: ItemId, stack: Set<ItemId>): number => {
      if (depth.has(id)) return depth.get(id)!;
      if (id.startsWith("in:") || stack.has(id)) return 0;
      stack.add(id);
      const n = this.node(id);
      let d = 1;
      for (const ref of Object.values(n?.inputs ?? {})) {
        const s = this.source(ref);
        if (s) d = Math.max(d, visit(s.item, stack) + 1);
      }
      stack.delete(id);
      depth.set(id, d);
      return d;
    };
    for (const it of this.items) if (it.kind === "input") depth.set(it.id, 0);
    for (const n of doc.recipe.nodes) visit(n.id, new Set());
    const last = Math.max(0, ...doc.recipe.nodes.map((n) => depth.get(n.id) ?? 1)) + 1;
    for (const it of this.items) if (it.kind === "output") depth.set(it.id, last);

    const columns = new Map<number, Item[]>();
    for (const it of this.items) {
      const d = depth.get(it.id) ?? 1;
      columns.set(d, [...(columns.get(d) ?? []), it]);
    }
    const tallest = Math.max(0, ...[...columns.values()].map((c) => c.reduce((h, it) => h + itemHeight(it) + GAP_Y, 0)));
    for (const [d, col] of columns) {
      const height = col.reduce((h, it) => h + itemHeight(it) + GAP_Y, 0);
      let y = 40 + (tallest - height) / 2;
      for (const it of col) {
        doc.pos[it.id] = { x: 40 + d * (NODE_W + GAP_X), y };
        y += itemHeight(it) + GAP_Y;
      }
    }
  }

  tidy() {
    this.layout();
    this.frameRequest += 1;
    this.app.commit("tidy graph");
  }

  // ---------- running ----------

  /** The recipe minus nodes that can't run yet (a required input isn't connected), without exports. */
  runnable(): Recipe | null {
    const r = this.doc?.recipe;
    if (!r) return null;
    const ok = new Set<string>(Object.keys(r.inputs).filter((k) => inputPath(r.inputs[k]) || (typeof r.inputs[k] === "object" && "value" in (r.inputs[k] as object))));
    let changed = true;
    while (changed) {
      changed = false;
      for (const n of r.nodes) {
        if (ok.has(n.id)) continue;
        const op = this.app.op(opId(n.op));
        if (!op) continue;
        const ready = op.inputs.every((p) => {
          const ref = n.inputs[p.name];
          if (!ref) return !p.required;
          return ok.has(ref.split(".")[0]);
        });
        if (ready) {
          ok.add(n.id);
          changed = true;
        }
      }
    }
    const nodes = r.nodes.filter((n) => ok.has(n.id)).map((n) => ({ ...n, inputs: Object.fromEntries(Object.entries(n.inputs).filter(([, ref]) => ok.has(ref.split(".")[0]))) }));
    return { ...clone(r), nodes, outputs: [] };
  }

  /** Nodes that won't run because a required input is missing. */
  blocked = $derived.by(() => {
    const r = this.doc?.recipe;
    if (!r) return new Set<string>();
    const ready = new Set(this.runnable()?.nodes.map((n) => n.id) ?? []);
    return new Set(r.nodes.filter((n) => !ready.has(n.id)).map((n) => n.id));
  });

  /** Cloud nodes that can run now. */
  cloud = $derived.by(() => cloudSteps(this.runnable(), this.app.ops));

  schedule(delay = 220) {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.run(), delay);
  }

  private async run() {
    const full = this.runnable();
    if (!full || !full.nodes.length || this.app.workspace !== "graph") return;
    const { recipe, held } = withoutCloud(full, cloudSteps(full, this.app.ops));
    this.held = held;
    if (!recipe.nodes.length) return;
    await this.start(recipe, { preview: this.app.info?.preview_size ?? 512, tag: "graph" }, "Graph preview");
  }

  /** Run everything, cloud nodes included, at full resolution after asking. */
  async runCloud() {
    const full = this.runnable();
    if (!full || !(await this.app.confirmCloud(cloudSteps(full, this.app.ops), "the graph's images"))) return;
    clearTimeout(this.timer);
    await this.start(full, { tag: "graph" }, "Graph with cloud nodes");
  }

  private async start(recipe: Recipe, options: { preview?: number; tag: string }, label: string) {
    if (this.job) void api.cancel(this.job);
    try {
      const job = await api.run(recipe, options);
      this.job = job;
      this.app.track(job, "graph", label);
    } catch (e) {
      this.app.showError(e, `${label} failed`);
    }
  }

  onEvent(e: JobEvent) {
    if (e.job !== this.job) return;
    const ev = e.event;
    if (ev.event === "node_started") this.running = ev.node ?? null;
    else if (ev.event === "node_failed" && ev.node && !/cancel/i.test(ev.error ?? "")) this.errors = { ...this.errors, [ev.node]: ev.error ?? "failed" };
  }

  onDone(d: JobDone) {
    if (d.job !== this.job) return;
    this.job = null;
    this.running = null;
    if (!d.ok) {
      if (d.error?.code !== "cancelled") this.app.status = { text: d.error?.message ?? "Graph preview failed", kind: "error" };
      return;
    }
    const failed = Object.fromEntries(Object.entries(this.errors).filter(([k]) => k.startsWith("in:")));
    this.errors = failed;
    // Results of skipped cloud nodes stay from their last run.
    const kept = Object.fromEntries(Object.entries(this.values).filter(([k]) => this.held.has(k.split(".")[0])));
    this.values = { ...kept, ...(d.values ?? {}) };
    const cached = d.nodes?.filter((n) => n.cached).length ?? 0;
    this.app.status = { text: `Graph preview in ${d.duration_ms} ms (${d.nodes?.length ?? 0} nodes, ${cached} cached)`, kind: "ok" };
  }
}
