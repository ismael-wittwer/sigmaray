import { stem } from "./api";
import { changedParams } from "./schema";
import type { BitDepth, ExportPreset, ImageFormat, OpInfo, Params, Recipe, RecipeNode, RecipeOutput, SourceInfo } from "./types";

export type MapId = "albedo" | "height" | "normal" | "ao" | "roughness" | "metallic" | "displacement" | "cavity" | "curvature" | "packed";

export interface MapDef {
  id: MapId;
  label: string;
  op: string;
  port: string;
  /** One line shown under the name in the stack. */
  hint: string;
  /** Part of "Generate full PBR set". */
  core: boolean;
}

/** In dependency order: every map only reads the source or maps listed before it. */
export const MAPS: MapDef[] = [
  { id: "albedo", label: "Albedo", op: "albedo.delight", port: "albedo", hint: "Base colour without baked-in light", core: true },
  { id: "height", label: "Height", op: "height.from_color", port: "height", hint: "Surface relief, optionally from AI depth", core: true },
  { id: "normal", label: "Normal", op: "normal.from_height", port: "normal", hint: "Fine surface direction for lighting", core: true },
  { id: "ao", label: "Ambient occlusion", op: "ao.from_height", port: "ao", hint: "Contact shadows in crevices", core: true },
  { id: "metallic", label: "Metallic", op: "metallic.from_color", port: "metallic", hint: "Which areas are bare metal", core: true },
  { id: "roughness", label: "Roughness", op: "roughness.from_color", port: "roughness", hint: "How blurry reflections are", core: true },
  { id: "displacement", label: "Displacement", op: "displacement.from_height", port: "displacement", hint: "Height for real geometry offset", core: false },
  { id: "cavity", label: "Cavity", op: "cavity.from_height", port: "cavity", hint: "Small-scale dirt and edge mask", core: false },
  { id: "curvature", label: "Curvature", op: "curvature.from_height", port: "curvature", hint: "Convex edges and concave dents", core: false },
  { id: "packed", label: "Packed", op: "pack.channels", port: "packed", hint: "AO, roughness and metallic in one texture", core: true },
];

export const MAP_BY_ID = Object.fromEntries(MAPS.map((m) => [m.id, m])) as Record<MapId, MapDef>;

const FROM_HEIGHT: MapId[] = ["normal", "ao", "displacement", "cavity", "curvature"];

export interface StepState {
  enabled: boolean;
  params: Params;
}

export interface MaterialDoc {
  source: SourceInfo;
  name: string;
  tiling: StepState & { op: string };
  maps: Record<MapId, StepState>;
  preset: string;
  outputDir: string | null;
  seed: number;
}

export function newMaterial(source: SourceInfo, ops: Map<string, OpInfo>, preset: ExportPreset): MaterialDoc {
  const maps = {} as Record<MapId, StepState>;
  for (const m of MAPS) {
    maps[m.id] = { enabled: m.core && (m.id !== "packed" || !!preset.pack), params: structuredClone(ops.get(m.op)?.defaults ?? {}) };
  }
  const doc: MaterialDoc = {
    source,
    name: stem(source.path),
    tiling: { enabled: false, op: "seamless.make", params: structuredClone(ops.get("seamless.make")?.defaults ?? {}) },
    maps,
    preset: preset.id,
    outputDir: null,
    seed: 0,
  };
  applyPreset(doc, preset);
  return doc;
}

export const PACKED_SOURCES: MapId[] = ["ao", "roughness", "metallic"];

/** `pack.channels` presets an export profile can use. */
export const PACK_LAYOUTS = [
  { id: "unreal_orm", label: "ORM (Unreal)", hint: "R = AO, G = roughness, B = metallic" },
  { id: "gltf_orm", label: "ORM (glTF)", hint: "R = occlusion, G = roughness, B = metallic" },
  { id: "godot_orm", label: "ORM (Godot)", hint: "R = AO, G = roughness, B = metallic" },
  { id: "unity_hdrp_mask", label: "Mask map (Unity HDRP)", hint: "R = metallic, G = AO, B = detail, A = smoothness" },
  { id: "unity_urp_metallic", label: "Metallic (Unity URP)", hint: "RGB = metallic, A = smoothness" },
];

export const IMAGE_FORMATS: { id: ImageFormat; label: string; depths: BitDepth[] }[] = [
  { id: "png", label: "PNG", depths: ["8", "16"] },
  { id: "tga", label: "TGA", depths: ["8"] },
  { id: "tiff", label: "TIFF", depths: ["8", "16"] },
  { id: "exr", label: "OpenEXR", depths: ["32"] },
  { id: "jpg", label: "JPEG", depths: ["8"] },
  { id: "webp", label: "WebP", depths: ["8"] },
  { id: "bmp", label: "BMP", depths: ["8"] },
  { id: "dds", label: "DDS", depths: ["8"] },
];

/** Extension written for each format (matches the engine's `ImageFormat::extension`). */
export const FORMAT_EXT: Record<ImageFormat, string> = { png: "png", jpg: "jpg", tiff: "tif", exr: "exr", tga: "tga", bmp: "bmp", webp: "webp", dds: "dds" };

/** The output path template and bit depth for one map; `{name}` is left for the engine. */
export function presetFile(preset: ExportPreset | undefined, map: MapId): { path: string; bit_depth?: BitDepth } {
  if (!preset) return { path: `{name}_${map}.png` };
  const entry = preset.maps[map];
  const stemPart = preset.naming.replaceAll("{suffix}", entry?.suffix || map).replaceAll("{map}", map);
  return { path: `${stemPart}.${FORMAT_EXT[entry?.format ?? preset.format]}`, bit_depth: entry?.bit_depth };
}

/** The preset decides the normal convention, the packing layout and which maps start on. */
export function applyPreset(doc: MaterialDoc, preset: ExportPreset) {
  doc.preset = preset.id;
  doc.maps.normal.params.format = preset.normal_format;
  doc.maps.packed.enabled = !!preset.pack;
  if (preset.pack) doc.maps.packed.params.preset = preset.pack;
  for (const m of MAPS) {
    if (m.id === "packed") continue;
    const want = preset.maps[m.id]?.export;
    // Packed sources still run for the pack; they're only exported on their own if the preset asks.
    if (want !== undefined) doc.maps[m.id].enabled = want;
    else if (PACKED_SOURCES.includes(m.id)) doc.maps[m.id].enabled = !preset.pack;
  }
}

/** Maps that must run: the enabled ones plus what they read from. */
export function neededMaps(doc: MaterialDoc, include?: MapId): Set<MapId> {
  const need = new Set<MapId>(MAPS.filter((m) => doc.maps[m.id].enabled || m.id === include).map((m) => m.id));
  if ([...need].some((m) => FROM_HEIGHT.includes(m))) need.add("height");
  if (need.has("packed")) ["ao", "roughness", "metallic"].forEach((m) => need.add(m as MapId));
  if (need.has("ao")) need.add("height");
  return need;
}

export function sourceRef(doc: MaterialDoc): string {
  return doc.tiling.enabled ? "tiling.image" : "color";
}

export function resultKey(id: MapId): string {
  return `${id}.${MAP_BY_ID[id].port}`;
}

function nodeInputs(id: MapId, src: string, need: Set<MapId>): Record<string, string> {
  if (FROM_HEIGHT.includes(id)) return { height: "height.height" };
  switch (id) {
    case "roughness":
      return need.has("metallic") ? { image: src, metallic: "metallic.metallic" } : { image: src };
    case "packed":
      return { ao: "ao.ao", roughness: "roughness.roughness", metallic: "metallic.metallic" };
    default:
      return { image: src };
  }
}

export interface BuildOptions {
  ops: Map<string, OpInfo>;
  preset?: ExportPreset;
  /** Add the seam check used by the tiling view. */
  check?: boolean;
  /** Add file outputs for every enabled map. */
  outputs?: boolean;
  /** Also compute this map even if it is not exported, so it can be previewed. */
  include?: MapId;
}

function versioned(ops: Map<string, OpInfo>, id: string): string {
  return ops.get(id)?.versioned_id ?? id;
}

export function buildRecipe(doc: MaterialDoc, o: BuildOptions): Recipe {
  const need = neededMaps(doc, o.include);
  const src = sourceRef(doc);
  const nodes: RecipeNode[] = [];
  const params = (op: string, p: Params) => (o.ops.get(op) ? changedParams(o.ops.get(op)!, p) : p);
  if (doc.tiling.enabled) {
    nodes.push({ id: "tiling", op: versioned(o.ops, doc.tiling.op), inputs: { image: "color" }, params: params(doc.tiling.op, doc.tiling.params) });
  }
  for (const m of MAPS) {
    if (!need.has(m.id)) continue;
    nodes.push({ id: m.id, op: versioned(o.ops, m.op), inputs: nodeInputs(m.id, src, need), params: params(m.op, doc.maps[m.id].params) });
  }
  if (o.check) nodes.push({ id: "check", op: versioned(o.ops, "seamless.check"), inputs: { image: src }, params: { preview_size: 1024 } });

  const outputs: RecipeOutput[] = [];
  if (o.outputs) {
    for (const m of MAPS) {
      if (!doc.maps[m.id].enabled) continue;
      const file = presetFile(o.preset, m.id);
      outputs.push({ from: resultKey(m.id), path: file.path, ...(file.bit_depth ? { bit_depth: file.bit_depth } : {}) });
    }
  }
  return {
    version: 1,
    name: doc.name,
    settings: { seed: doc.seed },
    inputs: { color: { path: doc.source.path, kind: "base_color" } },
    nodes,
    outputs,
  };
}

function quote(s: string): string {
  return /^[\w./\\:-]+$/.test(s) ? s : `"${s.replace(/"/g, '\\"')}"`;
}

/** A standalone command for one op, reading the files an export would have written. */
export function cliCommand(op: OpInfo, inputs: Record<string, string>, params: Params): string {
  const parts = ["sigmaray", op.aliases[0] ?? op.id];
  for (const p of op.inputs) {
    if (inputs[p.name]) parts.push(`--${p.name.replace(/_/g, "-")}`, quote(inputs[p.name]));
  }
  for (const [k, v] of Object.entries(changedParams(op, params))) {
    const flag = `--${k.replace(/_/g, "-")}`;
    if (typeof v === "boolean") parts.push(v ? flag : `${flag}=false`);
    else if (Array.isArray(v)) parts.push(flag, v.join(","));
    else if (v !== null && typeof v === "object") parts.push("--set", quote(`${k}=${JSON.stringify(v)}`));
    else parts.push(flag, quote(String(v)));
  }
  return parts.join(" ");
}

export function stepCli(doc: MaterialDoc, id: MapId | "tiling", ops: Map<string, OpInfo>, preset?: ExportPreset): string {
  const fileFor = (m: MapId) => presetFile(preset, m).path.replaceAll("{name}", doc.name);
  if (id === "tiling") return cliCommand(ops.get(doc.tiling.op)!, { image: doc.source.path }, doc.tiling.params);
  const def = MAP_BY_ID[id];
  const op = ops.get(def.op)!;
  const need = neededMaps(doc);
  const inputs: Record<string, string> = {};
  for (const [port, from] of Object.entries(nodeInputs(id, sourceRef(doc), need))) {
    const node = from.split(".")[0];
    inputs[port] = node === "color" || node === "tiling" ? doc.source.path : fileFor(node as MapId);
  }
  return cliCommand(op, inputs, doc.maps[id].params);
}

export const TILING_ENGINES = [
  { op: "seamless.make", label: "Algorithmic", hint: "Quilting, edge blending or PatchMatch. Fast and free." },
  { op: "seamless.ai_inpaint", label: "Local AI", hint: "LaMa repaints the seams on this machine." },
  { op: "seamless.cloud", label: "Cloud AI", hint: "Your provider repaints the seams. Uses your API key and costs money." },
];