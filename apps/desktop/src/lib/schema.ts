import type { JsonSchema, OpInfo, Params } from "./types";

export type FieldKind = "toggle" | "slider" | "number" | "choice" | "multichoice" | "model" | "provider" | "text" | "textarea" | "color" | "json";

export interface Choice {
  value: unknown;
  label: string;
  description?: string;
}

export interface Field {
  key: string;
  label: string;
  description: string;
  kind: FieldKind;
  group: string;
  default: unknown;
  min?: number;
  max?: number;
  /** The schema has no maximum; the slider range is a suggestion and typing can exceed it. */
  softMax?: boolean;
  step?: number;
  integer?: boolean;
  choices?: Choice[];
  nullable?: boolean;
  task?: string;
}

const WORDS: Record<string, string> = {
  ao: "AO",
  ai: "AI",
  id: "ID",
  ids: "IDs",
  uv: "UV",
  uvs: "UVs",
  f0: "F0",
  rgb: "RGB",
  hdrp: "HDRP",
  urp: "URP",
  orm: "ORM",
  gltf: "glTF",
  opengl: "OpenGL",
  directx: "DirectX",
  sobel: "Sobel",
  scharr: "Scharr",
  lama: "LaMa",
  patchmatch: "PatchMatch",
  byok: "BYOK",
};

/** `ao_rays` -> "AO rays", `unity_hdrp_mask` -> "Unity HDRP mask". */
export function prettify(key: string): string {
  return key
    .split(/[_\s]+/)
    .filter(Boolean)
    .map((w, i) => WORDS[w.toLowerCase()] ?? (i === 0 ? w[0].toUpperCase() + w.slice(1) : w))
    .join(" ");
}

export function resolve(root: JsonSchema, s: JsonSchema | undefined): JsonSchema {
  let cur = s ?? {};
  for (let guard = 0; cur.$ref && guard < 8; guard++) {
    const name = cur.$ref.replace(/^#\/(\$defs|definitions)\//, "");
    const target = (root.$defs ?? (root as { definitions?: Record<string, JsonSchema> }).definitions ?? {})[name] ?? {};
    const { $ref: _ref, ...rest } = cur;
    cur = { ...target, ...rest };
  }
  return cur;
}

/** Split `anyOf: [X, {type: null}]` and `type: [x, "null"]` into the inner schema plus a nullable flag. */
function unwrapNullable(root: JsonSchema, s: JsonSchema): { inner: JsonSchema; nullable: boolean } {
  const r = resolve(root, s);
  const alts = r.anyOf ?? r.oneOf;
  if (alts && alts.length === 2 && alts.some((a) => a.type === "null")) {
    const inner = resolve(root, alts.find((a) => a.type !== "null"));
    return { inner: { ...inner, description: r.description ?? inner.description }, nullable: true };
  }
  if (Array.isArray(r.type) && r.type.includes("null")) {
    return { inner: { ...r, type: r.type.find((t) => t !== "null") }, nullable: true };
  }
  return { inner: r, nullable: false };
}

export function enumChoices(root: JsonSchema, s: JsonSchema | undefined): Choice[] | null {
  const r = resolve(root, s);
  if (r.enum) return r.enum.filter((v) => v !== null).map((v) => ({ value: v, label: prettify(String(v)) }));
  const alts = r.oneOf ?? r.anyOf;
  if (!alts) return null;
  const out: Choice[] = [];
  for (const a0 of alts) {
    const a = resolve(root, a0);
    if (a.const !== undefined) out.push({ value: a.const, label: prettify(String(a.const)), description: a.description });
    else if (a.enum) a.enum.forEach((v) => out.push({ value: v, label: prettify(String(v)), description: a.description }));
    else return null;
  }
  return out.length ? out : null;
}

function niceStep(range: number, integer: boolean): number {
  if (integer) return 1;
  const raw = range / 200;
  const p = Math.pow(10, Math.floor(Math.log10(raw)));
  const n = raw / p;
  return (n < 2 ? 1 : n < 5 ? 2 : 5) * p;
}

export function fields(op: OpInfo): Field[] {
  const root = op.params_schema;
  const props = root.properties ?? {};
  const out: Field[] = [];
  for (const [key, raw] of Object.entries(props)) {
    const { inner: s, nullable } = unwrapNullable(root, raw);
    const ui = (raw["x-ui"] ?? s["x-ui"] ?? {}) as JsonSchema["x-ui"] & object;
    const description = (raw.description ?? s.description ?? "").replace(/`/g, "");
    const base = { key, label: prettify(key), description, group: ui.group ?? "", default: op.defaults[key], nullable };
    const type = Array.isArray(s.type) ? s.type[0] : s.type;
    const choices = enumChoices(root, s);

    if (ui.widget === "model") out.push({ ...base, kind: "model", task: ui.task });
    else if (ui.widget === "provider") out.push({ ...base, kind: "provider" });
    else if (ui.widget === "textarea") out.push({ ...base, kind: "textarea" });
    else if (ui.widget === "color" || s.format === "color") out.push({ ...base, kind: "color" });
    else if (choices) out.push({ ...base, kind: "choice", choices });
    else if (type === "boolean") out.push({ ...base, kind: "toggle" });
    else if (type === "integer" || type === "number") {
      const integer = type === "integer";
      const min = raw.minimum ?? s.minimum;
      let max = raw.maximum ?? s.maximum;
      let softMax = false;
      if (min !== undefined && max === undefined) {
        const d = Number(op.defaults[key] ?? 1);
        max = Math.max(d * 4, min + (integer ? 16 : 1));
        if (integer) max = Math.round(max);
        softMax = true;
      }
      if (min !== undefined && max !== undefined) out.push({ ...base, kind: "slider", min, max, softMax, integer, step: ui.step ?? niceStep(max - min, integer) });
      else out.push({ ...base, kind: "number", integer, step: integer ? 1 : 0.01 });
    } else if (type === "array") {
      const items = enumChoices(root, s.items);
      out.push(items ? { ...base, kind: "multichoice", choices: items } : { ...base, kind: "json" });
    } else if (type === "string") out.push({ ...base, kind: "text" });
    else out.push({ ...base, kind: "json" });
  }
  return out;
}

export function groupFields(list: Field[]): { group: string; fields: Field[] }[] {
  const groups = new Map<string, Field[]>();
  for (const f of list) {
    if (!groups.has(f.group)) groups.set(f.group, []);
    groups.get(f.group)!.push(f);
  }
  return [...groups.entries()].sort(([a], [b]) => (a === "" ? -1 : b === "" ? 1 : 0)).map(([group, fields]) => ({ group, fields }));
}

export function isDefault(f: Field, v: unknown): boolean {
  return JSON.stringify(v ?? null) === JSON.stringify(f.default ?? null);
}

/** Params that differ from the op defaults (what a recipe or CLI command needs to state). */
export function changedParams(op: OpInfo, params: Params): Params {
  const out: Params = {};
  for (const [k, v] of Object.entries(params)) {
    if (JSON.stringify(v) !== JSON.stringify(op.defaults[k])) out[k] = v;
  }
  return out;
}

export function formatNumber(v: number, integer?: boolean): string {
  if (integer) return String(Math.round(v));
  const a = Math.abs(v);
  return a >= 100 ? v.toFixed(0) : a >= 10 ? v.toFixed(1) : a >= 1 ? v.toFixed(2) : v.toFixed(3);
}
