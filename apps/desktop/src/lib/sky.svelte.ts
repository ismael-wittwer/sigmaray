import { open } from "@tauri-apps/plugin-dialog";
import { api, dirname, mediaUrl, stem } from "./api";
import { cloudSteps, withoutCloud, type CloudStep } from "./cloud";
import { buildSkyRecipe, newSky, repairByDefault, skyInput, stepOp, type SkyDoc, type SkyFormat, type SkyInput, type SkyRecipe, type SkyStep } from "./sky";
import type { ResultEntry, Store } from "./store.svelte";
import type { JobDone, ValueView } from "./types";

const STEP_LABEL: Record<string, string> = { read: "Read the source", build: "Build the panorama", repair: "Repair seams and poles", output: "Output" };

export interface SkySlot {
  url: string;
  /** Radiance HDR rather than an sRGB PNG. */
  hdr: boolean;
}

export class SkyStore {
  doc = $state<SkyDoc | null>(null);
  selected = $state<SkyStep>("output");
  results = $state<Record<string, ResultEntry>>({});
  /** Image results of the current recipe in pipeline order; the last one is exported. */
  chain = $state<string[]>([]);
  cloudPending = $state(false);

  private timer: ReturnType<typeof setTimeout> | undefined;
  private refineTimer: ReturnType<typeof setTimeout> | undefined;
  private previewJob: string | null = null;
  private refineJob: string | null = null;

  constructor(private app: Store) {}

  recipe(preview: boolean, outputs = false): SkyRecipe | null {
    return this.doc ? buildSkyRecipe(this.doc, { ops: this.app.ops, preview, outputs }) : null;
  }

  cloud(built: SkyRecipe | null = this.recipe(false)): CloudStep[] {
    return cloudSteps(built?.recipe ?? null, this.app.ops, (node) => STEP_LABEL[node] ?? node);
  }

  // ---------- documents ----------

  async open(path: string) {
    if (!this.app.info) return;
    this.app.status = { text: `Opening ${stem(path)}`, kind: "busy" };
    try {
      const src = await api.openImage(path);
      this.doc = newSky(src, this.app.ops);
      this.results = {};
      this.selected = "output";
      this.app.addLog("info", `Opened ${src.name} (${src.width}×${src.height}) as a sky`);
      this.app.commit(`open sky ${src.name}`);
      this.schedule(0);
    } catch (e) {
      this.app.showError(e, `Couldn't open ${stem(path)}`);
      this.app.status = { text: "Ready", kind: "idle" };
    }
  }

  restore(doc: SkyDoc | null) {
    this.doc = doc;
    if (doc) this.schedule(0);
  }

  // ---------- editing ----------

  setInput(input: SkyInput | "auto") {
    const doc = this.doc;
    if (!doc || doc.input === input) return;
    doc.input = input;
    doc.repair.enabled = repairByDefault(skyInput(doc));
    if (this.selected === "build" && skyInput(doc) !== "photo") this.selected = "output";
    this.results = {};
    this.app.commit("change what the sky source is");
    this.schedule(0);
  }

  setEngine(step: "build" | "repair", op: string) {
    const s = this.doc?.[step];
    if (!s || s.op === op) return;
    s.op = op;
    s.params = structuredClone(this.app.op(op)?.defaults ?? {});
    if (op === "sky.cloud") {
      const withKey = this.app.providers.find((p) => p.has_key);
      if (withKey) s.params.provider = withKey.id;
    }
    this.app.commit(`${step === "build" ? "build" : "repair"} with ${op === "sky.cloud" ? "cloud AI" : "the algorithm"}`);
    this.schedule();
  }

  toggleRepair(on?: boolean) {
    const doc = this.doc;
    if (!doc) return;
    doc.repair.enabled = on ?? !doc.repair.enabled;
    this.app.commit(`${doc.repair.enabled ? "enable" : "disable"} sky repair`);
    this.schedule();
  }

  setParam(step: SkyStep, key: string, value: unknown) {
    const s = this.doc && stepOp(this.doc, step);
    if (!s) return;
    s.params[key] = value;
    this.schedule();
  }

  resetStep(step: SkyStep) {
    const doc = this.doc;
    const s = doc && stepOp(doc, step);
    if (!doc || !s) return;
    const fresh = structuredClone(this.app.op(s.op)?.defaults ?? {});
    if (step === "source") doc.read = fresh;
    else if (step === "output") doc.output = fresh;
    else doc[step].params = fresh;
    this.app.commit(`reset ${STEP_LABEL[step === "source" ? "read" : step].toLowerCase()}`);
    this.schedule();
  }

  setFormat(format: SkyFormat) {
    if (!this.doc) return;
    this.doc.format = format;
    this.app.commit("sky file format");
  }

  setFaces(on: boolean) {
    if (!this.doc) return;
    this.doc.faces = on;
    this.app.commit(on ? "export cube faces" : "don't export cube faces");
  }

  // ---------- results ----------

  /** The last of `keys` that has a result. */
  private latest(keys: string[]): string | null {
    for (let i = keys.length - 1; i >= 0; i--) if (this.results[keys[i]]) return keys[i];
    return null;
  }

  /** The image shown in the flat views for the selected step; null shows the source. */
  current(): { view: ValueView; job: string; key: string; label: string; full: boolean } | null {
    if (!this.doc || this.selected === "source") return null;
    const upTo = this.selected === "output" ? this.chain.length : this.chain.indexOf(`${this.selected}.image`) + 1;
    const key = this.latest(this.chain.slice(0, upTo));
    if (!key) return null;
    return { ...this.results[key], key, label: STEP_LABEL[key.split(".")[0]] ?? key };
  }

  /** The equirect panorama for the 3D preview. */
  panorama(): SkySlot | null {
    const doc = this.doc;
    if (!doc) return null;
    const key = this.latest(this.chain.filter((k) => k !== "output.image"));
    const v = key ? this.results[key].view : undefined;
    if (v?.type === "image") return v.color_space === "linear" ? { url: mediaUrl(v.path.replace(/^img\//, "hdr/")), hdr: true } : { url: mediaUrl(v.path), hdr: false };
    if (skyInput(doc) !== "equirect") return null;
    return doc.source.color_space === "linear" ? { url: mediaUrl(`hdrsrc/${doc.source.id}`), hdr: true } : { url: mediaUrl(`src/${doc.source.id}`), hdr: false };
  }

  // ---------- running ----------

  schedule(delay = 120) {
    if (!this.doc) return;
    clearTimeout(this.timer);
    clearTimeout(this.refineTimer);
    this.cloudPending = this.cloud().length > 0;
    this.timer = setTimeout(() => void this.run(true), delay);
  }

  private cancel() {
    for (const j of [this.previewJob, this.refineJob]) if (j) void api.cancel(j);
    this.previewJob = this.refineJob = null;
    this.app.jobs = this.app.jobs.filter((j) => j.tag !== "sky-preview" && j.tag !== "sky-refine");
  }

  /** A live preview (or its full-resolution follow-up) without cloud steps. */
  private async run(preview: boolean) {
    const built = this.recipe(preview);
    const info = this.app.info;
    if (!built || !info) return;
    this.chain = built.recipe.nodes.map((n) => `${n.id}.image`);
    const { recipe } = withoutCloud(built.recipe, this.cloud(built));
    if (preview) this.cancel();
    if (!recipe.nodes.length) {
      if (this.cloudPending && preview) this.app.status = { text: "A cloud step is on. Press Run to update the sky.", kind: "idle" };
      return;
    }
    const tag = preview ? "sky-preview" : "sky-refine";
    try {
      const job = await api.run(recipe, preview ? { preview: info.preview_size, tag } : { tag });
      if (preview) this.previewJob = job;
      else this.refineJob = job;
      this.app.track(job, tag, preview ? `Sky preview at ${info.preview_size} px` : "Sky at full resolution");
      this.app.status = { text: preview ? "Updating the sky" : "Refining the sky to full resolution", kind: "busy" };
    } catch (e) {
      this.app.showError(e, preview ? "Sky preview failed" : "Sky refine failed");
    }
  }

  /** Whether the preview was smaller than the export: a downscaled source, a fixed output size or a capped photo panorama. */
  private previewDiffers(): boolean {
    const doc = this.doc;
    if (!doc) return false;
    return Math.max(doc.source.width, doc.source.height) > (this.app.info?.preview_size ?? 0) || !!Number(doc.output.size) || skyInput(doc) === "photo";
  }

  /** Run every step, cloud ones included, after asking. */
  async runCloud() {
    const built = this.recipe(false);
    if (!built || !(await this.app.confirmCloud(this.cloud(built), "the sky"))) return;
    clearTimeout(this.timer);
    clearTimeout(this.refineTimer);
    this.cancel();
    this.chain = built.recipe.nodes.map((n) => `${n.id}.image`);
    try {
      const job = await api.run(built.recipe, { tag: "sky-refine" });
      this.refineJob = job;
      this.cloudPending = false;
      this.app.track(job, "sky-refine", "Sky with cloud steps");
      this.app.status = { text: "Waiting for the cloud provider", kind: "busy" };
    } catch (e) {
      this.app.showError(e, "Cloud run failed");
    }
  }

  onDone(d: JobDone) {
    const preview = d.tag === "sky-preview";
    if (d.job !== (preview ? this.previewJob : this.refineJob)) return;
    if (preview) this.previewJob = null;
    else this.refineJob = null;
    if (!d.ok) {
      if (d.error?.code === "cancelled") return;
      this.app.status = { text: d.error?.message ?? "Sky preview failed", kind: "error" };
      this.app.showError(d.error, preview ? "Sky preview failed" : "Sky run failed");
      return;
    }
    const next = { ...this.results };
    for (const [k, v] of Object.entries(d.values ?? {})) next[k] = { view: v, job: d.job, full: !preview };
    this.results = next;
    this.app.addLog("info", `Sky ${preview ? "preview" : "at full resolution"} in ${d.duration_ms} ms`);
    if (preview) {
      this.app.status = { text: `Sky preview ready in ${d.duration_ms} ms`, kind: "ok" };
      if (this.app.view.refine && this.previewDiffers()) this.refineTimer = setTimeout(() => void this.run(false), 450);
    } else {
      this.app.status = { text: `Sky ready in ${((d.duration_ms ?? 0) / 1000).toFixed(1)} s`, kind: "ok" };
    }
  }

  // ---------- export ----------

  async exportSky(chooseDir = false) {
    const doc = this.doc;
    if (!doc) return;
    let dir = doc.outputDir;
    if (!dir || chooseDir) {
      const picked = await open({ directory: true, title: "Export the sky to", defaultPath: dir ?? dirname(doc.source.path) });
      if (typeof picked !== "string") return;
      dir = doc.outputDir = picked;
    }
    const built = this.recipe(false, true)!;
    if (!(await this.app.confirmCloud(this.cloud(built), "the sky"))) return;
    await this.app.exportTo(built.recipe, dir);
  }
}
