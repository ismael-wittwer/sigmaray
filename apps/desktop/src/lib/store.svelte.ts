import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, dirname, errorMessage, extension, IMAGE_EXTENSIONS, MESH_EXTENSIONS, onJobDone, onJobEvent, onModelDone, onModelProgress, stem } from "./api";
import { cloudSteps, describeSteps, estimateCost, withoutCloud, type CloudStep } from "./cloud";
import { GraphStore } from "./graph.svelte";
import { History } from "./history.svelte";
import { applyPreset, buildRecipe, MAP_BY_ID, MAPS, newMaterial, packParams, resultKey, type CropParams, type MapId, type MaterialDoc } from "./material";
import { changedParams } from "./schema";
import { SkyStore } from "./sky.svelte";
import type { AppInfo, EngineError, ExportPreset, ImageView, JobDone, JobEvent, MeshInfo, ModelRow, OpInfo, PackProfile, Params, ProviderRow, Recipe, ValueView } from "./types";

export type Workspace = "material" | "sky" | "bake" | "graph" | "models";
export type ViewMode = "2d" | "3d" | "tile" | "compare";
export type Channel = "rgba" | "r" | "g" | "b" | "a";
export type Shape = "plane" | "sphere" | "cube" | "rounded" | "mesh";
export type Env = "studio" | "overcast" | "dusk" | "custom";
export type MeshSlot = "low" | "high" | "cage";

export interface ResultEntry {
  view: ValueView;
  job: string;
  full: boolean;
}

export interface BatchRun {
  recipe: Recipe;
  files: string[];
  dir: string;
  index: number;
  ok: number;
  failed: string[];
  job: string | null;
  started: number;
  cancelled?: boolean;
}

export interface JobEntry {
  job: string;
  tag: string;
  label: string;
  nodes: number;
  done: number;
  fraction: number;
  node: string;
  started: number;
}

export interface Toast {
  id: number;
  kind: "info" | "ok" | "error";
  text: string;
  action?: { label: string; run: () => void };
}

export interface LogLine {
  time: number;
  level: "info" | "warn" | "error";
  text: string;
}

export interface BakeDoc {
  low: MeshInfo | null;
  high: MeshInfo | null;
  cage: MeshInfo | null;
  params: Params;
  name: string;
  outputDir: string | null;
}

export interface ViewState {
  mode: ViewMode;
  channel: Channel;
  shape: Shape;
  env: Env;
  envUrl: string | null;
  displacement: number;
  repeat: number;
  heatmap: boolean;
  grid: boolean;
  rayMiss: boolean;
  refine: boolean;
  /** Probe ball in the sky preview. */
  ball: "chrome" | "matte" | "none";
  compare: { view: ImageView; label: string } | null;
}

const PREFS = "sigmaray.prefs.v1";

function loadPrefs(): Partial<ViewState> & { theme?: "dark" | "light"; preset?: string } {
  try {
    return JSON.parse(localStorage.getItem(PREFS) ?? "{}");
  } catch {
    return {};
  }
}

let toastId = 1;

export class Store {
  info = $state<AppInfo | null>(null);
  ops = $state<Map<string, OpInfo>>(new Map());
  bootError = $state<string | null>(null);
  workspace = $state<Workspace>("material");
  theme = $state<"dark" | "light">("dark");
  preferredPreset = $state("separate");

  material = $state<MaterialDoc | null>(null);
  selected = $state<MapId | "source" | "tiling">("source");
  results = $state<Record<string, ResultEntry>>({});
  seamScore = $state<number | null>(null);
  opening = $state(false);

  bake = $state<BakeDoc>({ low: null, high: null, cage: null, params: {}, name: "bake", outputDir: null });
  bakeResults = $state<Record<string, ResultEntry>>({});
  bakeReport = $state<any>(null);
  bakeSelected = $state("normal");
  bakeJob = $state<string | null>(null);

  view = $state<ViewState>({ mode: "3d", channel: "rgba", shape: "sphere", env: "studio", envUrl: null, displacement: 0.02, repeat: 1, heatmap: true, grid: false, rayMiss: false, refine: true, ball: "chrome", compare: null });

  jobs = $state<JobEntry[]>([]);
  log = $state<LogLine[]>([]);
  toasts = $state<Toast[]>([]);
  status = $state<{ text: string; kind: "idle" | "busy" | "ok" | "error" }>({ text: "Starting the engine", kind: "busy" });
  paletteOpen = $state(false);
  logOpen = $state(false);
  /** The export profile being edited; `original` is null for a new profile. */
  presetDraft = $state<{ draft: ExportPreset; original: string | null } | null>(null);
  cropOpen = $state(false);
  /** The packing profile being edited; it opens over the export profile editor when started from there. */
  packDraft = $state<{ draft: PackProfile; original: string | null } | null>(null);

  models = $state<ModelRow[]>([]);
  modelsDir = $state("");
  modelProgress = $state<Record<string, number>>({});
  providers = $state<ProviderRow[]>([]);

  history = new History();
  graph: GraphStore = new GraphStore(this);
  sky: SkyStore = new SkyStore(this);

  private previewTimer: ReturnType<typeof setTimeout> | undefined;
  private refineTimer: ReturnType<typeof setTimeout> | undefined;
  private previewJob: string | null = null;
  private refineJob: string | null = null;
  private exportRecipe: { recipe: Recipe; dir: string; tag: string } | null = null;
  batch = $state<BatchRun | null>(null);
  graphOutputDir = $state<string | null>(null);

  constructor() {
    const p = loadPrefs();
    this.theme = p.theme ?? "dark";
    this.preferredPreset = p.preset ?? "separate";
    for (const k of ["mode", "shape", "env", "displacement", "repeat", "heatmap", "grid", "refine", "ball"] as const) {
      if (p[k] !== undefined) (this.view as any)[k] = p[k];
    }
    if (this.view.env === "custom") this.view.env = "studio";
    if (this.view.shape === "mesh") this.view.shape = "sphere";
  }

  savePrefs() {
    const { mode, shape, env, displacement, repeat, heatmap, grid, refine, ball } = this.view;
    localStorage.setItem(PREFS, JSON.stringify({ theme: this.theme, preset: this.preferredPreset, mode, shape, env, displacement, repeat, heatmap, grid, refine, ball }));
  }

  async boot() {
    await onJobEvent((e) => this.onEvent(e));
    await onJobDone((e) => this.onDone(e));
    await onModelProgress((e) => (this.modelProgress = { ...this.modelProgress, [e.id]: e.total ? e.done / e.total : 0 }));
    await onModelDone((e) => void this.modelDone(e.id, e.ok, e.error));
    try {
      const info = await api.info();
      this.info = info;
      for (const o of info.ops) {
        o.aliases ??= [];
        o.capabilities ??= [];
        o.examples ??= [];
      }
      this.ops = new Map(info.ops.map((o) => [o.id, o]));
      this.bake.params = structuredClone(this.ops.get("bake.mesh")?.defaults ?? {});
      this.history.reset(this.snapshot());
      const gpu = info.gpu ? `${info.gpu.name} (${info.gpu.backend})` : "CPU";
      this.status = { text: "Ready", kind: "idle" };
      this.addLog("info", `Sigmaray ${info.version}, ${info.ops.length} ops, ${gpu}`);
      for (const e of info.plugin_errors) this.addLog("warn", `Plugin ${e.plugin}: ${e.error}`);
      for (const e of info.export_preset_errors ?? []) this.addLog("warn", `Export profile ${e.file}: ${e.error}`);
      for (const e of info.pack_profile_errors ?? []) this.addLog("warn", `Packing profile ${e.file}: ${e.error}`);
      void this.refreshModels();
      if (info.open?.length) await this.openPaths(info.open);
    } catch (e) {
      this.bootError = errorMessage(e);
      this.status = { text: "The engine failed to start", kind: "error" };
    }
  }

  // ---------- helpers ----------

  op(id: string): OpInfo | undefined {
    return this.ops.get(id);
  }

  get presets(): ExportPreset[] {
    return this.info?.export_presets ?? [];
  }

  preset(id?: string): ExportPreset | undefined {
    return this.presets.find((p) => p.id === (id ?? this.material?.preset ?? this.preferredPreset)) ?? this.presets[0];
  }

  /** Open the profile editor. Built-in profiles open as a copy, since they can't be changed. */
  editPreset(id?: string) {
    const base = id ? this.preset(id) : undefined;
    if (base && !base.builtin) {
      this.presetDraft = { draft: $state.snapshot(base) as ExportPreset, original: base.id };
      return;
    }
    const copy = $state.snapshot(base ?? this.preset("separate")!) as ExportPreset;
    const draft = { ...copy, id: "", name: base ? `${base.name} (custom)` : "New profile", description: base ? copy.description : "", builtin: false };
    this.presetDraft = { draft, original: null };
  }

  async savePreset(): Promise<boolean> {
    const d = this.presetDraft;
    if (!d) return false;
    const p = d.draft;
    if (!d.original) {
      const base = p.name.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "") || "profile";
      let id = base;
      for (let i = 2; this.presets.some((q) => q.id === id); i++) id = `${base}_${i}`;
      p.id = id;
    }
    for (const [map, entry] of Object.entries(p.maps)) {
      if (!entry) continue;
      if (!entry.suffix?.trim()) delete entry.suffix;
      if (!Object.keys(entry).length) delete p.maps[map];
    }
    try {
      const list = await api.saveExportPreset(p);
      if (this.info) this.info.export_presets = list;
      this.presetDraft = null;
      this.toast("ok", `Saved the export profile ${p.name}`);
      if (!d.original || this.preset()?.id === p.id) this.setPreset(p.id);
      return true;
    } catch (e) {
      this.showError(e, "Couldn't save the export profile");
      return false;
    }
  }

  async deletePreset(id: string) {
    const p = this.preset(id);
    if (!p || p.builtin) return;
    const yes = await ask(`Delete the export profile ${p.name}? This removes its JSON file.`, { title: "Delete export profile", kind: "warning", okLabel: "Delete", cancelLabel: "Keep" });
    if (!yes) return;
    try {
      const list = await api.deleteExportPreset(id);
      if (this.info) this.info.export_presets = list;
      this.presetDraft = null;
      if (this.preferredPreset === id || this.material?.preset === id) this.setPreset("separate");
      this.toast("info", `Deleted the export profile ${p.name}`);
    } catch (e) {
      this.showError(e, "Couldn't delete the export profile");
    }
  }

  get packProfiles(): PackProfile[] {
    return this.info?.pack_profiles ?? [];
  }

  packProfile(id: string | undefined): PackProfile | undefined {
    return id ? this.packProfiles.find((p) => p.id === id) : undefined;
  }

  packFor(preset: ExportPreset | undefined): PackProfile | undefined {
    return this.packProfile(preset?.pack);
  }

  /** Open the packing editor. Built-in profiles open as a copy, since they can't be changed. */
  editPackProfile(id?: string) {
    const base = this.packProfile(id);
    if (base && !base.builtin) {
      this.packDraft = { draft: $state.snapshot(base) as PackProfile, original: base.id };
      return;
    }
    const channels = base
      ? ($state.snapshot(base.channels) as PackProfile["channels"])
      : (["ao", "roughness", "metallic"] as const).map((source) => ({ source, invert: false, value: 0 }));
    const draft: PackProfile = { id: "", name: base ? `${base.name} (custom)` : "New packing", description: base?.description ?? "", channels, builtin: false };
    this.packDraft = { draft, original: null };
  }

  async savePackProfile(): Promise<boolean> {
    const d = this.packDraft;
    if (!d) return false;
    const p = d.draft;
    if (!d.original) {
      const base = p.name.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_+|_+$/g, "") || "packing";
      let id = base;
      for (let i = 2; this.packProfiles.some((q) => q.id === id); i++) id = `${base}_${i}`;
      p.id = id;
    }
    for (const c of p.channels) {
      if (c.source === "constant") c.invert = false;
      else c.value = 0;
    }
    try {
      const list = await api.savePackProfile(p);
      if (this.info) this.info.pack_profiles = list;
      this.packDraft = null;
      this.toast("ok", `Saved the packing profile ${p.name}`);
      if (this.presetDraft) this.presetDraft.draft.pack = p.id;
      const doc = this.material;
      const saved = this.packProfile(p.id);
      if (doc && saved && this.preset()?.pack === p.id) {
        Object.assign(doc.maps.packed.params, packParams(saved));
        this.commit(`packing ${p.name}`);
        this.schedulePreview();
      }
      return true;
    } catch (e) {
      this.showError(e, "Couldn't save the packing profile");
      return false;
    }
  }

  async deletePackProfile(id: string) {
    const p = this.packProfile(id);
    if (!p || p.builtin) return;
    const yes = await ask(`Delete the packing profile ${p.name}? This removes its JSON file.`, { title: "Delete packing profile", kind: "warning", okLabel: "Delete", cancelLabel: "Keep" });
    if (!yes) return;
    try {
      const list = await api.deletePackProfile(id);
      if (this.info) this.info.pack_profiles = list;
      this.packDraft = null;
      if (this.presetDraft?.draft.pack === id) delete this.presetDraft.draft.pack;
      this.toast("info", `Deleted the packing profile ${p.name}`);
    } catch (e) {
      this.showError(e, "Couldn't delete the packing profile");
    }
  }

  toast(kind: Toast["kind"], text: string, action?: Toast["action"]) {
    const t: Toast = { id: toastId++, kind, text, action };
    this.toasts = [...this.toasts, t];
    setTimeout(() => this.dismiss(t.id), kind === "error" ? 9000 : 5000);
  }

  dismiss(id: number) {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  addLog(level: LogLine["level"], text: string) {
    this.log = [...this.log.slice(-499), { time: Date.now(), level, text }];
  }

  showError(e: unknown, context: string) {
    const err = (e && typeof e === "object" && "code" in e ? e : { code: "error", message: errorMessage(e) }) as EngineError;
    this.addLog("error", `${context}: ${err.message}`);
    let action: Toast["action"];
    if (err.code === "unavailable" && /model/i.test(err.message)) action = { label: "Open models", run: () => this.setWorkspace("models") };
    if (/API key/i.test(err.message)) action = { label: "Add a key", run: () => this.setWorkspace("models") };
    this.toast("error", `${context}: ${err.message}`, action);
  }

  snapshot(): string {
    return JSON.stringify({ material: this.material, bake: this.bake, graph: this.graph.doc, sky: this.sky.doc });
  }

  commit(label: string) {
    this.history.commit(this.snapshot(), label);
  }

  private restore(snap: string) {
    const s = JSON.parse(snap);
    this.material = s.material;
    this.bake = s.bake;
    this.graph.restore(s.graph ?? null);
    this.sky.restore(s.sky ?? null);
    this.schedulePreview(0);
  }

  undo() {
    const e = this.history.undo();
    if (!e) return;
    this.restore(e.snap);
    this.toast("info", `Undid ${e.label}`);
  }

  redo() {
    const e = this.history.redo();
    if (!e) return;
    this.restore(e.snap);
    this.toast("info", `Redid ${e.label}`);
  }

  setWorkspace(w: Workspace) {
    this.workspace = w;
    if (w === "models") void this.refreshModels();
    if (w === "graph") this.graph.schedule(0);
    if (w === "sky" && this.sky.doc && !Object.keys(this.sky.results).length) this.sky.schedule(0);
  }

  setTheme(t: "dark" | "light") {
    this.theme = t;
    document.documentElement.dataset.theme = t;
    void getCurrentWindow().setTheme(t).catch(() => {});
    this.savePrefs();
  }

  // ---------- opening files ----------

  async openDialog(kind: "image" | "mesh" | "recipe", slot?: MeshSlot) {
    const filters =
      kind === "image"
        ? [{ name: "Images", extensions: IMAGE_EXTENSIONS }]
        : kind === "mesh"
          ? [{ name: "Meshes", extensions: MESH_EXTENSIONS }]
          : [{ name: "Sigmaray recipe", extensions: ["toml", "json"] }];
    const sky = kind === "image" && this.workspace === "sky";
    const path = await open({ multiple: false, filters, title: sky ? "Open a panorama, cube map, mirror ball or photo" : kind === "image" ? "Open an image" : kind === "mesh" ? `Open the ${slot ?? "low"}-poly mesh` : "Open a recipe" });
    if (typeof path !== "string") return;
    if (sky) await this.sky.open(path);
    else if (kind === "image") await this.openSource(path);
    else if (kind === "mesh") await this.setMesh(slot ?? "low", path);
    else await this.openRecipe(path);
  }

  async openPaths(paths: string[], slot?: MeshSlot) {
    const images = paths.filter((p) => IMAGE_EXTENSIONS.includes(extension(p)));
    const meshes = paths.filter((p) => MESH_EXTENSIONS.includes(extension(p)));
    const recipes = paths.filter((p) => ["toml", "json"].includes(extension(p)));
    if (meshes.length) {
      this.setWorkspace("bake");
      if (slot && meshes.length === 1) await this.setMesh(slot, meshes[0]);
      else await this.assignMeshes(meshes);
    } else if (images.length && this.workspace === "sky") {
      await this.sky.open(images[0]);
    } else if (images.length) {
      this.setWorkspace("material");
      await this.openSource(images[0]);
    } else if (recipes.length) {
      await this.openRecipe(recipes[0]);
    } else if (paths.length) {
      this.toast("error", `Sigmaray can't open ${extension(paths[0]) ? `.${extension(paths[0])}` : "this"} files. Drop an image, a mesh or a recipe.`);
    }
  }

  private async assignMeshes(paths: string[]) {
    const slots: MeshSlot[] = ["low", "high", "cage"];
    const pending = [...paths];
    for (const slot of slots) {
      const i = pending.findIndex((p) => new RegExp(slot === "low" ? "(low|_lp\\b|lowpoly)" : slot === "high" ? "(high|_hp\\b|highpoly)" : "cage", "i").test(stem(p)));
      if (i >= 0) await this.setMesh(slot, pending.splice(i, 1)[0]);
    }
    for (const p of pending) {
      const slot = slots.find((s) => !this.bake[s] && s !== "cage") ?? "high";
      await this.setMesh(slot, p);
    }
  }

  async openSource(path: string) {
    if (!this.info) return;
    this.opening = true;
    this.status = { text: `Opening ${stem(path)}`, kind: "busy" };
    try {
      const src = await api.openImage(path);
      const preset = this.preset(this.preferredPreset)!;
      this.material = newMaterial(src, this.ops, preset, this.packFor(preset));
      this.results = {};
      this.seamScore = null;
      this.view.compare = null;
      this.selected = this.view.mode === "3d" ? "normal" : "source";
      this.addLog("info", `Opened ${src.name} (${src.width}×${src.height})`);
      this.commit(`open ${src.name}`);
      this.schedulePreview(0);
    } catch (e) {
      this.showError(e, `Couldn't open ${stem(path)}`);
      this.status = { text: "Ready", kind: "idle" };
    } finally {
      this.opening = false;
    }
  }

  async setMesh(slot: MeshSlot, path: string) {
    this.status = { text: `Loading ${stem(path)}`, kind: "busy" };
    try {
      const m = await api.openMesh(path);
      this.bake[slot] = m;
      if (slot === "low" && m.displayable) {
        this.view.shape = "mesh";
        if (this.view.mode !== "3d" && !Object.keys(this.bakeResults).length) this.view.mode = "3d";
      }
      if (slot === "low") {
        this.bake.name = stem(path).replace(/[_-]?(low|lp|lowpoly)$/i, "") || stem(path);
        if (!m.has_uvs) this.toast("error", `${m.name} has no UVs. The low-poly mesh needs UVs to bake into.`);
      }
      this.bakeResults = {};
      this.bakeReport = null;
      this.addLog("info", `Loaded ${slot}-poly ${m.name}: ${m.triangles.toLocaleString()} triangles`);
      this.commit(`set ${slot}-poly mesh`);
      this.status = { text: "Ready", kind: "idle" };
    } catch (e) {
      this.showError(e, `Couldn't load ${stem(path)}`);
      this.status = { text: "Ready", kind: "idle" };
    }
  }

  clearMesh(slot: MeshSlot) {
    this.bake[slot] = null;
    this.commit(`remove ${slot}-poly mesh`);
  }

  async openRecipe(path: string) {
    try {
      const text = await api.readText(path);
      const recipe = await api.parseRecipe(text, extension(path) === "json");
      const color = recipe.inputs.color;
      const colorPath = typeof color === "string" ? color : color?.path;
      const known = recipe.nodes.every((n) => n.id === "tiling" || n.id === "check" || (n.id === "crop" && n.op.split("@")[0] === "image.crop") || n.id in MAP_BY_ID);
      if (!colorPath || !known || this.workspace === "graph") {
        this.graph.load(recipe, path);
        this.setWorkspace("graph");
        this.commit("open recipe");
        this.toast("ok", `Opened ${recipe.name || stem(path)} as a node graph`);
        return;
      }
      const resolved = /^([a-zA-Z]:|[\\/])/.test(colorPath) ? colorPath : `${dirname(path)}/${colorPath}`;
      await this.openSource(resolved);
      const doc = this.material;
      if (!doc) return;
      doc.name = recipe.name || doc.name;
      doc.seed = recipe.settings?.seed ?? 0;
      for (const m of MAPS) doc.maps[m.id].enabled = false;
      for (const n of recipe.nodes) {
        if (n.id === "crop") doc.crop = { ...(this.op("image.crop")?.defaults ?? {}), ...n.params } as unknown as CropParams;
        else if (n.id === "tiling") {
          const op = n.op.split("@")[0];
          doc.tiling = { enabled: true, op, params: { ...(this.op(op)?.defaults ?? {}), ...n.params } };
        }
        else if (n.id in MAP_BY_ID) {
          const id = n.id as MapId;
          doc.maps[id].params = { ...doc.maps[id].params, ...n.params };
          doc.maps[id].enabled = recipe.outputs.length === 0 || recipe.outputs.some((o) => o.from.split(".")[0] === id);
        }
      }
      this.commit("open recipe");
      this.schedulePreview(0);
      this.toast("ok", `Opened the recipe ${recipe.name}`);
    } catch (e) {
      this.showError(e, "Couldn't open the recipe");
    }
  }

  /** Continue the current material as a node graph. */
  materialToGraph() {
    const r = this.recipe(true);
    if (!r) {
      this.graph.newGraph();
    } else {
      this.graph.load(r, null);
      this.commit("material as graph");
    }
    this.setWorkspace("graph");
  }

  // ---------- material editing ----------

  setParam(target: MapId | "tiling", key: string, value: unknown, commitLabel?: string) {
    const doc = this.material;
    if (!doc) return;
    const step = target === "tiling" ? doc.tiling : doc.maps[target];
    step.params[key] = value;
    if (commitLabel) this.commit(commitLabel);
    this.schedulePreview();
  }

  /** Crop the source before every other step; null uses the whole image. */
  setCrop(crop: CropParams | null) {
    const doc = this.material;
    if (!doc) return;
    if (JSON.stringify(doc.crop ?? null) === JSON.stringify(crop)) return;
    doc.crop = crop;
    this.results = {};
    this.seamScore = null;
    this.commit(crop ? "crop the source" : "remove the crop");
    this.schedulePreview(0);
  }

  select(id: MapId | "source" | "tiling") {
    this.selected = id;
    const key = id === "source" ? null : id === "tiling" ? "tiling.image" : resultKey(id);
    if (key && !this.results[key] && (id !== "tiling" || this.material?.tiling.enabled)) this.schedulePreview(0);
  }

  toggleStep(target: MapId | "tiling", on?: boolean) {
    const doc = this.material;
    if (!doc) return;
    const step = target === "tiling" ? doc.tiling : doc.maps[target];
    step.enabled = on ?? !step.enabled;
    const label = target === "tiling" ? "Make tileable" : MAP_BY_ID[target].label;
    this.commit(`${step.enabled ? "enable" : "disable"} ${label.toLowerCase()}`);
    this.schedulePreview();
  }

  resetStep(target: MapId | "tiling") {
    const doc = this.material;
    if (!doc) return;
    const opId = target === "tiling" ? doc.tiling.op : MAP_BY_ID[target].op;
    const step = target === "tiling" ? doc.tiling : doc.maps[target];
    step.params = structuredClone(this.op(opId)?.defaults ?? {});
    if (target === "normal" || target === "packed") applyPreset(doc, this.preset()!, this.packFor(this.preset()));
    this.commit(`reset ${target}`);
    this.schedulePreview();
  }

  setTilingEngine(op: string) {
    const doc = this.material;
    if (!doc || doc.tiling.op === op) return;
    doc.tiling.op = op;
    doc.tiling.params = structuredClone(this.op(op)?.defaults ?? {});
    if (op === "seamless.cloud" && !doc.tiling.params.provider) {
      const withKey = this.providers.find((p) => p.has_key);
      if (withKey) doc.tiling.params.provider = withKey.id;
    }
    this.commit("change the tiling engine");
    this.schedulePreview();
  }

  setPreset(id: string) {
    const doc = this.material;
    const p = this.preset(id);
    if (!p) return;
    this.preferredPreset = id;
    this.savePrefs();
    if (!doc) return;
    applyPreset(doc, p, this.packFor(p));
    this.commit(`preset ${p.name}`);
    this.schedulePreview();
  }

  generateAll() {
    const doc = this.material;
    if (!doc) return;
    for (const m of MAPS) if (m.core) doc.maps[m.id].enabled = true;
    applyPreset(doc, this.preset()!, this.packFor(this.preset()));
    this.commit("generate full PBR set");
    this.schedulePreview(0);
  }

  // ---------- live preview ----------

  /**
   * Ask before anything is sent to a cloud provider. Every workspace runs cloud steps through this;
   * live previews leave them out (see `withoutCloud`). True when there is nothing to send.
   */
  async confirmCloud(steps: CloudStep[], what = "the image"): Promise<boolean> {
    if (!steps.length) return true;
    const missing = steps.filter((s) => !s.provider);
    if (missing.length) {
      this.toast("error", `Choose a provider for ${missing.map((s) => s.label).join(" and ")} in its settings first.`);
      return false;
    }
    const { usd, known } = estimateCost(steps, this.providers);
    const cost = usd > 0 ? `Estimated cost: at most about $${usd.toFixed(2)}${known ? "" : ", plus providers without an estimate"}.` : "Your provider bills these calls at its own rates.";
    return ask(`This sends ${what} to:\n\n${describeSteps(steps, this.providers)}\n\n${cost}`, { title: "Run cloud steps", okLabel: "Run", cancelLabel: "Cancel" });
  }

  /** Cloud steps of a material recipe. */
  private materialCloud(recipe: Recipe | null): CloudStep[] {
    return cloudSteps(recipe, this.ops, (node) => (node === "tiling" ? "Make tileable" : (MAP_BY_ID[node as MapId]?.label ?? node)));
  }

  /** Cloud steps the current material would run. They never run without a click. */
  cloudSteps(): CloudStep[] {
    return this.materialCloud(this.recipe());
  }

  cloudPending = $state(false);

  schedulePreview(delay = 90) {
    if (!this.material) return;
    clearTimeout(this.previewTimer);
    clearTimeout(this.refineTimer);
    this.cloudPending = this.cloudSteps().length > 0;
    this.previewTimer = setTimeout(() => void this.runPreview(), delay);
  }

  async runCloud() {
    if (!(await this.confirmCloud(this.cloudSteps()))) return;
    const recipe = this.recipe();
    if (!recipe) return;
    this.cancelPreviews();
    try {
      const job = await api.run(recipe, { tag: "refine" });
      this.refineJob = job;
      this.cloudPending = false;
      this.track(job, "refine", "Running with cloud steps");
      this.status = { text: "Waiting for the cloud provider", kind: "busy" };
    } catch (e) {
      this.showError(e, "Cloud run failed");
    }
  }

  private recipe(outputs = false): Recipe | null {
    if (!this.material) return null;
    const include = !outputs && this.selected !== "source" && this.selected !== "tiling" ? this.selected : undefined;
    return buildRecipe(this.material, { ops: this.ops, preset: this.preset(), check: this.view.mode === "tile", outputs, include });
  }

  private cancelPreviews() {
    for (const j of [this.previewJob, this.refineJob]) if (j) void api.cancel(j);
    this.previewJob = this.refineJob = null;
    this.jobs = this.jobs.filter((j) => j.tag !== "preview" && j.tag !== "refine");
  }

  /** The material recipe without cloud steps and what depends on them, for runs nobody clicked. */
  private liveRecipe(): Recipe | null {
    const full = this.recipe();
    return full && withoutCloud(full, this.materialCloud(full)).recipe;
  }

  private async runPreview() {
    const recipe = this.liveRecipe();
    if (!recipe || !this.info) return;
    this.cancelPreviews();
    if (!recipe.nodes.length) {
      this.status = { text: "A cloud step is on. Press Run to update the maps.", kind: "idle" };
      return;
    }
    try {
      const job = await api.run(recipe, { preview: this.info.preview_size, tag: "preview" });
      this.previewJob = job;
      this.track(job, "preview", `Preview at ${this.info.preview_size} px`);
      this.status = { text: "Updating preview", kind: "busy" };
    } catch (e) {
      this.showError(e, "Preview failed");
    }
  }

  private async runRefine() {
    const recipe = this.liveRecipe();
    const src = this.material?.source;
    if (!recipe?.nodes.length || !src || !this.info) return;
    if (Math.max(src.width, src.height) <= this.info.preview_size) return;
    try {
      const job = await api.run(recipe, { tag: "refine" });
      this.refineJob = job;
      this.track(job, "refine", `Full resolution (${src.width}×${src.height})`);
      this.status = { text: "Refining to full resolution", kind: "busy" };
    } catch (e) {
      this.showError(e, "Refine failed");
    }
  }

  // ---------- export ----------

  async exportMaterial(chooseDir = false) {
    const doc = this.material;
    if (!doc) return;
    let dir = doc.outputDir;
    if (!dir || chooseDir) {
      const picked = await open({ directory: true, title: "Export maps to", defaultPath: dir ?? dirname(doc.source.path) });
      if (typeof picked !== "string") return;
      dir = doc.outputDir = picked;
    }
    const recipe = this.recipe(true)!;
    if (!(await this.confirmCloud(this.materialCloud(recipe)))) return;
    await this.exportTo(recipe, dir);
  }

  /** Run a recipe and write its outputs to `dir`, asking before replacing files. */
  async exportTo(recipe: Recipe, dir: string, tag = "export") {
    this.exportRecipe = { recipe, dir, tag };
    await this.startExport(false);
  }

  async exportBake(chooseDir = false) {
    if (!this.bake.low || !this.bake.high) return;
    let dir = this.bake.outputDir;
    if (!dir || chooseDir) {
      const picked = await open({ directory: true, title: "Export baked maps to", defaultPath: dir ?? dirname(this.bake.low.path) });
      if (typeof picked !== "string") return;
      dir = this.bake.outputDir = picked;
    }
    await this.exportTo(this.bakeRecipe(true), dir, "bake-export");
  }

  async exportGraph(chooseDir = false) {
    const recipe = this.graph.toRecipe();
    if (!recipe) return;
    if (!recipe.outputs.length) {
      this.toast("info", "Nothing to export yet. Select a node and tick Export next to an output.");
      return;
    }
    const blocked = recipe.outputs.filter((o) => this.graph.blocked.has(o.from.split(".")[0]));
    if (blocked.length) {
      this.toast("error", `${blocked.length} export(s) come from nodes with unconnected inputs.`);
      return;
    }
    let dir = this.graphOutputDir;
    if (!dir || chooseDir) {
      const first = Object.values(recipe.inputs).map((s) => (typeof s === "string" ? s : s.path)).find(Boolean);
      const picked = await open({ directory: true, title: "Export graph outputs to", defaultPath: dir ?? (this.graph.doc?.path ? dirname(this.graph.doc.path) : first ? dirname(first) : undefined) });
      if (typeof picked !== "string") return;
      dir = this.graphOutputDir = picked;
    }
    if (!(await this.confirmCloud(cloudSteps(recipe, this.ops), "the graph's images"))) return;
    await this.exportTo(recipe, dir);
  }

  /** Run the current material's recipe over every image in a folder, one after another. */
  async batchFolder() {
    const doc = this.material;
    if (!doc) {
      this.toast("info", "Open a texture first: its maps and settings become the batch recipe.");
      return;
    }
    if (this.batch) return;
    const from = await open({ directory: true, title: "Batch: folder of textures", defaultPath: dirname(doc.source.path) });
    if (typeof from !== "string") return;
    let files: string[];
    try {
      files = await api.listFiles(from, IMAGE_EXTENSIONS);
    } catch (e) {
      this.showError(e, "Couldn't read the folder");
      return;
    }
    if (!files.length) {
      this.toast("info", `No images in ${from}`);
      return;
    }
    const to = await open({ directory: true, title: `Batch: export ${files.length} materials to`, defaultPath: doc.outputDir ?? from });
    if (typeof to !== "string") return;
    const recipe = this.recipe(true)!;
    const cloud = this.materialCloud(recipe);
    const each = estimateCost(cloud, this.providers).usd;
    const cost = cloud.length ? `\n\nEach image also runs ${cloud.length} cloud step(s), billed by your provider${each > 0 ? ` (at most about $${(each * files.length).toFixed(2)} in total)` : ""}.` : "";
    const yes = await ask(`Run "${doc.name}" on ${files.length} images from ${from}?\n\nMaps go to ${to}; existing files with the same names are replaced.${cost}`, {
      title: "Batch export",
      kind: cloud.length ? "warning" : "info",
      okLabel: `Export ${files.length}`,
      cancelLabel: "Cancel",
    });
    if (!yes) return;
    this.batch = { recipe, files, dir: to, index: 0, ok: 0, failed: [], job: null, started: Date.now() };
    await this.batchNext();
  }

  cancelBatch() {
    const b = this.batch;
    if (!b) return;
    b.cancelled = true;
    if (b.job) void api.cancel(b.job);
  }

  private async batchNext() {
    const b = this.batch;
    if (!b) return;
    if (b.cancelled) {
      this.batch = null;
      this.status = { text: `Batch cancelled after ${b.ok} of ${b.files.length}`, kind: "idle" };
      this.addLog("warn", this.status.text);
      return;
    }
    if (b.index >= b.files.length) {
      const secs = ((Date.now() - b.started) / 1000).toFixed(1);
      this.batch = null;
      this.status = { text: `Batch: ${b.ok} of ${b.files.length} exported in ${secs} s`, kind: b.failed.length ? "error" : "ok" };
      this.addLog(b.failed.length ? "warn" : "info", this.status.text);
      if (b.failed.length) this.toast("error", `${b.failed.length} of ${b.files.length} images failed; see the log.`);
      else this.toast("ok", `Exported ${b.ok} materials to ${b.dir}`, { label: "Show folder", run: () => void revealItemInDir(b.dir) });
      return;
    }
    const file = b.files[b.index];
    const recipe: Recipe = { ...b.recipe, name: stem(file), inputs: { ...b.recipe.inputs, color: { path: file, kind: "base_color" } } };
    try {
      b.job = await api.run(recipe, { write: true, output_dir: b.dir, overwrite: true, tag: "batch" });
      this.track(b.job, "batch", `Batch ${b.index + 1}/${b.files.length}: ${stem(file)}`);
      this.status = { text: `Batch ${b.index + 1} of ${b.files.length}`, kind: "busy" };
    } catch (e) {
      this.batchDone(false, errorMessage(e));
    }
  }

  private batchDone(ok: boolean, error?: string) {
    const b = this.batch;
    if (!b) return;
    const file = b.files[b.index];
    if (ok) b.ok += 1;
    else {
      b.failed.push(file);
      this.addLog("error", `Batch: ${file}: ${error ?? "failed"}`);
    }
    b.job = null;
    b.index += 1;
    void this.batchNext();
  }

  private async startExport(overwrite: boolean) {
    const e = this.exportRecipe;
    if (!e) return;
    try {
      const job = await api.run(e.recipe, { write: true, output_dir: e.dir, overwrite, tag: e.tag });
      this.track(job, e.tag, `Exporting to ${e.dir}`);
      this.status = { text: "Exporting", kind: "busy" };
    } catch (err) {
      this.showError(err, "Export failed");
    }
  }

  /** The recipe of the current workspace. */
  workspaceRecipe(): Recipe | null {
    if (this.workspace === "bake") return this.bake.low ? this.bakeRecipe(true) : null;
    if (this.workspace === "graph") return this.graph.toRecipe();
    if (this.workspace === "sky") return this.sky.recipe(false, true)?.recipe ?? null;
    return this.recipe(true);
  }

  async saveRecipe() {
    const recipe = this.workspaceRecipe();
    if (!recipe) return;
    const name = this.workspace === "bake" ? this.bake.name : this.workspace === "graph" ? recipe.name || "graph" : this.workspace === "sky" ? recipe.name || "sky" : (this.material?.name ?? "material");
    const defaultPath = this.workspace === "graph" && this.graph.doc?.path ? this.graph.doc.path : `${name}.sigma.toml`;
    const path = await save({ title: "Save recipe", defaultPath, filters: [{ name: "Sigmaray recipe", extensions: ["toml", "json"] }] });
    if (!path) return;
    try {
      const text = await api.recipeText(recipe, extension(path) === "json" ? "json" : "toml");
      await api.writeText(path, text);
      if (this.workspace === "graph" && this.graph.doc) this.graph.doc.path = path;
      this.toast("ok", `Saved the recipe. Run it with sigmaray run ${stem(path)}.${extension(path)}`, { label: "Copy command", run: () => void this.copy(`sigmaray run "${path}"`, "the command") });
    } catch (e) {
      this.showError(e, "Couldn't save the recipe");
    }
  }

  async copyRecipe() {
    const recipe = this.workspaceRecipe();
    if (!recipe) return;
    await this.copy(await api.recipeText(recipe, "toml"), "the recipe");
  }

  async copy(text: string, what: string) {
    try {
      await navigator.clipboard.writeText(text);
      this.toast("ok", `Copied ${what}`);
    } catch (e) {
      this.showError(e, "Couldn't copy");
    }
  }

  async pinCompare() {
    const r = this.currentResult();
    if (!r || r.view.type !== "image") return;
    try {
      const v = (await api.pin(r.job, r.key)) as ImageView;
      this.view.compare = { view: v, label: `${r.label}, pinned` };
      this.view.mode = "compare";
      this.toast("info", `Pinned ${r.label}. Change settings to compare against it.`);
    } catch (e) {
      this.showError(e, "Couldn't pin");
    }
  }

  /** The image shown in the 2D views. */
  currentResult(): { view: ValueView; job: string; key: string; label: string; full: boolean } | null {
    if (this.workspace === "bake") {
      const key = `bake.${this.bakeSelected}`;
      const r = this.bakeResults[key];
      return r ? { ...r, key, label: this.bakeSelected.replace(/_/g, " ") } : null;
    }
    if (this.workspace === "sky") return this.sky.current();
    const doc = this.material;
    if (!doc) return null;
    if (this.selected === "tiling" || this.selected === "source") {
      const r = this.results["tiling.image"];
      if (doc.tiling.enabled && r) return { ...r, key: "tiling.image", label: "Tileable source" };
      const c = this.results["crop.image"];
      if (doc.crop && c) return { ...c, key: "crop.image", label: "Cropped source" };
      return null;
    }
    const key = resultKey(this.selected);
    const r = this.results[key];
    return r ? { ...r, key, label: MAP_BY_ID[this.selected].label } : null;
  }

  // ---------- bake ----------

  bakeRecipe(outputs: boolean): Recipe {
    const b = this.bake;
    const op = this.op("bake.mesh")!;
    const inputs: Recipe["inputs"] = {};
    const nodeInputs: Record<string, string> = {};
    for (const slot of ["low", "high", "cage"] as const) {
      const m = b[slot];
      if (m) {
        inputs[slot] = m.path;
        nodeInputs[slot] = slot;
      }
    }
    const maps = (b.params.maps as string[] | undefined) ?? (op.defaults.maps as string[]);
    // Always bake ray_miss for the viewport overlay; keeping params identical lets export reuse the cached bake.
    const params = maps.includes("ray_miss") ? b.params : { ...b.params, maps: [...maps, "ray_miss"] };
    return {
      version: 1,
      name: b.name,
      inputs,
      nodes: [{ id: "bake", op: op.versioned_id, inputs: nodeInputs, params: changedParams(op, params) }],
      outputs: outputs ? maps.map((m) => ({ from: `bake.${m}`, path: `{name}_${m}.png` })) : [],
    };
  }

  async runBake() {
    if (!this.bake.low || !this.bake.high) {
      this.toast("error", "Add a low-poly and a high-poly mesh first.");
      return;
    }
    if (this.bakeJob) return;
    try {
      const job = await api.run(this.bakeRecipe(false), { tag: "bake" });
      this.bakeJob = job;
      this.track(job, "bake", `Baking ${this.bake.name}`);
      this.status = { text: "Baking", kind: "busy" };
    } catch (e) {
      this.showError(e, "Bake failed");
    }
  }

  cancelJob(job: string) {
    void api.cancel(job);
  }

  // ---------- models and keys ----------

  async refreshModels() {
    try {
      const [m, p] = await Promise.all([api.models(), api.providers()]);
      this.models = m.models;
      this.modelsDir = m.dir;
      this.providers = p.providers;
    } catch (e) {
      this.showError(e, "Couldn't list models");
    }
  }

  async installModel(id: string) {
    this.modelProgress = { ...this.modelProgress, [id]: 0 };
    try {
      await api.installModel(id);
    } catch (e) {
      this.modelDone(id, false, e);
    }
  }

  async removeModel(id: string) {
    const m = this.models.find((x) => x.id === id);
    const yes = await ask(`Remove ${m?.name ?? id}? You can download it again later.`, { title: "Remove model", okLabel: "Remove", cancelLabel: "Keep" });
    if (!yes) return;
    try {
      await api.removeModel(id);
      await this.refreshModels();
    } catch (e) {
      this.showError(e, "Couldn't remove the model");
    }
  }

  private modelDone(id: string, ok: boolean, error?: unknown) {
    const { [id]: _, ...rest } = this.modelProgress;
    this.modelProgress = rest;
    const name = this.models.find((x) => x.id === id)?.name ?? id;
    if (ok) {
      this.toast("ok", `${name} is installed`);
      this.addLog("info", `Installed ${name}`);
      if (this.material) this.schedulePreview(0);
    } else this.showError(error, `Couldn't install ${name}`);
    void this.refreshModels();
  }

  async setKey(provider: string, key: string) {
    try {
      const r = await api.setKey(provider, key);
      const name = this.providers.find((p) => p.id === provider)?.name ?? provider;
      if (r.shadowed_by_env) this.toast("info", `Saved the ${name} key, but an environment variable overrides it.`);
      else this.toast("ok", `Saved the ${name} key in the system keychain`);
      await this.refreshModels();
      return true;
    } catch (e) {
      this.showError(e, "Couldn't save the key");
      return false;
    }
  }

  async removeKey(provider: string) {
    try {
      await api.removeKey(provider);
      await this.refreshModels();
    } catch (e) {
      this.showError(e, "Couldn't remove the key");
    }
  }

  // ---------- job events ----------

  track(job: string, tag: string, label: string) {
    this.jobs = [...this.jobs.filter((j) => j.job !== job), { job, tag, label, nodes: 1, done: 0, fraction: 0, node: "", started: Date.now() }];
  }

  private onEvent(e: JobEvent) {
    const j = this.jobs.find((x) => x.job === e.job);
    const ev = e.event;
    if (e.tag === "graph") this.graph.onEvent(e);
    if (j) {
      if (ev.event === "job_started") j.nodes = Math.max(1, ev.nodes ?? 1);
      else if (ev.event === "node_started") {
        j.node = this.op(ev.op?.split("@")[0] ?? "")?.name ?? ev.op ?? "";
        j.fraction = 0;
      } else if (ev.event === "node_progress") {
        j.fraction = ev.fraction ?? 0;
        if (ev.message) j.node = ev.message;
      } else if (ev.event === "node_finished") {
        j.done += 1;
        j.fraction = 0;
      }
    }
    if (ev.event === "node_failed" && !/cancel/i.test(ev.error ?? "")) this.addLog("error", `${ev.node}: ${ev.error}`);
    if (ev.event === "output_written") this.addLog("info", `Wrote ${ev.path}`);
    if (ev.event === "log") this.addLog(ev.level === "warn" ? "warn" : "info", ev.message ?? "");
  }

  private onDone(d: JobDone) {
    this.jobs = this.jobs.filter((j) => j.job !== d.job);
    const cancelled = !d.ok && d.error?.code === "cancelled";
    if (d.tag === "graph") {
      this.graph.onDone(d);
      return;
    }
    if (d.tag === "sky-preview" || d.tag === "sky-refine") {
      this.sky.onDone(d);
      return;
    }
    if (d.tag === "batch" && this.batch?.job === d.job) {
      if (cancelled) this.batch.cancelled = true;
      else this.batchDone(d.ok, d.error?.message);
      if (cancelled) void this.batchNext();
      return;
    }
    if (cancelled) return;

    if (d.tag === "preview" || d.tag === "refine") {
      const current = d.tag === "preview" ? this.previewJob : this.refineJob;
      if (d.job !== current) return;
      if (!d.ok) {
        this.status = { text: d.error?.message ?? "Preview failed", kind: "error" };
        this.showError(d.error, d.tag === "preview" ? "Preview failed" : "Refine failed");
        return;
      }
      const next: Record<string, ResultEntry> = { ...this.results };
      for (const [k, v] of Object.entries(d.values ?? {})) next[k] = { view: v, job: d.job, full: d.tag === "refine" || !d.preview };
      this.results = next;
      const score = d.values?.["check.score"];
      this.seamScore = score && score.type === "scalar" ? score.value : this.view.mode === "tile" ? this.seamScore : null;
      const cached = d.nodes?.filter((n) => n.cached).length ?? 0;
      this.addLog("info", `${d.tag === "preview" ? "Preview" : "Full resolution"} in ${d.duration_ms} ms (${d.nodes?.length ?? 0} nodes, ${cached} cached)`);
      if (d.tag === "preview") {
        this.previewJob = null;
        this.status = { text: `Preview ready in ${d.duration_ms} ms`, kind: "ok" };
        if (this.view.refine) this.refineTimer = setTimeout(() => void this.runRefine(), 450);
      } else {
        this.refineJob = null;
        this.status = { text: `Full resolution ready in ${((d.duration_ms ?? 0) / 1000).toFixed(1)} s`, kind: "ok" };
      }
      return;
    }

    if (d.tag === "bake") {
      this.bakeJob = null;
      if (!d.ok) {
        this.status = { text: "Bake failed", kind: "error" };
        this.showError(d.error, "Bake failed");
        return;
      }
      const res: Record<string, ResultEntry> = {};
      for (const [k, v] of Object.entries(d.values ?? {})) res[k] = { view: v, job: d.job, full: true };
      this.bakeResults = res;
      const report = d.values?.["bake.report"];
      this.bakeReport = report && report.type === "json" ? report.value : null;
      const maps = Object.keys(res).filter((k) => res[k].view.type === "image").map((k) => k.slice(5));
      if (!maps.includes(this.bakeSelected)) this.bakeSelected = maps[0] ?? "normal";
      const secs = ((d.duration_ms ?? 0) / 1000).toFixed(1);
      this.status = { text: `Baked ${maps.length} maps in ${secs} s on ${this.bakeReport?.backend === "gpu" ? "the GPU" : "the CPU"}`, kind: "ok" };
      this.addLog("info", this.status.text);
      for (const w of this.bakeReport?.warnings ?? []) this.addLog("warn", w);
      if (this.view.mode === "tile" || this.view.mode === "compare") this.view.mode = "3d";
      if (this.view.mode === "3d") this.view.shape = "mesh";
      return;
    }

    if (d.tag === "export" || d.tag === "bake-export") {
      if (!d.ok) {
        if (d.error?.code === "output_exists") void this.confirmOverwrite(d.error.message);
        else {
          this.status = { text: "Export failed", kind: "error" };
          this.showError(d.error, "Export failed");
        }
        return;
      }
      const files = (d.written ?? []).filter((f) => !f.skipped);
      const dir = this.exportRecipe?.dir ?? "";
      this.status = { text: `Exported ${files.length} files`, kind: "ok" };
      this.toast("ok", `Exported ${files.length} files to ${dir}`, files[0] ? { label: "Show in folder", run: () => void revealItemInDir(files[0].path) } : undefined);
    }
  }

  private async confirmOverwrite(message: string) {
    const yes = await ask(`${message}\n\nReplace the existing files?`, { title: "Files already exist", kind: "warning", okLabel: "Replace", cancelLabel: "Keep them" });
    if (yes) await this.startExport(true);
    else this.status = { text: "Export cancelled", kind: "idle" };
  }
}

export const app = new Store();
