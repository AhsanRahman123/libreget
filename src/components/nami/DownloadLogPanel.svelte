<script lang="ts">
  import { onMount } from 'svelte';
  import {
    downloadLogClear,
    downloadLogEntries,
    downloadLogSummary,
    type DownloadLogEntry,
    type DownloadLogSummary,
    type Profile,
  } from '$lib/api/nami';
  import {
    DOWNLOAD_LOG_PAGE_SIZE,
    downloadLogEntryMeta,
    formatLogTime,
    hasMoreLogEntries,
    resolveLogUsername,
    truncateMiddle,
  } from '$lib/nami/download-log';
  import { showToast } from '$lib/stores/toast-store.svelte';
  import { t } from '$lib/i18n';

  interface Props {
    profile: Profile;
    platform: string;
    /** A pull (normal or full check) for this profile is running. */
    busy?: boolean;
    /** Runs the profile pull with fullCheck=true; resolves when it ends. */
    onFullCheck: () => Promise<void>;
    onClose: () => void;
  }

  let { profile, platform, busy = false, onFullCheck, onClose }: Props = $props();

  const username = resolveLogUsername(profile);
  const displayName = profile.username || username || profile.url;

  let summary = $state<DownloadLogSummary | null>(null);
  let entries = $state<DownloadLogEntry[]>([]);
  let lastPageSize = $state(0);
  let loading = $state(true);
  let loadingMore = $state(false);
  let error = $state('');
  let notice = $state('');
  let confirmClear = $state(false);
  let clearing = $state(false);
  let fullChecking = $state(false);

  const hasMore = $derived(
    hasMoreLogEntries(entries.length, summary?.total, lastPageSize),
  );
  const lastChecked = $derived(formatLogTime(summary?.lastCheckedAt));

  function errorMessage(err: unknown, fallback: string): string {
    if (typeof err === 'string' && err.trim()) return err;
    if (err instanceof Error && err.message.trim()) return err.message;
    return fallback;
  }

  async function load() {
    if (!username) {
      loading = false;
      error = $t('nami.log_no_username') as string;
      return;
    }
    loading = true;
    error = '';
    try {
      const [nextSummary, firstPage] = await Promise.all([
        downloadLogSummary(platform, username),
        downloadLogEntries(platform, username, DOWNLOAD_LOG_PAGE_SIZE, 0),
      ]);
      summary = nextSummary;
      entries = firstPage;
      lastPageSize = firstPage.length;
    } catch (err) {
      // Backend errors are shown, never swallowed into an empty log.
      error = `${$t('nami.log_failed')} ${errorMessage(err, '')}`.trim();
      console.error(err);
    } finally {
      loading = false;
    }
  }

  async function loadMore() {
    if (loadingMore || !hasMore) return;
    loadingMore = true;
    error = '';
    try {
      const page = await downloadLogEntries(
        platform,
        username,
        DOWNLOAD_LOG_PAGE_SIZE,
        entries.length,
      );
      entries = [...entries, ...page];
      lastPageSize = page.length;
    } catch (err) {
      error = `${$t('nami.log_failed')} ${errorMessage(err, '')}`.trim();
      console.error(err);
    } finally {
      loadingMore = false;
    }
  }

  async function runFullCheck() {
    if (busy || fullChecking || clearing) return;
    fullChecking = true;
    notice = '';
    try {
      await onFullCheck();
    } finally {
      fullChecking = false;
      // Whatever the pull did, the log is the truth afterwards.
      await load();
    }
  }

  async function clearLog() {
    if (clearing || busy || !summary) return;
    clearing = true;
    error = '';
    try {
      const removed = await downloadLogClear(platform, username);
      confirmClear = false;
      notice = $t('nami.log_cleared', { count: removed, name: displayName }) as string;
      showToast('info', notice);
      await load();
    } catch (err) {
      // Stay on the confirm step so Cancel / retry are both still open.
      error = `${$t('nami.log_clear_failed')} ${errorMessage(err, '')}`.trim();
      showToast('error', error);
      console.error(err);
    } finally {
      clearing = false;
    }
  }

  onMount(load);
</script>

<div class="dl-panel" aria-label={$t('nami.log_title') as string}>
  <div class="dl-head">
    <span class="dl-title">
      <strong>{$t('nami.log_title')}</strong>
      <span class="dl-name" title={displayName}>{displayName}</span>
    </span>
    <button
      type="button"
      class="btn btn-sm btn-ghost"
      onclick={onClose}
      aria-label={$t('nami.log_close') as string}
    >×</button>
  </div>

  <p class="dl-hint">{$t('nami.log_hint')}</p>

  {#if notice}
    <div class="notice notice-success" role="status"><span>{notice}</span></div>
  {/if}

  {#if loading}
    <div class="dl-status" role="status">
      <div class="spinner"></div>
      <span>{$t('nami.log_loading')}</span>
    </div>
  {:else if error && !summary}
    <div class="notice notice-danger" role="alert">
      <span>{error}</span>
      <button type="button" class="btn btn-sm btn-secondary" onclick={load}>
        {$t('nami.log_retry')}
      </button>
    </div>
  {:else if summary}
    <div class="dl-summary" role="status">
      <span class="dl-total">{$t('nami.log_total', { count: summary.total })}</span>
      <span>
        {lastChecked
          ? $t('nami.log_last_checked', { time: lastChecked })
          : $t('nami.log_never_checked')}
      </span>
      {#if summary.lastResult}
        <span class="dl-last-result" title={summary.lastResult}>
          {$t('nami.log_last_result', { result: summary.lastResult })}
        </span>
      {/if}
    </div>

    {#if error}
      <div class="notice notice-danger" role="alert"><span>{error}</span></div>
    {/if}

    {#if entries.length === 0}
      <p class="dl-empty">{$t('nami.log_empty')}</p>
    {:else}
      <ul class="dl-entries">
        {#each entries as entry, index (index)}
          {@const meta = downloadLogEntryMeta(entry)}
          {@const when = formatLogTime(entry.downloadedAt)}
          <li class="dl-entry">
            <span class="dl-entry-main">
              <span class="dl-entry-id" title={entry.mediaId}>{truncateMiddle(entry.mediaId)}</span>
              {#if meta}<span class="dl-entry-meta">{meta}</span>{/if}
            </span>
            {#if when}<span class="dl-entry-when">{when}</span>{/if}
          </li>
        {/each}
      </ul>
      <div class="dl-paging">
        <span class="dl-showing">
          {$t('nami.log_showing', { shown: entries.length, total: summary.total })}
        </span>
        {#if hasMore}
          <button
            type="button"
            class="btn btn-sm btn-secondary"
            onclick={loadMore}
            disabled={loadingMore}
          >
            {loadingMore ? $t('nami.log_loading_more') : $t('nami.log_load_more')}
          </button>
        {/if}
      </div>
    {/if}

    {#if confirmClear}
      <div class="dl-confirm" role="alertdialog" aria-label={$t('nami.log_clear_title') as string}>
        <strong>{$t('nami.log_clear_title')}</strong>
        <p>
          {$t('nami.log_clear_body', { count: summary.total, name: displayName })}
        </p>
        <div class="dl-actions">
          <button
            type="button"
            class="btn btn-sm btn-secondary"
            onclick={() => (confirmClear = false)}
            disabled={clearing || busy}
          >
            {$t('common.cancel')}
          </button>
          <button
            type="button"
            class="btn btn-sm dl-btn-danger"
            onclick={clearLog}
            disabled={clearing || busy}
          >
            {clearing
              ? $t('nami.log_clearing')
              : $t('nami.log_clear_confirm', { count: summary.total })}
          </button>
        </div>
      </div>
    {:else}
      <div class="dl-actions">
        <button
          type="button"
          class="btn btn-sm btn-primary"
          onclick={runFullCheck}
          disabled={busy || fullChecking || clearing}
          title={$t('nami.log_full_check_hint') as string}
        >
          {busy || fullChecking ? $t('nami.log_full_checking') : $t('nami.log_full_check')}
        </button>
        <button
          type="button"
          class="btn btn-sm btn-ghost"
          onclick={() => (confirmClear = true)}
          disabled={busy || fullChecking || summary.total === 0}
        >
          {$t('nami.log_clear')}
        </button>
      </div>
      <p class="dl-hint">{$t('nami.log_full_check_hint')}</p>
    {/if}
  {/if}
</div>

<style>
  .dl-panel {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-4);
    border-top: var(--hairline) solid var(--separator);
    background: var(--fill-2);
    font-size: var(--text-sm);
    min-width: 0;
  }

  .dl-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    min-width: 0;
  }

  .dl-title {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    min-width: 0;
    flex-wrap: wrap;
  }

  .dl-name {
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .dl-hint,
  .dl-empty {
    margin: 0;
    color: var(--text-muted);
    line-height: 1.4;
  }

  .dl-status {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    color: var(--text-muted);
  }

  .dl-summary {
    display: flex;
    gap: var(--space-2) var(--space-4);
    flex-wrap: wrap;
    color: var(--text-muted);
    min-width: 0;
  }

  .dl-total {
    font-weight: 600;
    color: var(--text);
  }

  .dl-last-result {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .dl-entries {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    max-height: 320px;
    overflow-y: auto;
  }

  .dl-entry {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-3);
    flex-wrap: wrap;
    padding: var(--space-1) 0;
    border-bottom: var(--hairline) solid var(--separator);
    min-width: 0;
  }

  .dl-entry:last-child {
    border-bottom: none;
  }

  .dl-entry-main {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
    flex-wrap: wrap;
    min-width: 0;
    flex: 1;
  }

  .dl-entry-id {
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
    max-width: 100%;
  }

  .dl-entry-meta,
  .dl-entry-when {
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .dl-entry-when {
    flex-shrink: 0;
    white-space: nowrap;
  }

  .dl-paging {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    flex-wrap: wrap;
  }

  .dl-showing {
    color: var(--text-muted);
  }

  .dl-actions {
    display: flex;
    gap: var(--space-2);
    flex-wrap: wrap;
  }

  .dl-confirm {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3);
    border: var(--hairline) solid var(--danger);
    border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--danger) 8%, transparent);
  }

  .dl-confirm p {
    margin: 0;
    color: var(--text-muted);
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .dl-btn-danger {
    background: var(--danger);
    color: var(--on-accent);
  }
</style>
