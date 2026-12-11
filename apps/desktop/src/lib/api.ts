import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AppInfo, EngineError, ExportPreset, JobDone, JobEvent, MeshInfo, ModelRow, PackProfile, ProviderRow, Recipe, SourceInfo, ValueView } from "./types";

const windows = navigator.userAgent.includes("Windows");
const mediaBase = windows ? "http://sigmaray.localhost" : "sigmaray://localhost";

/** URL of a `sigmaray://` media path such as `img/j3/normal.normal`. */
export function mediaUrl(path: string): string {
  return `${mediaBase}/${path.split("/").map(encodeURIComponent).join("/")}`;
}

/** A ~96 px thumbnail of an `img/...` or `src/...` media path. */
export function thumbUrl(path: string): string {
  if (path.startsWith("img/")) return mediaUrl(`thumb/${path.slice(4)}`);
  if (path.startsWith("src/")) return mediaUrl(`thumbsrc/${path.slice(4)}`);
  return mediaUrl(path);
}

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as EngineError).message);
  return String(e);
}

export interface JobOptions {
  preview?: number | null;
  write?: boolean;
  output_dir?: string | null;
  overwrite?: boolean;
  tag: string;
}

export const api = {
  info: () => invoke<AppInfo>("info"),
  openImage: (path: string, kind?: string) => invoke<SourceInfo>("open_image", { path, kind }),
  openMesh: (path: string) => invoke<MeshInfo>("open_mesh", { path }),
  openFile: (path: string) => invoke<string>("open_file", { path }),
  run: (recipe: Recipe, options: JobOptions) => invoke<string>("run_job", { recipe, options }),
  cancel: (job: string) => invoke<boolean>("cancel_job", { job }),
  pin: (job: string, key: string) => invoke<ValueView>("pin_value", { job, key }),
  recipeText: (recipe: Recipe, format: "toml" | "json") => invoke<string>("recipe_text", { recipe, format }),
  parseRecipe: (text: string, json: boolean) => invoke<Recipe>("parse_recipe", { text, json }),
  writeText: (path: string, contents: string) => invoke<void>("write_text", { path, contents }),
  readText: (path: string) => invoke<string>("read_text", { path }),
  listFiles: (dir: string, extensions: string[]) => invoke<string[]>("list_files", { dir, extensions }),
  saveExportPreset: (preset: ExportPreset) => invoke<ExportPreset[]>("save_export_preset", { preset }),
  deleteExportPreset: (id: string) => invoke<ExportPreset[]>("delete_export_preset", { id }),
  savePackProfile: (profile: PackProfile) => invoke<PackProfile[]>("save_pack_profile", { profile }),
  deletePackProfile: (id: string) => invoke<PackProfile[]>("delete_pack_profile", { id }),
  models: () => invoke<{ dir: string; models: ModelRow[] }>("models"),
  installModel: (id: string) => invoke<void>("install_model", { id }),
  removeModel: (id: string) => invoke<void>("remove_model", { id }),
  providers: () => invoke<{ providers: ProviderRow[]; errors: string[] }>("providers"),
  setKey: (provider: string, key: string) => invoke<{ key: string; shadowed_by_env: boolean }>("set_key", { provider, key }),
  removeKey: (provider: string) => invoke<boolean>("remove_key", { provider }),
};

export function onJobEvent(cb: (e: JobEvent) => void): Promise<UnlistenFn> {
  return listen<JobEvent>("job-event", (e) => cb(e.payload));
}

export function onJobDone(cb: (e: JobDone) => void): Promise<UnlistenFn> {
  return listen<JobDone>("job-done", (e) => cb(e.payload));
}

export function onModelProgress(cb: (e: { id: string; done: number; total: number | null }) => void): Promise<UnlistenFn> {
  return listen("model-progress", (e) => cb(e.payload as { id: string; done: number; total: number | null }));
}

export function onModelDone(cb: (e: { id: string; ok: boolean; error?: EngineError }) => void): Promise<UnlistenFn> {
  return listen("model-done", (e) => cb(e.payload as { id: string; ok: boolean; error?: EngineError }));
}

export const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "tif", "tiff", "tga", "webp", "bmp", "exr", "hdr"];
export const MESH_EXTENSIONS = ["obj", "gltf", "glb", "ply", "fbx"];

export function extension(path: string): string {
  const m = /\.([^./\\]+)$/.exec(path);
  return m ? m[1].toLowerCase() : "";
}

export function dirname(path: string): string {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i > 0 ? path.slice(0, i) : path;
}

export function stem(path: string): string {
  const base = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1);
  const dot = base.lastIndexOf(".");
  return dot > 0 ? base.slice(0, dot) : base;
}

export function joinPath(dir: string, name: string): string {
  const sep = dir.includes("\\") ? "\\" : "/";
  return dir.endsWith(sep) ? dir + name : dir + sep + name;
}
