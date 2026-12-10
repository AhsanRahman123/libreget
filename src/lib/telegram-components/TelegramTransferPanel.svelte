<script lang="ts">
  import { t } from "$lib/i18n";
  import {
    groupTelegramTransfers,
    type TelegramTransfer,
    type TelegramTransferCounts,
    type TelegramTransferGroup,
  } from "$lib/stores/telegram-transfers.svelte";

  let {
    open = $bindable(false),
    items,
    counts,
    onClearHistory,
    onPause,
    onResume,
    onPauseAll,
    onResumeAll,
    onCancelAll,
  } = $props<{
    open: boolean;
    /** ONE per-file model from the transfers store (pending + history). */
    items: TelegramTransfer[];
    counts: TelegramTransferCounts;
    onClearHistory?: () => void;
    onPause?: (item: TelegramTransfer) => void;
    onResume?: (item: TelegramTransfer) => void;
    onPauseAll?: () => void;
    onResumeAll?: () => void;
    onCancelAll?: () => void;
  }>();

  // Sections are slices of the same store list the header counts come
  // from, so the panel can never disagree with the badge or the page.
  let inProgress = $derived(
    items.filter((i: TelegramTransfer) => i.status === "active" || i.status === "paused"),
  );
  let queued = $derived(items.filter((i: TelegramTransfer) => i.status === "queued"));
  let historyItems = $derived(
    items.filter(
      (i: TelegramTransfer) =>
        i.status === "done" || i.status === "error" || i.status === "cancelled",
    ),
  );

  let inProgressGroups = $derived(groupTelegramTransfers(inProgress));
  let queuedGroups = $derived(groupTelegramTransfers(queued));
  let historyGroups = $derived(groupTelegramTransfers(historyItems));

  function fmtSpeed(bps: number | undefined): string {
    if (!bps || bps <= 0) return "";
    if (bps < 1024) return `${bps.toFixed(0)} B/s`;
    if (bps < 1024 * 1024) return `${(bps / 1024).toFixed(1)} KB/s`;
    return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
  }

  function close() {
    open = false;
  }

  function fmtSize(n: number | undefined): string {
    if (!n) return "—";
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
    if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
    return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function fmtTime(ts: number | undefined): string {
    if (!ts) return "";
    const d = new Date(ts);
    return d.toLocaleString();
  }

  function batchSummary(group: TelegramTransferGroup): string {
    const done = group.items.filter((i) => i.status === "done").length;
    const failed = group.items.filter((i) => i.status === "error").length;
    const cancelled = group.items.filter((i) => i.status === "cancelled").length;
    const parts = [`${done}/${group.items.length}`];
    if (failed > 0) parts.push(`${failed} ✕`);
    if (cancelled > 0) parts.push(`${cancelled} ⊘`);
    return parts.join(" · ");
  }

  function statusLabel(item: TelegramTransfer): string {
    switch (item.status) {
      case "queued":
        return $t("downloads.status.queued");
      case "paused":
        return $t("downloads.status.paused");
      case "done":
        return $t("telegram.transfers.status_done");
      case "error":
        return $t("telegram.transfers.status_error");
      case "cancelled":
        return $t("downloads.status.cancelled");
      default:
        return "";
    }
  }
</script>

{#snippet transferRow(item: TelegramTransfer, inBatch: boolean)}
  <li class="transfer-item" class:in-batch={inBatch}>
    <div class="transfer-info">
      <span class="transfer-name">{item.fileName}</span>
      <span class="transfer-meta">
        {#if item.status === "active"}
          {fmtSize(item.sizeBytes)} · {Math.round(item.percent)}%
          {#if fmtSpeed(item.speed)}· {fmtSpeed(item.speed)}{/if}
        {:else if item.status === "done" || item.status === "error" || item.status === "cancelled"}
          {statusLabel(item)} · {fmtSize(item.sizeBytes)}
          {#if item.completedAt}· {fmtTime(item.completedAt)}{/if}
        {:else}
          {statusLabel(item)} · {fmtSize(item.sizeBytes)}
          {#if item.percent > 0}· {Math.round(item.percent)}%{/if}
        {/if}
        {#if !inBatch && item.chatTitle}· {item.chatTitle}{/if}
      </span>
      {#if item.error}<span class="transfer-error">{item.error}</span>{/if}
    </div>
    {#if item.status === "active" || item.status === "queued"}
      {#if onPause}
        <button type="button" class="row-btn" onclick={() => onPause(item)}>{$t("downloads.pause")}</button>
      {/if}
    {:else if item.status === "paused"}
      {#if onResume}
        <button type="button" class="row-btn" onclick={() => onResume(item)}>{$t("downloads.resume")}</button>
      {/if}
    {/if}
    {#if item.status === "active" || item.status === "paused"}
      <div class="progress-outer">
        <div class="progress-inner" style:width="{Math.max(2, Math.min(100, item.percent))}%"></div>
      </div>
    {/if}
  </li>
{/snippet}

{#snippet groupList(groups: TelegramTransferGroup[])}
  <ul class="transfer-list">
    {#each groups as group (group.key)}
      {#if group.batchId !== undefined}
        <li class="batch-card">
          <div class="batch-head">
            <span class="batch-title">{group.chatTitle ?? $t("telegram.transfers.title")}</span>
            <span class="batch-summary">{batchSummary(group)}</span>
          </div>
          <ul class="transfer-list batch-files">
            {#each group.items as item (item.key)}
              {@render transferRow(item, true)}
            {/each}
          </ul>
        </li>
      {:else}
        {@render transferRow(group.items[0], false)}
      {/if}
    {/each}
  </ul>
{/snippet}

{#if open}
  <div
    class="overlay"
    role="presentation"
    onclick={(e) => { if (e.target === e.currentTarget) close(); }}
    onkeydown={(e) => { if (e.key === "Escape") close(); }}
  >
    <aside class="drawer" role="dialog" aria-modal="true" aria-label={$t("telegram.transfers.title")}>
      <header class="drawer-header">
        <div>
          <h2>{$t("telegram.transfers.title")}</h2>
          <p class="subtitle">{$t("telegram.transfers.subtitle", { active: counts.pending, history: counts.completed + counts.failed + counts.cancelled })}</p>
        </div>
        <button type="button" class="icon-btn" onclick={close} aria-label={$t("common.close")}>
          <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M18 6L6 18" />
            <path d="M6 6l12 12" />
          </svg>
        </button>
      </header>

      {#if counts.pending > 0 && (onPauseAll || onResumeAll || onCancelAll)}
        <div class="bulk-actions">
          {#if onPauseAll && counts.active + counts.queued > 0}
            <button type="button" class="ghost-btn" onclick={onPauseAll}>{$t("downloads.pause_all")}</button>
          {/if}
          {#if onResumeAll && counts.paused > 0}
            <button type="button" class="ghost-btn" onclick={onResumeAll}>{$t("downloads.resume_all")}</button>
          {/if}
          {#if onCancelAll && counts.active + counts.queued > 0}
            <button type="button" class="ghost-btn" onclick={onCancelAll}>{$t("downloads.cancel_all")}</button>
          {/if}
        </div>
      {/if}

      <div class="drawer-body">
        <section>
          <span class="section-label">{$t("telegram.transfers.in_progress")}</span>
          {#if inProgress.length === 0}
            <p class="empty-text">{$t("telegram.transfers.no_active")}</p>
          {:else}
            {@render groupList(inProgressGroups)}
          {/if}
        </section>

        <section>
          <span class="section-label">{$t("downloads.status.queued")} · {counts.queued}</span>
          {#if queued.length === 0}
            <p class="empty-text">{$t("telegram.transfers.no_active")}</p>
          {:else}
            {@render groupList(queuedGroups)}
          {/if}
        </section>

        <section>
          <div class="section-row">
            <span class="section-label">{$t("telegram.transfers.history")}</span>
            {#if historyItems.length > 0 && onClearHistory}
              <button type="button" class="ghost-btn" onclick={onClearHistory}>{$t("telegram.transfers.clear_history")}</button>
            {/if}
          </div>
          {#if historyItems.length === 0}
            <p class="empty-text">{$t("telegram.transfers.no_history")}</p>
          {:else}
            {@render groupList(historyGroups)}
          {/if}
        </section>
      </div>
    </aside>
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    background: rgba(0, 0, 0, 0.5);
    z-index: 100;
    display: flex;
    justify-content: flex-end;
    animation: fade-in 150ms ease;
  }

  .drawer {
    width: min(440px, 100vw);
    height: 100%;
    background: var(--surface, var(--button));
    display: flex;
    flex-direction: column;
    animation: slide-in 200ms cubic-bezier(0.22, 1, 0.36, 1);
    box-shadow: -2px 0 12px rgba(0, 0, 0, 0.2);
  }

  @keyframes fade-in {
    from { opacity: 0; }
    to { opacity: 1; }
  }

  @keyframes slide-in {
    from { transform: translateX(20px); opacity: 0; }
    to { transform: translateX(0); opacity: 1; }
  }

  .drawer-header {
    display: flex;
    align-items: flex-start;
    gap: var(--padding);
    padding: var(--padding);
    border-bottom: none;
  }

  .drawer-header > div {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .drawer-header h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
    color: var(--secondary);
  }

  .subtitle {
    margin: 0;
    font-size: 11.5px;
    color: var(--gray);
  }

  .icon-btn {
    background: transparent;
    border: none;
    color: var(--gray);
    cursor: pointer;
    padding: 6px;
    border-radius: var(--border-radius);
  }

  .icon-btn:hover {
    background: var(--button-elevated);
    color: var(--secondary);
  }

  .bulk-actions {
    display: flex;
    gap: 6px;
    padding: 0 var(--padding) var(--padding);
  }

  .drawer-body {
    flex: 1;
    overflow-y: auto;
    padding: var(--padding);
    display: flex;
    flex-direction: column;
    gap: calc(var(--padding) * 1.5);
  }

  .section-label {
    font-size: 11px;
    font-weight: 600;
    color: var(--gray);
    text-transform: uppercase;
    letter-spacing: 0.5px;
  }

  .section-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 6px;
  }

  .ghost-btn {
    background: transparent;
    border: none;
    color: var(--gray);
    font-family: inherit;
    font-size: 11px;
    padding: 3px 10px;
    border-radius: var(--border-radius);
    cursor: pointer;
  }

  .ghost-btn:hover {
    color: var(--secondary);
    background: var(--button-elevated);
  }

  .empty-text {
    margin: 8px 0 0;
    font-size: 12px;
    color: var(--gray);
    text-align: center;
    padding: var(--padding) 0;
  }

  .transfer-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .transfer-item {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    background: var(--button);
    border-radius: var(--border-radius);
  }

  .transfer-item.in-batch {
    background: var(--button-elevated);
  }

  .batch-card {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    background: var(--button);
    border-radius: var(--border-radius);
  }

  .batch-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 8px;
  }

  .batch-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .batch-summary {
    font-size: 11px;
    color: var(--gray);
    white-space: nowrap;
  }

  .batch-files {
    gap: 4px;
  }

  .transfer-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .transfer-name {
    font-size: 13px;
    font-weight: 500;
    color: var(--secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .transfer-meta {
    font-size: 11px;
    color: var(--gray);
  }

  .transfer-error {
    font-size: 11px;
    color: var(--red);
    margin-top: 2px;
    word-break: break-word;
  }

  .row-btn {
    align-self: flex-start;
    background: var(--button-elevated);
    border: none;
    color: var(--secondary);
    font-family: inherit;
    font-size: 11px;
    padding: 3px 10px;
    border-radius: var(--border-radius);
    cursor: pointer;
  }

  .row-btn:hover {
    color: var(--blue);
  }

  .progress-outer {
    width: 100%;
    height: 4px;
    background: var(--button-elevated);
    border-radius: 2px;
    overflow: hidden;
  }

  .progress-inner {
    height: 100%;
    background: var(--blue);
    border-radius: 2px;
    transition: width 200ms;
  }
</style>
