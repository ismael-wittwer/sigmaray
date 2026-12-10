<script lang="ts">
  import { app } from "../store.svelte";
  import { formatNumber, isDefault, type Field } from "../schema";
  import { pickColor } from "../eyedropper";
  import Icon from "./Icon.svelte";

  let {
    field,
    value,
    onchange,
    oncommit,
  }: {
    field: Field;
    value: unknown;
    /** Every change, including while dragging (drives live previews). */
    onchange: (v: unknown) => void;
    /** A finished edit worth an undo step. */
    oncommit: (v: unknown) => void;
  } = $props();

  const v = $derived(value ?? field.default);
  const changed = $derived(!isDefault(field, value ?? field.default));
  let jsonText = $state("");
  let jsonError = $state(false);

  $effect(() => {
    if (field.kind === "json") jsonText = JSON.stringify(v ?? {}, null, 1);
  });

  function set(nv: unknown) {
    onchange(nv);
    oncommit(nv);
  }

  function reset() {
    set(structuredClone(field.default));
  }

  function numberInput(e: Event) {
    const raw = (e.target as HTMLInputElement).value;
    let n = Number(raw);
    if (raw.trim() === "" || Number.isNaN(n)) return;
    if (field.integer) n = Math.round(n);
    if (field.min !== undefined) n = Math.max(field.min, n);
    if (field.max !== undefined && !field.softMax) n = Math.min(field.max, n);
    set(n);
  }

  async function pick() {
    const hex = await pickColor();
    if (hex) set(hex);
  }

  function toggleChoice(c: unknown) {
    const list = Array.isArray(v) ? [...v] : [];
    const i = list.indexOf(c);
    if (i >= 0) list.splice(i, 1);
    else list.push(c);
    const order = field.choices!.map((x) => x.value);
    set(list.sort((a, b) => order.indexOf(a) - order.indexOf(b)));
  }

  const models = $derived(app.models.filter((m) => !field.task || m.task === field.task));
  const fraction = $derived(field.kind === "slider" ? Math.min(1, Math.max(0, ((Number(v) - field.min!) / (field.max! - field.min!)) || 0)) : 0);
  const id = $derived(`f-${field.key}`);
</script>

<div class="field" class:wide={["multichoice", "textarea", "json", "model", "provider"].includes(field.kind) || (field.choices?.length ?? 0) > 3}>
  <div class="head">
    <label for={id} title={field.description} ondblclick={reset}>{field.label}</label>
    {#if changed}
      <button class="reset" title="Reset to {JSON.stringify(field.default)}" onclick={reset} aria-label="Reset {field.label}">●</button>
    {/if}
  </div>

  <div class="control">
    {#if field.kind === "toggle"}
      <button {id} class="switch" class:on={!!v} role="switch" aria-checked={!!v} onclick={() => set(!v)} aria-label={field.label}><span></span></button>
    {:else if field.kind === "slider"}
      <div class="slider" style="--f: {fraction}">
        <input
          {id}
          type="range"
          min={field.min}
          max={field.max}
          step={field.step}
          value={Math.min(Number(v), field.max!)}
          oninput={(e) => onchange(field.integer ? Math.round(Number((e.target as HTMLInputElement).value)) : Number((e.target as HTMLInputElement).value))}
          onchange={(e) => oncommit(Number((e.target as HTMLInputElement).value))}
        />
        <input class="num" type="text" inputmode="decimal" value={formatNumber(Number(v), field.integer)} onchange={numberInput} aria-label="{field.label} value" />
      </div>
    {:else if field.kind === "number"}
      <input {id} class="num solo" type="number" step={field.step} value={Number(v)} onchange={numberInput} />
    {:else if field.kind === "choice"}
      {@const opts = field.nullable ? [{ value: null, label: "None" }, ...field.choices!] : field.choices!}
      {#if opts.length <= 3}
        <div class="segmented" role="radiogroup" aria-label={field.label}>
          {#each opts as c (String(c.value))}
            <button role="radio" aria-checked={v === c.value} class:on={v === c.value} title={c.description} onclick={() => set(c.value)}>{c.label}</button>
          {/each}
        </div>
      {:else}
        <select {id} value={v === null ? "__none" : String(v)} onchange={(e) => set(((e.target as HTMLSelectElement).value === "__none" ? null : opts.find((c) => String(c.value) === (e.target as HTMLSelectElement).value)?.value))}>
          {#each opts as c (String(c.value))}
            <option value={c.value === null ? "__none" : String(c.value)} title={c.description}>{c.label}</option>
          {/each}
        </select>
      {/if}
    {:else if field.kind === "multichoice"}
      <div class="chips">
        {#each field.choices! as c (String(c.value))}
          {@const on = Array.isArray(v) && v.includes(c.value)}
          <button class="chip" class:on aria-pressed={on} title={c.description} onclick={() => toggleChoice(c.value)}>{c.label}</button>
        {/each}
      </div>
    {:else if field.kind === "model"}
      <select {id} value={String(v ?? "")} onchange={(e) => set((e.target as HTMLSelectElement).value)}>
        <option value="">Off (algorithmic only)</option>
        {#each models as m (m.id)}
          <option value={m.id}>{m.name}{m.installed ? "" : " (not installed)"}, {m.license}</option>
        {/each}
        {#if v && !models.some((m) => m.id === v)}<option value={String(v)}>{String(v)}</option>{/if}
      </select>
    {:else if field.kind === "provider"}
      <select {id} value={String(v ?? "")} onchange={(e) => set((e.target as HTMLSelectElement).value)}>
        <option value="">Off (local only)</option>
        {#each app.providers as p (p.id)}
          <option value={p.id}>{p.name}{p.has_key ? "" : " (no key)"}{p.estimated_cost_usd ? `, about $${p.estimated_cost_usd.toFixed(2)} per image` : ""}</option>
        {/each}
      </select>
    {:else if field.kind === "textarea"}
      <textarea {id} rows="3" value={String(v ?? "")} onchange={(e) => set((e.target as HTMLTextAreaElement).value)}></textarea>
    {:else if field.kind === "color"}
      <div class="color">
        <input {id} type="color" value={String(v ?? "#808080")} onchange={(e) => set((e.target as HTMLInputElement).value)} />
        <span class="hex">{String(v ?? "#808080").toLowerCase()}</span>
        <button class="pick" title="Pick a color from the screen (Esc cancels)" aria-label="Pick {field.label} from the screen" onclick={pick}><Icon name="pipette" size={14} /></button>
      </div>
    {:else if field.kind === "json"}
      <textarea
        {id}
        rows="3"
        class:invalid={jsonError}
        bind:value={jsonText}
        onchange={() => {
          try {
            set(JSON.parse(jsonText));
            jsonError = false;
          } catch {
            jsonError = true;
          }
        }}
      ></textarea>
    {:else}
      <input {id} type="text" value={String(v ?? "")} onchange={(e) => set((e.target as HTMLInputElement).value)} />
    {/if}
  </div>
  {#if field.kind === "model" && v && models.find((m) => m.id === v && !m.installed)}
    <p class="note warn">This model isn't installed. <button class="link" onclick={() => app.setWorkspace("models")}>Install it in Models</button>.</p>
  {/if}
</div>

<style>
  .field {
    display: grid;
    grid-template-columns: 104px 1fr;
    align-items: center;
    gap: 2px 10px;
    padding: 4px 0;
  }

  .field.wide {
    grid-template-columns: 1fr;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  label {
    font-size: var(--fs-label);
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    cursor: help;
  }

  .reset {
    border: 0;
    background: none;
    color: var(--accent);
    font-size: 8px;
    padding: 0 2px;
    line-height: 1;
  }

  .control {
    min-width: 0;
    display: flex;
  }

  .control > select,
  .control > input[type="text"],
  .control > textarea {
    width: 100%;
  }

  .slider {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
  }

  input[type="range"] {
    flex: 1;
    min-width: 0;
    appearance: none;
    height: 18px;
    background: transparent;
  }

  input[type="range"]::-webkit-slider-runnable-track {
    height: 3px;
    border-radius: 2px;
    background: linear-gradient(to right, var(--accent) calc(var(--f) * 100%), var(--line-strong) calc(var(--f) * 100%));
  }

  input[type="range"]::-webkit-slider-thumb {
    appearance: none;
    width: 12px;
    height: 12px;
    margin-top: -4.5px;
    border-radius: 50%;
    background: var(--text);
    border: 2px solid var(--panel);
    box-shadow: 0 0 0 1px var(--line-strong);
  }

  input[type="range"]:focus-visible::-webkit-slider-thumb {
    box-shadow: 0 0 0 2px var(--accent);
  }

  .num {
    width: 54px;
    text-align: right;
    padding: 2px 5px;
    font-size: var(--fs-label);
  }

  .num.solo {
    width: 90px;
  }

  .color {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
  }

  .hex {
    flex: 1;
    font-size: var(--fs-label);
    font-family: ui-monospace, monospace;
    color: var(--muted);
  }

  .pick {
    border: 1px solid var(--line);
    background: var(--raised);
    color: var(--muted);
    border-radius: var(--radius-s);
    padding: 2px 4px;
    line-height: 0;
  }

  .pick:hover {
    color: var(--text);
    border-color: var(--line-strong);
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
    transition: transform 140ms var(--ease), background 140ms;
  }

  .switch.on {
    background: var(--accent);
    border-color: var(--accent);
  }

  .switch.on span {
    transform: translateX(13px);
    background: var(--accent-ink);
  }

  .segmented {
    display: flex;
    width: 100%;
    border: 1px solid var(--line);
    border-radius: var(--radius-s);
    overflow: hidden;
  }

  .segmented button {
    flex: 1;
    border: 0;
    background: var(--raised);
    padding: 3px 6px;
    font-size: var(--fs-label);
    color: var(--muted);
  }

  .segmented button + button {
    border-left: 1px solid var(--line);
  }

  .segmented button.on {
    background: var(--accent-soft);
    color: var(--text);
    font-weight: 500;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .chip {
    border: 1px solid var(--line);
    background: var(--raised);
    color: var(--muted);
    border-radius: 11px;
    padding: 1px 9px;
    font-size: var(--fs-label);
  }

  .chip.on {
    border-color: var(--accent);
    color: var(--text);
    background: var(--accent-soft);
  }

  textarea.invalid {
    border-color: var(--danger);
  }

  .note {
    grid-column: 1 / -1;
    margin: 2px 0 0;
    font-size: var(--fs-meta);
  }

  .warn {
    color: var(--warn);
  }

  .link {
    border: 0;
    background: none;
    color: var(--accent);
    padding: 0;
    text-decoration: underline;
    font-size: inherit;
  }
</style>
