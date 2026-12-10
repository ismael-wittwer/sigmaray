<script lang="ts">
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";

  const job = $derived(app.jobs.at(-1));
  const gpu = $derived(app.info?.gpu ? app.info.gpu.name : "CPU only");
  const errors = $derived(app.log.filter((l) => l.level === "error").length);
  let logEl: HTMLDivElement | undefined = $state();

  $effect(() => {
    void app.log.length;
    if (app.logOpen && logEl) logEl.scrollTop = logEl.scrollHeight;
  });

  function time(t: number): string {
    return new Date(t).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  }

  function progress(j: NonNullable<typeof job>): number {
    return Math.min(1, (j.done + j.fraction) / Math.max(1, j.nodes));
  }
</script>

{#if app.logOpen}
  <div class="drawer">
    <div class="drawer-head">
      <span class="section-title">Log</span>
      <div>
        <button class="btn ghost small" onclick={() => app.copy(app.log.map((l) => `${time(l.time)} ${l.level} ${l.text}`).join("\n"), "the log")}><Icon name="copy" size={13} /> Copy</button>
        <button class="btn ghost small" onclick={() => (app.log = [])}>Clear</button>
        <button class="btn icon ghost" onclick={() => (app.logOpen = false)} aria-label="Close the log"><Icon name="x" size={14} /></button>
      </div>
    </div>
    <div class="lines scroll" bind:this={logEl}>
      {#each app.log as l, i (i)}
        <div class="line {l.level}"><span class="t">{time(l.time)}</span><span>{l.text}</span></div>
      {:else}
        <p class="faint">Nothing logged yet.</p>
      {/each}
    </div>
  </div>
{/if}

<footer class="bar">
  <div class="status {app.status.kind}">
    {#if job}
      <span class="spinner"></span>
      <span class="label">{job.label}{job.node ? `: ${job.node}` : ""}</span>
      <span class="track"><span style:width="{Math.round(progress(job) * 100)}%"></span></span>
      <button class="btn ghost small" onclick={() => app.cancelJob(job.job)} title="Cancel"><Icon name="stop" size={12} /> Cancel</button>
    {:else}
      <span class="dot"></span>
      <span class="label">{app.status.text}</span>
    {/if}
  </div>
  <div class="right">
    <span class="faint" title="Compute device"><Icon name="chip" size={13} /> {gpu}</span>
    <button class="btn ghost small" class:alert={errors > 0} onclick={() => (app.logOpen = !app.logOpen)} title="Show the log">
      <Icon name="log" size={13} /> Log{errors ? ` (${errors})` : ""}
    </button>
  </div>
</footer>

<style>
  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: var(--bar);
    padding: 0 8px 0 12px;
    background: var(--panel);
    border-top: 1px solid var(--line);
    font-size: var(--fs-label);
  }

  .status {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    color: var(--muted);
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    max-width: 520px;
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--faint);
  }

  .status.ok .dot {
    background: var(--ok);
  }

  .status.error {
    color: var(--danger);
  }

  .status.error .dot {
    background: var(--danger);
  }

  .spinner {
    width: 11px;
    height: 11px;
    border-radius: 50%;
    border: 2px solid var(--line-strong);
    border-top-color: var(--accent);
    animation: spin 0.8s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .track {
    width: 120px;
    height: 3px;
    border-radius: 2px;
    background: var(--raised);
    overflow: hidden;
  }

  .track span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 120ms linear;
  }

  .right {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .right .faint {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .small {
    padding: 2px 7px;
    font-size: var(--fs-label);
  }

  .alert {
    color: var(--danger);
  }

  .drawer {
    position: absolute;
    left: 0;
    right: 0;
    bottom: var(--bar);
    height: 220px;
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border-top: 1px solid var(--line);
    box-shadow: var(--shadow);
    z-index: 20;
  }

  .drawer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 8px 4px 12px;
    border-bottom: 1px solid var(--line);
  }

  .drawer-head div {
    display: flex;
    gap: 4px;
  }

  .lines {
    flex: 1;
    padding: 6px 12px;
    font-size: var(--fs-label);
    user-select: text;
  }

  .line {
    display: flex;
    gap: 12px;
    padding: 1px 0;
  }

  .line .t {
    color: var(--faint);
    flex: none;
  }

  .line.warn {
    color: var(--warn);
  }

  .line.error {
    color: var(--danger);
  }
</style>
