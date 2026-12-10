<script lang="ts">
  import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
  import { app } from "../store.svelte";
  import type { ModelRow } from "../types";
  import Icon from "./Icon.svelte";

  const TASKS: Record<string, { label: string; use: string }> = {
    depth: { label: "Depth estimation", use: "Height from a single photo (Height, AI model)" },
    normals: { label: "Surface normals", use: "Normals predicted straight from the photo" },
    inpaint: { label: "Inpainting", use: "Local AI seam repair (Make tileable, Local AI)" },
    upscale: { label: "Upscaling", use: "Sharper maps from small sources" },
    delight: { label: "Delighting", use: "Removing baked-in light from albedo" },
  };

  const groups = $derived.by(() => {
    const by = new Map<string, ModelRow[]>();
    for (const m of app.models) by.set(m.task, [...(by.get(m.task) ?? []), m]);
    return [...by.entries()];
  });

  let editing = $state<string | null>(null);
  let keyText = $state("");

  async function saveKey(provider: string) {
    if (!keyText.trim()) return;
    if (await app.setKey(provider, keyText.trim())) {
      editing = null;
      keyText = "";
    }
  }

  function size(mb?: number): string {
    if (!mb) return "";
    return mb >= 1000 ? `${(mb / 1000).toFixed(1)} GB` : `${Math.round(mb)} MB`;
  }
</script>

<div class="models scroll">
  <div class="inner">
    <header>
      <h1>Models & keys</h1>
      <p class="muted">Everything runs on this machine by default. Local models are optional downloads with licences that allow commercial use. Cloud providers only run when you pick one and press Run, using your own API key.</p>
    </header>

    <section>
      <div class="section-head">
        <h2>Local models</h2>
        {#if app.modelsDir}
          <button class="btn ghost small" onclick={() => revealItemInDir(app.modelsDir)} title={app.modelsDir}><Icon name="folder" size={14} /> Models folder</button>
        {/if}
      </div>
      {#each groups as [task, list] (task)}
        <h3 class="section-title">{TASKS[task]?.label ?? task}</h3>
        {#if TASKS[task]}<p class="use">{TASKS[task].use}</p>{/if}
        <div class="table">
          {#each list as m (m.id)}
            {@const p = app.modelProgress[m.id]}
            <div class="row">
              <div class="main">
                <div class="name">
                  {m.name}
                  {#if m.default}<span class="tag">default</span>{/if}
                </div>
                <div class="meta">
                  <span title={m.commercial_use ? "Commercial use allowed" : "Not for commercial use"} class:bad={!m.commercial_use}>{m.license}</span>
                  {#if m.size_mb}<span>{size(m.size_mb)}</span>{/if}
                  {#if m.homepage}<button class="link" onclick={() => openUrl(m.homepage!)}>Project page</button>{/if}
                </div>
                {#if m.notes}<p class="notes">{m.notes}</p>{/if}
                {#if !m.installed && !m.downloadable && m.export}
                  <div class="export">
                    <span>Export it once with</span>
                    <code>{m.export}</code>
                    <button class="btn icon ghost" onclick={() => app.copy(m.export!, "the command")} aria-label="Copy the export command"><Icon name="copy" size={13} /></button>
                  </div>
                {/if}
              </div>
              <div class="state">
                {#if p !== undefined}
                  <div class="bar"><span style:width="{Math.round(p * 100)}%"></span></div>
                  <span class="faint">{Math.round(p * 100)}%</span>
                {:else if m.installed}
                  <span class="ok"><Icon name="check" size={14} /> Installed</span>
                  <button class="btn icon ghost" onclick={() => app.removeModel(m.id)} title="Remove" aria-label="Remove {m.name}"><Icon name="trash" size={14} /></button>
                {:else if m.downloadable}
                  <button class="btn" onclick={() => app.installModel(m.id)}><Icon name="download" size={14} /> Download</button>
                {:else}
                  <span class="faint">Not installed</span>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      {:else}
        <p class="faint">No model manifest found.</p>
      {/each}
    </section>

    <section>
      <h2>Cloud providers</h2>
      <p class="use">Optional. Keys are stored in the system keychain, never in recipes or logs. An environment variable takes priority over a stored key.</p>
      <div class="table">
        {#each app.providers as p (p.id)}
          <div class="row">
            <div class="main">
              <div class="name">{p.name}</div>
              <div class="meta">
                <span>{p.default_model}</span>
                {#if p.estimated_cost_usd}<span>about ${p.estimated_cost_usd.toFixed(2)} per image</span>{/if}
                <button class="link" onclick={() => openUrl(p.homepage)}>Get a key</button>
              </div>
              {#if editing === p.id}
                <form class="key-form" onsubmit={(e) => { e.preventDefault(); void saveKey(p.id); }}>
                  <!-- svelte-ignore a11y_autofocus -->
                  <input type="password" bind:value={keyText} placeholder="Paste your {p.name} API key" autocomplete="off" spellcheck="false" autofocus />
                  <button class="btn primary" type="submit" disabled={!keyText.trim()}>Save</button>
                  <button class="btn ghost" type="button" onclick={() => { editing = null; keyText = ""; }}>Cancel</button>
                </form>
              {/if}
            </div>
            <div class="state">
              {#if p.has_key}
                <span class="ok" title={p.source === "env" ? `From ${p.env_var}` : "Stored in the keychain"}><Icon name="key" size={14} /> {p.key ?? "Key set"}</span>
                {#if p.source === "keychain"}
                  <button class="btn icon ghost" onclick={() => app.removeKey(p.id)} title="Remove the key" aria-label="Remove the {p.name} key"><Icon name="trash" size={14} /></button>
                {:else}
                  <span class="faint">{p.env_var}</span>
                {/if}
              {:else if editing !== p.id}
                <button class="btn" onclick={() => { editing = p.id; keyText = ""; }}><Icon name="key" size={14} /> Add key</button>
              {/if}
            </div>
          </div>
        {/each}
      </div>
    </section>

    <section>
      <h2>Compute</h2>
      <dl class="facts">
        {#if app.info?.gpu}
          <dt>GPU</dt><dd>{app.info.gpu.name}</dd>
          <dt>Backend</dt><dd>{app.info.gpu.backend}, {app.info.gpu.device_type}</dd>
          {#if app.info.gpu.driver}<dt>Driver</dt><dd>{app.info.gpu.driver}</dd>{/if}
        {:else}
          <dt>GPU</dt><dd>None found. Everything runs on the CPU.</dd>
        {/if}
        <dt>Ops</dt><dd>{app.info?.ops.length ?? 0} generators available</dd>
        <dt>Platform</dt><dd>{app.info?.platform}</dd>
      </dl>
      {#each app.info?.plugin_errors ?? [] as e}
        <p class="warning"><Icon name="warning" size={14} /> Plugin {e.plugin}: {e.error}</p>
      {/each}
    </section>
  </div>
</div>

<style>
  .models {
    grid-column: 1 / -1;
    background: var(--bg);
    min-height: 0;
  }

  .inner {
    max-width: 860px;
    margin: 0 auto;
    padding: 32px 28px 60px;
  }

  header h1 {
    margin: 0 0 8px;
    font-size: var(--fs-hero);
    font-weight: 600;
    letter-spacing: -0.015em;
  }

  header p {
    margin: 0;
    max-width: 640px;
    line-height: 1.6;
  }

  section {
    margin-top: 36px;
  }

  h2 {
    margin: 0 0 4px;
    font-size: var(--fs-lead);
    font-weight: 600;
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h3 {
    margin: 22px 0 2px;
  }

  .use {
    margin: 0 0 8px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .table {
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    background: var(--panel);
  }

  .row {
    display: flex;
    gap: 16px;
    align-items: center;
    padding: 10px 14px;
  }

  .row + .row {
    border-top: 1px solid var(--line);
  }

  .main {
    flex: 1;
    min-width: 0;
  }

  .name {
    font-weight: 500;
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .tag {
    font-size: var(--fs-meta);
    color: var(--accent);
    font-weight: 500;
  }

  .meta {
    display: flex;
    gap: 14px;
    margin-top: 2px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .meta .bad {
    color: var(--warn);
  }

  .notes {
    margin: 4px 0 0;
    font-size: var(--fs-label);
    color: var(--faint);
    line-height: 1.5;
  }

  .export {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  code {
    padding: 2px 6px;
    border-radius: var(--radius-s);
    background: var(--raised);
    font-size: var(--fs-meta);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: all;
  }

  .state {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    font-size: var(--fs-label);
  }

  .ok {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--ok);
  }

  .bar {
    width: 110px;
    height: 4px;
    border-radius: 2px;
    background: var(--raised);
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .link {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: var(--fs-label);
  }

  .small {
    padding: 2px 8px;
    font-size: var(--fs-label);
  }

  .key-form {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }

  .key-form input {
    flex: 1;
  }

  .facts {
    display: grid;
    grid-template-columns: 100px 1fr;
    gap: 6px 12px;
    margin: 10px 0 0;
  }

  .facts dt {
    color: var(--muted);
  }

  .facts dd {
    margin: 0;
  }

  .warning {
    display: flex;
    gap: 6px;
    color: var(--warn);
    font-size: var(--fs-label);
  }
</style>
