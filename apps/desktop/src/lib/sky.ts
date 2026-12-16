import { stem } from "./api";
import { changedParams } from "./schema";
import type { OpInfo, Params, Recipe, RecipeNode, RecipeOutput, SourceInfo } from "./types";

export type SkyInput = "photo" | "equirect" | "cube" | "mirror_ball" | "angular";
export type SkyStep = "source" | "build" | "repair" | "output";
export type SkyFormat = "exr" | "hdr" | "png";

export const SKY_INPUTS: { id: SkyInput; label: string }[] = [
  { id: "photo", label: "Photo" },
  { id: "equirect", label: "Equirectangular" },
  { id: "cube", label: "Cube map" },
  { id: "mirror_ball", label: "Mirror ball" },
  { id: "angular", label: "Angular map" },
];

export const SKY_PROJECTIONS: { id: Exclude<SkyInput, "photo">; label: string }[] = SKY_INPUTS.filter((i) => i.id !== "photo") as { id: Exclude<SkyInput, "photo">; label: string }[];

export const SKY_FORMATS: { id: SkyFormat; label: string }[] = [
  { id: "exr", label: "OpenEXR (HDR)" },
  { id: "hdr", label: "Radiance HDR" },
  { id: "png", label: "PNG" },
];

export const CUBE_FACES = ["px", "nx", "py", "ny", "pz", "nz"] as const;

export const SKY_BUILD_ENGINES = [
  { op: "sky.from_photo", label: "Algorithmic", hint: "Wraps the photo around the horizon and grows the rest of the sky from its own texture. Fast and free." },
  { op: "sky.cloud", label: "Cloud AI", hint: "Your provider paints the rest of the sky one view at a time. Uses your API key and costs money." },
];

export const SKY_REPAIR_ENGINES = [
  { op: "sky.seamless", label: "Algorithmic", hint: "Blends the 360° seam, smooths the poles and fills gaps such as a mirror ball's blind spot. Fast and free." },
  { op: "sky.cloud", label: "Cloud AI", hint: "Your provider repaints the seam, the poles and any gaps. Uses your API key and costs money." },
];

export interface SkyStepState {
  enabled: boolean;
  op: string;
  params: Params;
}

export interface SkyDoc {
  source: SourceInfo;
  name: string;
  /** What the source is; "auto" uses its aspect ratio. */
  input: SkyInput | "auto";
  /** `sky.convert` params that read a cube map, mirror ball or angular map into a panorama. */
  read: Params;
  /** Turns a photo into a panorama. */
  build: SkyStepState;
  repair: SkyStepState;
  /** `sky.convert` params of the exported projection. */
  output: Params;
  format: SkyFormat;
  /** Also export the six cube faces as separate files. */
  faces: boolean;
  outputDir: string | null;
}

const CUBE_GRIDS: [number, number][] = [
  [4, 3],
  [3, 4],
  [6, 1],
  [1, 6],
  [3, 2],
];

/** A 2:1 image is a panorama and a cube layout's aspect is a cube map; anything else is treated as a photo. */
export function detectInput(w: number, h: number): SkyInput {
  if (Math.abs(w / h - 2) < 0.02) return "equirect";
  if (CUBE_GRIDS.some(([c, r]) => w % c === 0 && h === (w / c) * r)) return "cube";
  return "photo";
}

export function skyInput(doc: SkyDoc): SkyInput {
  return doc.input === "auto" ? detectInput(doc.source.width, doc.source.height) : doc.input;
}

/** Photos and mirror balls have gaps to fill; finished panoramas and cube maps are left as they are. */
export function repairByDefault(input: SkyInput): boolean {
  return input === "photo" || input === "mirror_ball";
}

export function newSky(source: SourceInfo, ops: Map<string, OpInfo>): SkyDoc {
  const defaults = (id: string) => structuredClone(ops.get(id)?.defaults ?? {});
  const input = detectInput(source.width, source.height);
  return {
    source,
    name: stem(source.path),
    input: "auto",
    read: defaults("sky.convert"),
    build: { enabled: true, op: "sky.from_photo", params: defaults("sky.from_photo") },
    repair: { enabled: repairByDefault(input), op: "sky.seamless", params: defaults("sky.seamless") },
    output: defaults("sky.convert"),
    format: source.color_space === "linear" ? "exr" : "png",
    faces: false,
    outputDir: null,
  };
}

/** The op and params behind a step, and the params the panel decides so the inspector hides them. */
export function stepOp(doc: SkyDoc, step: SkyStep): { op: string; params: Params; hide: Set<string> } | null {
  const input = skyInput(doc);
  switch (step) {
    case "source":
      if (input === "cube") return { op: "sky.convert", params: doc.read, hide: new Set(["from", "to", "layout", "size", "yaw", "supersample", "blind_spot"]) };
      if (input === "mirror_ball") return { op: "sky.convert", params: doc.read, hide: new Set(["from", "input_layout", "to", "layout", "size", "yaw", "supersample"]) };
      return null;
    case "build":
      return input === "photo" ? { op: doc.build.op, params: doc.build.params, hide: new Set(["source", "repair"]) } : null;
    case "repair":
      return { op: doc.repair.op, params: doc.repair.params, hide: new Set(doc.repair.op === "sky.cloud" ? ["source", "fov", "pitch", "yaw", "width"] : ["projection", "layout"]) };
    case "output":
      return { op: "sky.convert", params: doc.output, hide: new Set(["from", "input_layout", "blind_spot", ...(doc.output.to === "cube" ? [] : ["layout"])]) };
  }
}

export interface SkyRecipe {
  recipe: Recipe;
  /** Result key of the equirect panorama the 3D preview wraps around the scene; "" when that is the source itself. */
  panorama: string;
  /** Result key of the exported image; "" when that is the source itself. */
  final: string;
}

const FILE_LABEL: Record<string, string> = { equirect: "sky", cube: "cube", mirror_ball: "mirrorball", angular: "angular" };

/** `preview` keeps sizes down for live updates; `outputs` adds the files an export writes. */
export function buildSkyRecipe(doc: SkyDoc, o: { ops: Map<string, OpInfo>; preview?: boolean; outputs?: boolean }): SkyRecipe {
  const input = skyInput(doc);
  const nodes: RecipeNode[] = [];
  const add = (id: string, op: string, inputs: Record<string, string>, p: Params) => {
    const info = o.ops.get(op);
    nodes.push({ id, op: info?.versioned_id ?? op, inputs, params: info ? changedParams(info, p) : p });
  };

  let pano = "sky";
  let holes: string | undefined;
  if (input === "photo") {
    const p = { ...doc.build.params };
    if (doc.build.op === "sky.cloud") p.source = "photo";
    else if (o.preview) p.width = Math.min(Number(p.width) || 1024, 1024);
    add("build", doc.build.op, { image: "sky" }, p);
    pano = "build.image";
  } else if (input !== "equirect") {
    add("read", "sky.convert", { image: "sky" }, { ...doc.read, from: input, to: "equirect", size: 0, yaw: 0 });
    pano = "read.image";
    if (input === "mirror_ball") holes = "read.mask";
  }

  if (doc.repair.enabled) {
    const p = { ...doc.repair.params };
    if (doc.repair.op === "sky.cloud") p.source = "panorama";
    else p.projection = "equirect";
    add("repair", doc.repair.op, { image: pano, ...(holes ? { mask: holes } : {}) }, p);
    pano = "repair.image";
  }

  const out = doc.output;
  const size = o.preview ? 0 : Number(out.size) || 0;
  let final = pano;
  if (out.to !== "equirect" || size || Number(out.yaw)) {
    add("output", "sky.convert", { image: pano }, { ...out, from: "equirect", input_layout: "auto", size });
    final = "output.image";
  }

  const outputs: RecipeOutput[] = [];
  if (o.outputs) {
    const bit_depth = doc.format === "png" ? (doc.source.color_space === "linear" ? "16" : "8") : undefined;
    const file = (label: string, from: string) => outputs.push({ from, path: `{name}_${label}.${doc.format}`, ...(bit_depth ? { bit_depth } : {}) });
    file(FILE_LABEL[String(out.to)] ?? "sky", final);
    if (out.to === "cube" && doc.faces) for (const f of CUBE_FACES) file(f, `output.${f}`);
  }

  return {
    recipe: {
      version: 1,
      name: doc.name,
      inputs: { sky: { path: doc.source.path, kind: input === "photo" ? "base_color" : "environment" } },
      nodes,
      outputs,
    },
    panorama: pano.includes(".") ? pano : "",
    final: final.includes(".") ? final : "",
  };
}

/** "Cube map, horizontal cross, 2048 px faces" */
export function describeOutput(out: Params): string {
  const proj = SKY_PROJECTIONS.find((p) => p.id === out.to)?.label ?? String(out.to);
  const size = Number(out.size) || 0;
  const layout = out.to === "cube" ? `, ${String(out.layout).replace(/_/g, " ")}` : "";
  const px = size ? `, ${size} px${out.to === "cube" ? " faces" : ""}` : "";
  return `${proj}${layout}${px}`;
}
