<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { t } from "$lib/i18n";
  import { batchSummary, type BatchSummary as Summary } from "$lib/download-format";

  let { id, fileCount, batchCount }: { id: number; fileCount?: number | null; batchCount?: number | null } = $props();

  let summary = $state<Summary | null>(null);

  onMount(async () => {
    // First pass: honest counts from the item payload alone.
    summary = batchSummary({ fileCount, batchCount });
    if (!summary || summary.missing <= 0) return;
    // Second pass: if the item's log identifies the failed/unavailable
    // entries, name them; otherwise the counts version stays.
    try {
      const lines = await invoke<string[]>("get_download_log", { downloadId: id });
      summary = batchSummary({ fileCount, batchCount }, lines);
    } catch {
      // Log unavailable — keep the counts-only summary.
    }
  });
</script>

{#if summary}
  <div class="batch-summary">
    {#if summary.missing > 0}
      <span>{$t('downloads.batch.summary_missing', { downloaded: summary.downloaded, total: summary.total, missing: summary.missing })}</span>
    {:else}
      <span>{$t('downloads.batch.summary', { downloaded: summary.downloaded, total: summary.total })}</span>
    {/if}
    {#if summary.unavailable.length > 0}
      <ul class="batch-unavailable">
        {#each summary.unavailable as entry (entry)}
          <li>{entry}</li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}

<style>
  .batch-summary {
    font-size: var(--text-sm);
    color: var(--text-muted);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .batch-unavailable {
    margin: 0;
    padding-left: 16px;
    color: var(--warning, var(--text-dim));
    font-size: var(--text-xs);
  }
</style>
