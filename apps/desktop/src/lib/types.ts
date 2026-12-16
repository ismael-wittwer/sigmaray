export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export type Params = Record<string, unknown>;

export interface JsonSchema {
  type?: string | string[];
  description?: string;
  title?: string;
  default?: unknown;
  minimum?: number;
  maximum?: number;
  enum?: unknown[];
  const?: unknown;
  oneOf?: JsonSchema[];
  anyOf?: JsonSchema[];
  items?: JsonSchema;
  properties?: Record<string, JsonSchema>;
  additionalProperties?: JsonSchema | boolean;
  $ref?: string;
  $defs?: Record<string, JsonSchema>;
  format?: string;
  "x-ui"?: { widget?: string; group?: string; task?: string; step?: number };
  [key: string]: unknown;
}

export interface PortSpec {
  name: string;
  type: "image" | "mesh" | "scalar" | "text" | "json";
  kind?: string;
  required: boolean;
  description?: string;
}

export interface OpInfo {
  id: string;
  version: number;
  versioned_id: string;
  name: string;
  category: string;
  description: string;
  aliases: string[];
  inputs: PortSpec[];
  outputs: PortSpec[];
  capabilities: string[];
  examples: { description: string; cli: string }[];
  params_schema: JsonSchema;
  defaults: Params;
}

export type ImageFormat = "png" | "jpg" | "tiff" | "exr" | "hdr" | "tga" | "bmp" | "webp" | "dds";
export type BitDepth = "8" | "16" | "32";

export interface PresetMap {
  suffix?: string;
  format?: ImageFormat;
  bit_depth?: BitDepth;
  /** Turn the map on or off when the profile is picked. */
  export?: boolean;
}

/** An export profile, stored as JSON. Built-in ones ship with the engine; custom ones live in `export_presets_dir`. */
export interface ExportPreset {
  id: string;
  name: string;
  description: string;
  normal_format: "opengl" | "directx";
  pack?: string;
  /** File name without extension: `{name}`, `{suffix}` and `{map}` are replaced. */
  naming: string;
  format: ImageFormat;
  maps: Partial<Record<string, PresetMap>>;
  builtin: boolean;
}

export type PackSource = "ao" | "roughness" | "metallic" | "detail_mask" | "height" | "cavity" | "curvature" | "constant";

/** One channel of a packed texture; the same shape as a `pack.channels` layout entry. */
export interface PackChannel {
  source: PackSource;
  /** Write 1 - value, e.g. smoothness from roughness. */
  invert: boolean;
  /** The value of a constant channel. */
  value: number;
}

/** A packing profile: what goes into R, G, B and optionally A. Built-in ids match the `pack.channels` presets. */
export interface PackProfile {
  id: string;
  name: string;
  description: string;
  channels: PackChannel[];
  builtin: boolean;
}

export interface GpuInfo {
  name: string;
  backend: string;
  device_type: string;
  driver: string;
}

export interface AppInfo {
  version: string;
  gpu: GpuInfo | null;
  ops: OpInfo[];
  export_presets: ExportPreset[];
  export_preset_errors: { file: string; error: string }[];
  export_presets_dir: string;
  pack_profiles: PackProfile[];
  pack_profile_errors: { file: string; error: string }[];
  pack_profiles_dir: string;
  plugin_errors: { plugin: string; error: string }[];
  platform: string;
  preview_size: number;
  /** Files passed on the command line. */
  open?: string[];
}

export interface SourceInfo {
  id: string;
  path: string;
  name: string;
  width: number;
  height: number;
  channels: number;
  kind: string;
  color_space: string;
}

export interface MeshInfo {
  id: string;
  path: string;
  name: string;
  vertices: number;
  triangles: number;
  has_uvs: boolean;
  materials: string[];
  bounds: { min: number[]; max: number[] };
  displayable: boolean;
}

export interface ImageView {
  type: "image";
  width: number;
  height: number;
  channels: number;
  kind: string;
  color_space: string;
  min: number;
  max: number;
  mean: number;
  path: string;
  raw: string;
}

export type ValueView =
  | ImageView
  | { type: "json"; value: any }
  | { type: "scalar"; value: number }
  | { type: "text"; value: string }
  | { type: "mesh"; vertices: number; triangles: number };

export interface WrittenFile {
  from: string;
  path: string;
  kind: string;
  width: number;
  height: number;
  bit_depth: string;
  skipped: boolean;
}

export interface EngineError {
  code: string;
  message: string;
  exit_code?: number;
}

export interface JobDone {
  job: string;
  tag: string;
  ok: boolean;
  values?: Record<string, ValueView>;
  written?: WrittenFile[];
  nodes?: { id: string; op: string; cached: boolean; duration_ms: number }[];
  duration_ms?: number;
  preview?: number | null;
  error?: EngineError;
}

export interface EngineEvent {
  event: "job_started" | "node_started" | "node_progress" | "node_finished" | "node_failed" | "output_written" | "job_finished" | "log";
  node?: string;
  op?: string;
  fraction?: number;
  message?: string;
  error?: string;
  nodes?: number;
  path?: string;
  level?: string;
  cached?: boolean;
  duration_ms?: number;
}

export interface JobEvent {
  job: string;
  tag: string;
  event: EngineEvent;
}

export interface RecipeNode {
  id: string;
  op: string;
  inputs: Record<string, string>;
  params: Params;
  enabled?: boolean;
  position?: [number, number];
}

export interface RecipeOutput {
  from: string;
  path: string;
  bit_depth?: string;
  optional?: boolean;
}

export interface Recipe {
  version: 1;
  name: string;
  settings?: { seed?: number };
  inputs: Record<string, string | { path?: string; kind?: string; value?: unknown }>;
  nodes: RecipeNode[];
  outputs: RecipeOutput[];
}

export interface ModelRow {
  id: string;
  name: string;
  task: string;
  default?: boolean;
  license: string;
  commercial_use: boolean;
  url?: string;
  homepage?: string;
  export?: string;
  size_mb?: number;
  notes?: string;
  installed: boolean;
  path?: string | null;
  downloadable: boolean;
}

export interface ProviderRow {
  id: string;
  name: string;
  default_model: string;
  env_var: string;
  has_key: boolean;
  source: "env" | "keychain" | null;
  key: string | null;
  estimated_cost_usd: number | null;
  homepage: string;
}
