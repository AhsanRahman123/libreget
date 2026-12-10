<script lang="ts">
  import { t } from "$lib/i18n";
  import {
    dismissUndoBar,
    getUndoBar,
  } from "$lib/stores/undo-cancel-store.svelte";

  type Props = {
    /** Restore the snapshot's downloads (owner-aware; see undo-cancel.ts). */
    onUndo: () => void | Promise<void>;
  };
  let { onUndo }: Props = $props();

  let bar = $derived(getUndoBar());
</script>

<!-- Round 8 (finding 68): the Undo bar after every cancel, on every
     surface. State lives in undo-cancel-store so a cancel made
     anywhere is undoable everywhere the bar renders. -->
{#if bar}
  <div class="undo-bar" role="status">
    <span class="undo-bar-text">{$t('downloads.cancelled_count', { count: bar.count })}</span>
    <button type="button" class="bulk-btn" onclick={() => void onUndo()}>{$t('downloads.undo')}</button>
    <button type="button" class="undo-bar-close" aria-label={$t('downloads.cancel_all_keep')} onclick={dismissUndoBar}>×</button>
  </div>
{/if}

<style>
  .undo-bar {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-3);
    border-radius: var(--radius-md);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 2px var(--accent, var(--content-border));
  }

  .undo-bar-text {
    font-size: var(--text-sm);
    color: var(--text-dim);
    font-variant-numeric: tabular-nums;
  }

  .undo-bar-close {
    margin-left: auto;
    border: none;
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-md);
    line-height: 1;
    cursor: pointer;
    padding: 0 var(--space-1);
  }

  .bulk-btn {
    height: var(--control-h);
    padding: 0 var(--space-3);
    border: none;
    border-radius: var(--radius-sm);
    background: var(--fill-2);
    color: var(--text);
    font-size: var(--text-sm);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }

  @media (hover: hover) {
    .bulk-btn:hover {
      background: var(--fill-3);
    }
  }
</style>
