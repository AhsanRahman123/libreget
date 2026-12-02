<script lang="ts">
  import { t } from "$lib/i18n";
  import {
    getPendingConfirm,
    resolvePendingConfirm,
  } from "$lib/stores/confirm-store.svelte";

  let current = $derived(getPendingConfirm());
  let dialogEl = $state<HTMLDialogElement | null>(null);

  $effect(() => {
    const el = dialogEl;
    if (!el) return;
    if (current && !el.open) {
      el.showModal();
    } else if (!current && el.open) {
      el.close();
    }
  });
</script>

{#if current}
  <dialog
    bind:this={dialogEl}
    class="app-confirm-dialog"
    aria-modal="true"
    aria-labelledby="app-confirm-message"
    onclick={(e) => {
      if (e.target === dialogEl) resolvePendingConfirm(false);
    }}
    oncancel={(e) => {
      e.preventDefault();
      resolvePendingConfirm(false);
    }}
  >
    <div class="app-confirm-body">
      <div class="sheet-handle" aria-hidden="true"></div>
      <p id="app-confirm-message" class="app-confirm-message">{current.message}</p>
      <div class="app-confirm-actions">
        <button
          type="button"
          class="btn btn-secondary"
          onclick={() => resolvePendingConfirm(false)}
        >
          {current.cancelLabel ?? $t("common.cancel")}
        </button>
        <button
          type="button"
          class={current.destructive ? "btn btn-destructive" : "btn btn-primary"}
          onclick={() => resolvePendingConfirm(true)}
        >
          {current.confirmLabel ?? $t("common.clear")}
        </button>
      </div>
    </div>
  </dialog>
{/if}

<style>
  .app-confirm-dialog {
    border: none;
    border-radius: var(--radius-xl);
    background: var(--popup-bg);
    color: var(--text);
    padding: 0;
    width: min(420px, 92vw);
    box-shadow: var(--elev-3);
  }

  .app-confirm-dialog::backdrop {
    background: var(--dialog-backdrop);
  }

  .app-confirm-body {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    padding: var(--space-4);
  }

  .sheet-handle {
    display: none;
  }

  :global([data-shell="android"]) .sheet-handle,
  :global([data-platform="android"]) .sheet-handle {
    display: block;
    width: 36px;
    height: 4px;
    border-radius: var(--radius-full);
    background: var(--fill-4);
    margin: 0 auto;
  }

  .app-confirm-message {
    margin: 0;
    font-size: var(--text-md);
    line-height: var(--leading-base);
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .app-confirm-actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }

  :global([data-shell="android"]) .app-confirm-actions,
  :global([data-platform="android"]) .app-confirm-actions {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--space-3);
  }
</style>
