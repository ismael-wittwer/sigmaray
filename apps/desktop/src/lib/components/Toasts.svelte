<script lang="ts">
  import { fly } from "svelte/transition";
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";
</script>

<div class="toasts" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class="toast {t.kind}" transition:fly={{ y: 8, duration: 160 }} role={t.kind === "error" ? "alert" : "status"}>
      <Icon name={t.kind === "error" ? "warning" : t.kind === "ok" ? "check" : "info"} size={15} />
      <span class="text">{t.text}</span>
      {#if t.action}
        <button class="act" onclick={() => { t.action?.run(); app.dismiss(t.id); }}>{t.action.label}</button>
      {/if}
      <button class="close" onclick={() => app.dismiss(t.id)} aria-label="Dismiss"><Icon name="x" size={13} /></button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    right: calc(var(--right) + 14px);
    bottom: calc(var(--bar) + 14px);
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 8px;
    z-index: 50;
    pointer-events: none;
  }

  .toast {
    pointer-events: auto;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    max-width: 440px;
    padding: 9px 10px 9px 12px;
    background: var(--raised);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-m);
    box-shadow: var(--shadow);
    font-size: var(--fs-label);
    line-height: 1.45;
  }

  .toast :global(svg) {
    flex: none;
    margin-top: 1px;
  }

  .toast.ok :global(svg:first-child) {
    color: var(--ok);
  }

  .toast.error {
    border-color: color-mix(in srgb, var(--danger) 50%, var(--line));
  }

  .toast.error :global(svg:first-child) {
    color: var(--danger);
  }

  .toast.info :global(svg:first-child) {
    color: var(--accent);
  }

  .text {
    flex: 1;
    user-select: text;
    word-break: break-word;
  }

  .act {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-weight: 500;
    white-space: nowrap;
  }

  .close {
    border: 0;
    background: none;
    padding: 0;
    color: var(--faint);
  }

  .close:hover {
    color: var(--text);
  }
</style>
