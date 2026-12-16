import { fields } from "./schema";
import type { OpInfo, Params, ProviderRow, Recipe } from "./types";

/** A recipe node that sends data to a cloud provider. */
export interface CloudStep {
  node: string;
  label: string;
  /** Provider id; empty when the node needs one but none is chosen. */
  provider: string;
  /** Most provider calls the node can make in one run. */
  calls: number;
}

const providerKeys = new WeakMap<OpInfo, string | null>();

function providerKey(op: OpInfo): string | null {
  if (!providerKeys.has(op)) providerKeys.set(op, fields(op).find((f) => f.kind === "provider")?.key ?? null);
  return providerKeys.get(op)!;
}

/** The provider a node calls with these params: "" when it needs one that isn't set, null when it stays on this machine. */
export function cloudProvider(op: OpInfo | undefined, params: Params): string | null {
  if (!op) return null;
  const key = providerKey(op);
  const provider = key ? String(params[key] ?? op.defaults[key] ?? "") : "";
  if (provider) return provider;
  return op.capabilities.includes("network") ? "" : null;
}

/** Calls a cloud node can make: its `max_calls` budget, else one. */
export function cloudCalls(op: OpInfo, params: Params): number {
  const v = params.max_calls ?? op.defaults.max_calls;
  return typeof v === "number" && v > 0 ? v : 1;
}

/** Cloud nodes of a recipe; `label` names a node for the confirmation (the op name by default). */
export function cloudSteps(recipe: Recipe | null, ops: Map<string, OpInfo>, label?: (node: string, op: OpInfo) => string): CloudStep[] {
  const out: CloudStep[] = [];
  for (const n of recipe?.nodes ?? []) {
    if (n.enabled === false) continue;
    const op = ops.get(n.op.split("@")[0]);
    const provider = cloudProvider(op, n.params);
    if (op && provider !== null) out.push({ node: n.id, label: label?.(n.id, op) ?? op.name, provider, calls: cloudCalls(op, n.params) });
  }
  return out;
}

/** Upper bound of what the steps cost; `known` is false when a provider has no estimate. */
export function estimateCost(steps: CloudStep[], providers: ProviderRow[]): { usd: number; known: boolean } {
  let usd = 0;
  let known = true;
  for (const s of steps) {
    const each = providers.find((p) => p.id === s.provider)?.estimated_cost_usd;
    if (each == null) known = false;
    else usd += each * s.calls;
  }
  return { usd, known };
}

export function providerName(id: string, providers: ProviderRow[]): string {
  return providers.find((p) => p.id === id)?.name ?? (id || "no provider");
}

/** One line per step for a confirmation: "Make tileable: OpenAI, up to 12 calls". */
export function describeSteps(steps: CloudStep[], providers: ProviderRow[]): string {
  return steps.map((s) => `${s.label}: ${providerName(s.provider, providers)}${s.calls > 1 ? `, up to ${s.calls} calls` : ""}`).join("\n");
}

/**
 * The recipe without its cloud nodes and everything that reads from them, for runs that start on
 * their own (live previews). `held` lists the removed nodes.
 */
export function withoutCloud(recipe: Recipe, steps: CloudStep[]): { recipe: Recipe; held: Set<string> } {
  const held = new Set(steps.map((s) => s.node));
  if (!held.size) return { recipe, held };
  const reads = (ref: string) => held.has(ref.split(".")[0]);
  for (let changed = true; changed; ) {
    changed = false;
    for (const n of recipe.nodes) {
      if (!held.has(n.id) && Object.values(n.inputs).some(reads)) {
        held.add(n.id);
        changed = true;
      }
    }
  }
  return { recipe: { ...recipe, nodes: recipe.nodes.filter((n) => !held.has(n.id)), outputs: recipe.outputs.filter((o) => !reads(o.from)) }, held };
}
