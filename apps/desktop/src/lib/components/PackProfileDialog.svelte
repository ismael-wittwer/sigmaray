<script lang="ts">
  import { app } from "../store.svelte";
  import { CHANNEL_NAMES, describeChannels, MAP_BY_ID, PACK_SOURCES, packedAway } from "../material";
  import type { PackSource } from "../types";
  import Icon from "./Icon.svelte";

  const d = $derived(app.packDraft);
  const p = $derived(d?.draft);

  const allConstant = $derived(!!p && p.channels.every((c) => c.source === "constant"));
  const badValue = $derived(!!p && p.channels.some((c) => c.source === "constant" && !(c.value >= 0 && c.value <= 1)));
  const canSave = $derived(!!p && !!p.name.trim() && !allConstant && !badValue);
  const away = $derived(p ? packedAway(p).map((m) => MAP_BY_ID[m].label.toLowerCase()) : []);

  function setCount(n: number) {
    const c = p!.channels;
    if (n < c.length) c.splice(n);
    while (c.length < n) c.push({ source: "constant", invert: false, value: c.length === 3 ? 1 : 0 });
  }

  function setSource(i: number, source: PackSource) {
    const c = p!.channels[i];
    c.source = source;
    if (source === "constant") c.invert = false;
  }

  function close() {
    app.packDraft = null;
  }

  function onKey(e: KeyboardEvent) {
    if (!d) return;
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && canSave) {
      e.preventDefault();
      void app.savePackProfile();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

{#if d && p}
  <div class="scrim" role="presentation" onclick={close}></div>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Packing profile">
    <header>
      <div>
        <h2>{d.original ? "Edit packing profile" : "New packing profile"}</h2>
        <p class="faint">Saved as JSON in <code>{app.info?.pack_profiles_dir}</code></p>
      </div>
      <button class="btn ghost icon" onclick={close} aria-label="Close"><Icon name="x" /></button>
    </header>

    <div class="body scroll">
      <div class="form">
        <label for="pp-name">Name</label>
        <input id="pp-name" bind:value={p.name} spellcheck="false" />

        <label for="pp-desc">Description</label>
        <input id="pp-desc" bind:value={p.description} placeholder="Optional" />

        <span class="lbl">Channels</span>
        <div class="segmented" role="radiogroup" aria-label="Channel count">
          {#each [1, 2, 3, 4] as n (n)}
            <button role="radio" aria-checked={p.channels.length === n} class:on={p.channels.length === n} onclick={() => setCount(n)}>{CHANNEL_NAMES.slice(0, n).join("")}</button>
          {/each}
        </div>
      </div>

      <table>
        <thead>
          <tr>
            <th>Channel</th>
            <th>Source</th>
            <th title="Write 1 − value, e.g. smoothness from roughness">Invert</th>
            <th title="Used when the source is Constant">Value</th>
          </tr>
        </thead>
        <tbody>
          {#each p.channels as c, i (i)}
            {@const constant = c.source === "constant"}
            <tr>
              <td><span class="chan {CHANNEL_NAMES[i].toLowerCase()}">{CHANNEL_NAMES[i]}</span></td>
              <td>
                <select value={c.source} aria-label="{CHANNEL_NAMES[i]} source" onchange={(e) => setSource(i, e.currentTarget.value as PackSource)}>
                  {#each PACK_SOURCES as s (s.id)}<option value={s.id}>{s.label}</option>{/each}
                </select>
              </td>
              <td>
                <input type="checkbox" bind:checked={c.invert} disabled={constant} aria-label="Invert {CHANNEL_NAMES[i]}" title={c.source === "roughness" ? "Inverted roughness is smoothness" : "Write 1 − value"} />
              </td>
              <td>
                <input type="number" class="value" class:bad={constant && !(c.value >= 0 && c.value <= 1)} min="0" max="1" step="0.05" bind:value={c.value} disabled={!constant} aria-label="{CHANNEL_NAMES[i]} value" />
              </td>
            </tr>
          {/each}
        </tbody>
      </table>

      <p class="summary faint small">
        {describeChannels(p.channels)}.
        {#if away.length}Export profiles with this packing turn off {away.join(", ")} as separate files unless they say otherwise.{/if}
      </p>
      {#if allConstant}<p class="err small">Pack at least one map; every channel is a constant.</p>{/if}
      {#if badValue}<p class="err small">Constant values go from 0 to 1.</p>{/if}
    </div>

    <footer>
      {#if d.original}
        <button class="btn ghost danger" onclick={() => void app.deletePackProfile(d.original!)}><Icon name="trash" size={14} /> Delete</button>
      {/if}
      <span class="spacer"></span>
      <button class="btn" onclick={close}>Cancel</button>
      <button class="btn primary" onclick={() => void app.savePackProfile()} disabled={!canSave}>Save packing <span class="kbd">Ctrl Enter</span></button>
    </footer>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.35);
    z-index: 70;
  }

  .dialog {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(560px, calc(100vw - 40px));
    max-height: calc(100vh - 80px);
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    box-shadow: var(--shadow);
    z-index: 71;
    overflow: hidden;
  }

  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px 10px;
    border-bottom: 1px solid var(--line);
  }

  h2 {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: 600;
  }

  header p {
    margin: 2px 0 0;
    font-size: var(--fs-meta);
    user-select: text;
  }

  .body {
    padding: 14px 16px;
    min-height: 0;
  }

  .form {
    display: grid;
    grid-template-columns: 110px 1fr;
    align-items: center;
    gap: 8px 12px;
    margin-bottom: 16px;
  }

  .form label,
  .lbl {
    color: var(--muted);
    font-size: var(--fs-label);
  }

  .small {
    font-size: var(--fs-meta);
  }

  .err {
    color: var(--danger);
    margin: 4px 0 0;
  }

  input.bad {
    border-color: var(--danger);
  }

  .segmented {
    display: flex;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    overflow: hidden;
  }

  .segmented button {
    flex: 1;
    border: 0;
    background: var(--raised);
    padding: 4px 8px;
    font-size: var(--fs-label);
    color: var(--muted);
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  }

  .segmented button + button {
    border-left: 1px solid var(--line);
  }

  .segmented button.on {
    background: var(--accent-soft);
    color: var(--text);
    font-weight: 500;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-label);
  }

  th {
    text-align: left;
    font-weight: 500;
    color: var(--muted);
    padding: 0 6px 6px;
    border-bottom: 1px solid var(--line);
    white-space: nowrap;
  }

  td {
    padding: 3px 6px;
    white-space: nowrap;
  }

  td:nth-child(2) {
    width: 60%;
  }

  td select {
    width: 100%;
    min-width: 0;
  }

  .value {
    width: 72px;
  }

  .chan {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border-radius: var(--radius-s);
    font-weight: 600;
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
    color: #fff;
  }

  .chan.r {
    background: #c0392b;
  }

  .chan.g {
    background: #27ae60;
  }

  .chan.b {
    background: #2e6fd8;
  }

  .chan.a {
    background: #6b7280;
  }

  .summary {
    margin: 12px 0 0;
    line-height: 1.5;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 16px;
    border-top: 1px solid var(--line);
  }

  .spacer {
    flex: 1;
  }

  .danger {
    color: var(--danger);
  }
</style>
