<script lang="ts">
  import { app } from "../store.svelte";
  import { fields, groupFields } from "../schema";
  import { cropOutputSize, cropPixels, MAP_BY_ID, stepCli, TILING_ENGINES, type MapId } from "../material";
  import { cliCommand } from "../material";
  import { cloudCalls, cloudProvider } from "../cloud";
  import { SKY_BUILD_ENGINES, SKY_INPUTS, SKY_REPAIR_ENGINES, skyInput, stepOp, type SkyStep } from "../sky";
  import Field from "./Field.svelte";
  import Icon from "./Icon.svelte";
  import type { OpInfo, Params } from "../types";

  type Target = { kind: "map"; id: MapId } | { kind: "tiling" } | { kind: "bake" } | { kind: "source" } | { kind: "sky"; step: SkyStep } | null;

  const SKY_TITLES: Record<SkyStep, string> = { source: "Sky source", build: "Build the panorama", repair: "Repair seams and poles", output: "Output" };

  const target = $derived<Target>(
    app.workspace === "bake"
      ? { kind: "bake" }
      : app.workspace === "sky"
        ? app.sky.doc
          ? { kind: "sky", step: app.sky.selected }
          : null
        : !app.material
          ? null
          : app.selected === "source"
            ? { kind: "source" }
            : app.selected === "tiling"
              ? { kind: "tiling" }
              : { kind: "map", id: app.selected },
  );

  /** The op behind a sky step; null for steps the source doesn't need. */
  const skyStep = $derived(target?.kind === "sky" && app.sky.doc ? stepOp(app.sky.doc, target.step) : null);

  const op = $derived<OpInfo | undefined>(
    target?.kind === "map"
      ? app.op(MAP_BY_ID[target.id].op)
      : target?.kind === "tiling"
        ? app.op(app.material!.tiling.op)
        : target?.kind === "bake"
          ? app.op("bake.mesh")
          : skyStep
            ? app.op(skyStep.op)
            : undefined,
  );

  const params = $derived<Params>(
    target?.kind === "map" ? app.material!.maps[target.id].params : target?.kind === "tiling" ? app.material!.tiling.params : target?.kind === "bake" ? app.bake.params : (skyStep?.params ?? {}),
  );

  const enabled = $derived(
    target?.kind === "map" ? app.material!.maps[target.id].enabled : target?.kind === "tiling" ? app.material!.tiling.enabled : target?.kind === "sky" && target.step === "repair" ? app.sky.doc!.repair.enabled : true,
  );
  const groups = $derived(op ? groupFields(fields(op).filter((f) => !skyStep?.hide.has(f.key))) : []);
  const title = $derived(
    target?.kind === "map" ? MAP_BY_ID[target.id].label : target?.kind === "tiling" ? "Make tileable" : target?.kind === "bake" ? "Bake settings" : target?.kind === "sky" ? SKY_TITLES[target.step] : "Source",
  );
  const skyEngines = $derived(target?.kind === "sky" ? (target.step === "build" ? SKY_BUILD_ENGINES : target.step === "repair" ? SKY_REPAIR_ENGINES : null) : null);

  /** Local AI or cloud use, shown so nothing AI-backed runs unnoticed. */
  const badge = $derived.by(() => {
    if (!op) return null;
    const model = String(params.ai_model ?? params.model ?? "");
    const provider = cloudProvider(op, params);
    if (provider !== null) {
      const p = app.providers.find((x) => x.id === provider);
      const calls = cloudCalls(op, params);
      const each = p?.estimated_cost_usd;
      const cost = each ? (calls > 1 ? `up to ${calls} calls, at most about $${(each * calls).toFixed(2)} per run` : `about $${each.toFixed(2)} per run`) : calls > 1 ? `up to ${calls} calls per run` : "uses your key";
      return { kind: "cloud", text: p ? `Cloud: ${p.name}` : "Cloud: choose a provider", detail: p ? (p.has_key ? cost : "no API key yet") : "" };
    }
    if (op.id === "seamless.ai_inpaint" || model) {
      const m = app.models.find((x) => x.id === model) ?? app.models.find((x) => x.task === "inpaint" && x.default);
      return { kind: "local", text: `Local AI: ${m?.name ?? (model || "LaMa")}`, detail: m ? `${m.license}${m.installed ? "" : ", not installed"}` : "" };
    }
    return null;
  });

  function setValue(key: string, v: unknown) {
    if (target?.kind === "bake") app.bake.params[key] = v;
    else if (target?.kind === "map") app.setParam(target.id, key, v);
    else if (target?.kind === "tiling") app.setParam("tiling", key, v);
    else if (target?.kind === "sky") app.sky.setParam(target.step, key, v);
  }

  function toggle() {
    if (target?.kind === "map") app.toggleStep(target.id);
    else if (target?.kind === "tiling") app.toggleStep("tiling");
    else if (target?.kind === "sky") app.sky.toggleRepair();
  }

  function setEngine(op: string) {
    if (target?.kind === "tiling") app.setTilingEngine(op);
    else if (target?.kind === "sky" && (target.step === "build" || target.step === "repair")) app.sky.setEngine(target.step, op);
  }

  function commit(key: string) {
    app.commit(`${title.toLowerCase()} ${key.replace(/_/g, " ")}`);
  }

  function copyCli() {
    if (!op) return;
    if (target?.kind === "bake") {
      const b = app.bake;
      const inputs: Record<string, string> = {};
      if (b.low) inputs.low = b.low.path;
      if (b.high) inputs.high = b.high.path;
      if (b.cage) inputs.cage = b.cage.path;
      void app.copy(`${cliCommand(op, inputs, params)} -o ${b.outputDir ?? "out"}`, "the command");
    } else if (app.material && (target?.kind === "map" || target?.kind === "tiling")) {
      void app.copy(stepCli(app.material, target.kind === "map" ? target.id : "tiling", app.ops, app.preset()), "the command");
    } else if (target?.kind === "sky" && app.sky.doc) {
      const shown = Object.fromEntries(Object.entries(params).filter(([k]) => !skyStep?.hide.has(k)));
      void app.copy(`${cliCommand(op, { image: app.sky.doc.source.path }, shown)} -o ${app.sky.doc.outputDir ?? "out"}`, "the command");
    }
  }

  function reset() {
    if (target?.kind === "bake") {
      app.bake.params = structuredClone(op?.defaults ?? {});
      app.commit("reset bake settings");
    } else if (target?.kind === "map") app.resetStep(target.id);
    else if (target?.kind === "tiling") app.resetStep("tiling");
    else if (target?.kind === "sky") app.sky.resetStep(target.step);
  }
</script>

<aside class="inspector">
  {#if !target}
    <div class="empty">
      <p class="muted">Settings for the selected {app.workspace === "sky" ? "step" : "map"} appear here.</p>
    </div>
  {:else if target.kind === "source"}
    {@const s = app.material!.source}
    {@const crop = app.material!.crop}
    {@const px = crop ? cropPixels(s.width, s.height, crop) : null}
    {@const out = crop && px ? cropOutputSize(crop, px) : null}
    <header>
      <h2>Source</h2>
    </header>
    <div class="body scroll">
      <dl class="facts">
        <dt>File</dt><dd title={s.path}>{s.name}</dd>
        <dt>Size</dt><dd>{s.width} × {s.height}</dd>
        <dt>Channels</dt><dd>{s.channels}</dd>
        <dt>Colour</dt><dd>{s.color_space === "srgb" ? "sRGB" : s.color_space}</dd>
        <dt>Crop</dt>
        <dd class="wrap" title={px ? `${px.w} × ${px.h} at ${px.x}, ${px.y}` : undefined}>
          {#if px && out}{px.w} × {px.h}{#if out.width !== px.w || out.height !== px.h}, resampled to {out.width} × {out.height}{/if}{:else}<span class="muted">None</span>{/if}
        </dd>
      </dl>
      <p class="help">Every map is derived from this image{crop ? ", after the crop" : ""}. Select a map on the left to adjust how it's made.</p>
      <div class="actions">
        <button class="btn wide" onclick={() => (app.cropOpen = true)}><Icon name="crop" /> {crop ? "Edit crop" : "Crop"}</button>
        {#if crop}
          <button class="btn wide ghost" onclick={() => app.setCrop(null)}><Icon name="x" /> Remove crop</button>
        {/if}
        <button class="btn wide" onclick={() => app.openDialog("image")}><Icon name="open" /> Replace image</button>
      </div>
    </div>
  {:else if target.kind === "sky" && !op}
    {@const doc = app.sky.doc!}
    {@const input = skyInput(doc)}
    <header>
      <h2>{title}</h2>
    </header>
    <div class="body scroll">
      {#if target.step === "build"}
        <p class="help">The source is already a {SKY_INPUTS.find((i) => i.id === input)?.label.toLowerCase()}, so there is no panorama to build. Set <strong>Source is</strong> to Photo if it's a regular photo.</p>
      {:else}
        <dl class="facts">
          <dt>File</dt><dd title={doc.source.path}>{doc.source.name}</dd>
          <dt>Size</dt><dd>{doc.source.width} × {doc.source.height}</dd>
          <dt>Colour</dt><dd>{doc.source.color_space === "srgb" ? "sRGB" : doc.source.color_space === "linear" ? "Linear (HDR)" : doc.source.color_space}</dd>
          <dt>Read as</dt><dd>{SKY_INPUTS.find((i) => i.id === input)?.label}{doc.input === "auto" ? " (detected)" : ""}</dd>
        </dl>
        <p class="help">
          {#if input === "photo"}A photo covers only part of the sphere. <strong>Build the panorama</strong> wraps it around the horizon and fills in the rest.{:else if input === "equirect"}A 2:1 panorama is used as it is. Turn on <strong>Repair</strong> if its 360° seam or poles show.{:else}The source is read into a panorama first, then repaired and projected to the output.{/if}
        </p>
      {/if}
      <div class="actions">
        <button class="btn wide" onclick={() => app.openDialog("image")}><Icon name="open" /> Replace image</button>
      </div>
    </div>
  {:else if op}
    <header>
      <div class="title-row">
        <h2>{title}</h2>
        {#if target.kind === "map" || target.kind === "tiling" || (target.kind === "sky" && target.step === "repair")}
          <button class="switch" class:on={enabled} role="switch" aria-checked={enabled} aria-label="{target.kind === 'sky' ? 'Run' : 'Export'} {title}" title={target.kind === "sky" ? (enabled ? "On" : "Off") : enabled ? "Included in the export" : "Not exported"} onclick={toggle}><span></span></button>
        {/if}
      </div>
      <p class="op" title={op.description}>{op.name} <span class="faint">{op.versioned_id}</span></p>
      {#if badge}
        <div class="badge {badge.kind}">
          <Icon name={badge.kind === "cloud" ? "cloud" : "sparkle"} size={14} />
          <span>{badge.text}</span>
          {#if badge.detail}<span class="detail">{badge.detail}</span>{/if}
        </div>
      {/if}
    </header>
    <div class="body scroll">
      {#if target.kind === "tiling" || skyEngines}
        {@const engines = skyEngines ?? TILING_ENGINES}
        <div class="engines" role="radiogroup" aria-label="Engine">
          {#each engines as e (e.op)}
            <button role="radio" aria-checked={op.id === e.op} class:on={op.id === e.op} onclick={() => setEngine(e.op)} title={e.hint}>{e.label}</button>
          {/each}
        </div>
        <p class="help">{engines.find((e) => e.op === op.id)?.hint}</p>
      {/if}
      {#if op.description && target.kind !== "tiling" && !skyEngines}
        <p class="help">{op.description}</p>
      {/if}
      {#each groups as g (g.group)}
        <section class:grouped={g.group !== ""}>
          {#if g.group}<h3 class="section-title">{g.group}</h3>{/if}
          {#each g.fields as f (f.key)}
            <Field field={f} value={params[f.key]} onchange={(v) => setValue(f.key, v)} oncommit={() => commit(f.key)} />
          {/each}
        </section>
      {/each}
    </div>
    <footer>
      <button class="btn ghost" onclick={reset} title="Reset every setting of this step"><Icon name="reset" /> Reset</button>
      <button class="btn ghost" onclick={copyCli} title="Copy the equivalent sigmaray command"><Icon name="copy" /> Copy CLI command</button>
    </footer>
  {/if}
</aside>

<style>
  .inspector {
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--panel);
    border-left: 1px solid var(--line);
  }

  header {
    padding: 14px 16px 10px;
    border-bottom: 1px solid var(--line);
  }

  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h2 {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 600;
  }

  .op {
    margin: 2px 0 0;
    font-size: var(--fs-meta);
    color: var(--muted);
  }

  .badge {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
    padding: 5px 8px;
    border-radius: var(--radius-s);
    font-size: var(--fs-label);
    background: var(--accent-soft);
    color: var(--text);
  }

  .badge.cloud {
    background: color-mix(in srgb, var(--warn) 16%, transparent);
  }

  .badge .detail {
    color: var(--muted);
  }

  .body {
    flex: 1;
    min-height: 0;
    padding: 8px 16px 16px;
  }

  section.grouped {
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  section h3 {
    margin-bottom: 4px;
  }

  .help {
    margin: 4px 0 8px;
    font-size: var(--fs-label);
    color: var(--muted);
    line-height: 1.5;
    user-select: text;
  }

  footer {
    display: flex;
    justify-content: space-between;
    padding: 8px 10px;
    border-top: 1px solid var(--line);
  }

  .empty {
    padding: 24px 16px;
  }

  .facts {
    display: grid;
    grid-template-columns: 80px 1fr;
    gap: 6px 10px;
    margin: 10px 0 14px;
    font-size: var(--fs-label);
  }

  .actions {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .facts dt {
    color: var(--muted);
  }

  .facts dd {
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .facts dd.wrap {
    white-space: normal;
  }

  .engines {
    display: flex;
    margin: 6px 0 2px;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    overflow: hidden;
  }

  .engines button {
    flex: 1;
    border: 0;
    padding: 5px 4px;
    background: var(--raised);
    color: var(--muted);
    font-size: var(--fs-label);
  }

  .engines button + button {
    border-left: 1px solid var(--line);
  }

  .engines button.on {
    background: var(--accent-soft);
    color: var(--text);
    font-weight: 500;
  }

  .switch {
    width: 30px;
    height: 17px;
    border-radius: 9px;
    border: 1px solid var(--line-strong);
    background: var(--raised);
    padding: 0;
    position: relative;
  }

  .switch span {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 11px;
    height: 11px;
    border-radius: 50%;
    background: var(--muted);
    transition: transform 140ms var(--ease);
  }

  .switch.on {
    background: var(--accent);
    border-color: var(--accent);
  }

  .switch.on span {
    transform: translateX(13px);
    background: var(--accent-ink);
  }
</style>
