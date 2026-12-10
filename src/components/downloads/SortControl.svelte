<script lang="ts" generics="Mode extends string">
  import { t } from "$lib/i18n";
  import type { SortDirection } from "$lib/download-sort";

  /**
   * Two-way sort control (round 8, finding 66): every sort key works
   * ascending AND descending. Clicking the active key flips its
   * direction; clicking another key switches to it. The active key
   * carries a direction arrow, so the current order is always named.
   * Used by Downloads, Downloads History and Nami History — one
   * consistent control everywhere (Pranto's round-3 scope).
   */
  type Props = {
    label: string;
    options: { value: Mode; label: string }[];
    value: Mode;
    direction: SortDirection;
    onSelect: (mode: Mode) => void;
  };
  let { label, options, value, direction, onSelect }: Props = $props();
</script>

<div class="sort-control" role="group" aria-label={label}>
  <span class="sort-control-label">{label}</span>
  <div class="sort-options">
    {#each options as option (option.value)}
      {@const active = option.value === value}
      <button
        type="button"
        class="sort-option"
        class:active
        aria-pressed={active}
        title={active
          ? `${option.label} — ${direction === "asc" ? $t('downloads.sort_ascending') : $t('downloads.sort_descending')}. ${$t('downloads.sort_flip_hint')}`
          : option.label}
        onclick={() => onSelect(option.value)}
      >
        <span class="sort-option-label">{option.label}</span>
        {#if active}
          <span class="sort-direction" aria-hidden="true">{direction === "asc" ? "↑" : "↓"}</span>
        {/if}
      </button>
    {/each}
  </div>
</div>

<style>
  .sort-control {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    min-width: 0;
  }

  .sort-control-label {
    font-size: var(--text-sm);
    color: var(--text-dim);
  }

  .sort-options {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .sort-option {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: var(--control-h);
    padding: 0 var(--space-2);
    border: none;
    border-radius: var(--radius-sm);
    background: var(--fill-1);
    color: var(--text-dim);
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }

  @media (hover: hover) {
    .sort-option:hover {
      background: var(--fill-2);
      color: var(--text);
    }
  }

  .sort-option.active {
    background: var(--accent-soft);
    color: var(--accent-hi);
    box-shadow: inset 0 0 0 1px var(--accent, var(--content-border));
  }

  .sort-direction {
    font-variant-numeric: tabular-nums;
  }
</style>
