<script lang="ts">
  import { isAndroid } from "$lib/platform";
  import { t } from "$lib/i18n";

  export interface SelectOption {
    value: string;
    label: string;
  }

  interface Props {
    value: string;
    options: SelectOption[];
    ariaLabel?: string;
    className?: string;
    disabled?: boolean;
    onchange?: (value: string) => void;
  }

  let {
    value = $bindable(""),
    options = [],
    ariaLabel = "",
    className = "select",
    disabled = false,
    onchange,
  }: Props = $props();

  const android = isAndroid();
  let open = $state(false);
  let dialogEl = $state<HTMLDialogElement | null>(null);

  let currentLabel = $derived(
    options.find((opt) => opt.value === value)?.label ?? value,
  );

  $effect(() => {
    const el = dialogEl;
    if (!el) return;
    if (open && !el.open) {
      el.showModal();
    } else if (!open && el.open) {
      el.close();
    }
  });

  function choose(next: string) {
    value = next;
    open = false;
    onchange?.(next);
  }
</script>

{#if android}
  <button
    type="button"
    class="mobile-select-trigger {className}"
    {disabled}
    aria-label={ariaLabel || currentLabel}
    aria-haspopup="listbox"
    aria-expanded={open}
    onclick={() => {
      if (!disabled) open = true;
    }}
  >
    <span class="mobile-select-label">{currentLabel}</span>
    <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="m6 9 6 6 6-6" />
    </svg>
  </button>

  {#if open}
    <dialog
      bind:this={dialogEl}
      class="mobile-select-sheet"
      aria-modal="true"
      aria-label={ariaLabel || currentLabel}
      onclick={(e) => {
        if (e.target === dialogEl) open = false;
      }}
      oncancel={(e) => {
        e.preventDefault();
        open = false;
      }}
    >
      <div class="mobile-select-sheet-inner">
        <div class="mobile-select-sheet-head">
          <span class="mobile-select-sheet-title">{ariaLabel || currentLabel}</span>
          <button
            type="button"
            class="mobile-select-close"
            onclick={() => (open = false)}
            aria-label={$t("common.close") as string}
          >
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6 6 18" />
            </svg>
          </button>
        </div>
        <div class="mobile-select-list" role="listbox" aria-label={ariaLabel || currentLabel}>
          {#each options as opt (opt.value)}
            <button
              type="button"
              class="mobile-select-option"
              class:selected={opt.value === value}
              role="option"
              aria-selected={opt.value === value}
              onclick={() => choose(opt.value)}
            >
              <span>{opt.label}</span>
              {#if opt.value === value}
                <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M5 12l5 5L20 7" />
                </svg>
              {/if}
            </button>
          {/each}
        </div>
      </div>
    </dialog>
  {/if}
{:else}
  <select
    class={className}
    {value}
    {disabled}
    aria-label={ariaLabel || undefined}
    onchange={(e) => {
      const next = (e.currentTarget as HTMLSelectElement).value;
      value = next;
      onchange?.(next);
    }}
  >
    {#each options as opt (opt.value)}
      <option value={opt.value}>{opt.label}</option>
    {/each}
  </select>
{/if}

<style>
  .mobile-select-trigger {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    min-height: 44px;
    padding: 0 var(--space-3);
    border-radius: var(--radius-md);
    background: var(--control-bg);
    color: var(--text);
    border: none;
    box-shadow: inset 0 0 0 var(--hairline) var(--input-border);
    font: inherit;
    font-size: var(--text-base);
    font-weight: 500;
    cursor: pointer;
    text-align: left;
    max-width: 100%;
  }

  .mobile-select-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mobile-select-sheet {
    border: none;
    background: var(--popup-bg);
    color: var(--text);
    padding: 0;
  }

  .mobile-select-sheet::backdrop {
    background: var(--dialog-backdrop);
  }

  .mobile-select-sheet-inner {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-4);
  }

  .mobile-select-sheet-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .mobile-select-sheet-title {
    font-family: var(--font-display);
    font-size: var(--text-md);
    font-weight: 700;
    color: var(--text);
  }

  .mobile-select-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    border: none;
    border-radius: var(--radius-full);
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
  }

  .mobile-select-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 55dvh;
    overflow-y: auto;
  }

  .mobile-select-option {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    width: 100%;
    min-height: 48px;
    padding: 0 var(--space-3);
    border: none;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: var(--text-md);
    text-align: left;
    cursor: pointer;
  }

  .mobile-select-option:active {
    background: var(--fill-2);
  }

  .mobile-select-option.selected {
    background: var(--accent-soft);
    color: var(--accent-hi);
    font-weight: 600;
  }
</style>
