<script lang="ts">
  import { onMount } from 'svelte';
  import {
    loadProfiles,
    saveProfile,
    deleteProfile,
    pullCreator,
    pullAllCreators,
    generateDownloadId,
    listenToDownloadProgress,
    listenToPullBatchProgress,
    type Profile,
    type PullResult,
    type PullBatchSummary,
    type PullBatchProgress,
  } from '$lib/api/nami';
  import {
    anyStageAdvisesWait,
    isPartialResult,
    partialReasonMessage,
    stageStatusLabel,
  } from '$lib/nami/guidance';
  import { showToast } from '$lib/stores/toast-store.svelte';
  import {
    markGenericComplete,
    registerGenericDownload,
    setGenericStatus,
    upsertGenericProgress,
  } from '$lib/stores/download-store.svelte';
  import { t } from '$lib/i18n';
  import {
    deriveNamiProgress,
    type NamiProgressPayload,
    type NamiPullInfo,
  } from '$lib/download-progress';
  import { getCachedCreator, resolveCreatorMetadata } from '$lib/nami/metadata';
  import { parseProfileUrl } from '$lib/utils/nami_parser';

  interface Props {
    onSelectProfileForDownload?: (url: string) => void;
  }

  let { onSelectProfileForDownload }: Props = $props();

  const platforms = [
    { key: 'instagram', label: 'Instagram' },
    { key: 'tiktok', label: 'TikTok' },
    { key: 'facebook', label: 'Facebook' },
    { key: 'x', label: 'X' },
  ];

  let activePlatform = $state('instagram');
  let profiles = $state<Profile[]>([]);
  let newUrl = $state('');
  let loading = $state(false);
  let error = $state('');
  let syncingProfileUrl = $state<string | null>(null);
  let syncingAll = $state(false);
  let syncFeedback = $state<string | null>(null);
  /** Last pull result per profile URL, kept so partial pulls can show the
   *  guided second-run panel (per-stage outcomes + resume). */
  let lastPullResults = $state<Record<string, PullResult>>({});
  let batchSummary = $state<PullBatchSummary | null>(null);
  let batchProgress = $state<PullBatchProgress | null>(null);

  interface LivePull {
    stage: string | null;
    stageIndex: number | null;
    stageTotal: number | null;
    filesDownloaded: number;
    hasFiles: boolean;
    message: string;
    postsChecked: number;
    postsTotal: number | null;
    currentFile: string | null;
    skipped: number;
    failed: number;
  }

  /** Live progress per profile URL, fed only by real progress events —
   *  fields stay empty until an event actually carries them. */
  let livePulls = $state<Record<string, LivePull>>({});
  let profileAvatars = $state<Record<string, string>>({});
  let failedAvatars = $state<Record<string, boolean>>({});

  let requestId = 0;

  function warmProfilesAvatars(list: Profile[]) {
    list.forEach(async (profile) => {
      const target = profile.username || profile.url;
      const cached = getCachedCreator(profile.platform || activePlatform, target);
      if (cached?.avatar) {
        profileAvatars[profile.url] = cached.avatar;
      } else {
        const parsed = parseProfileUrl(profile.url);
        if (parsed.platform !== 'unknown' && parsed.cleanUrl) {
          try {
            const meta = await resolveCreatorMetadata(parsed);
            if (meta?.avatar) {
              profileAvatars[profile.url] = meta.avatar;
            }
          } catch {}
        }
      }
    });
  }

  async function loadPlatformProfiles(targetPlatform = activePlatform) {
    const thisRequest = ++requestId;
    loading = true;
    error = '';
    try {
      const result = await loadProfiles(targetPlatform);
      if (thisRequest !== requestId) return;
      profiles = result;
      warmProfilesAvatars(result);
    } catch (err) {
      if (thisRequest !== requestId) return;
      error = $t('nami.failed_to_load_profiles') as string;
      console.error(err);
    } finally {
      if (thisRequest === requestId) {
        loading = false;
      }
    }
  }

  function errorMessage(err: unknown, fallback: string): string {
    if (typeof err === 'string') return err;
    if (err instanceof Error) return err.message;
    return fallback;
  }

  async function addProfile() {
    const trimmedUrl = newUrl.trim();
    if (!trimmedUrl) {
      error = $t('nami.enter_url_or_username') as string;
      return;
    }
    error = '';
    try {
      await saveProfile(activePlatform, trimmedUrl);
      newUrl = '';
      showToast('success', 'Profile added successfully');
      await loadPlatformProfiles();
    } catch (err) {
      error = errorMessage(err, $t('nami.failed_to_add_profile') as string);
      showToast('error', error);
      console.error(err);
    }
  }

  async function removeProfile(url: string) {
    try {
      await deleteProfile(activePlatform, url);
      showToast('info', 'Profile deleted');
      await loadPlatformProfiles();
    } catch (err) {
      error = errorMessage(err, $t('nami.failed_to_delete_profile') as string);
      showToast('error', error);
      console.error('Failed to delete profile:', err);
    }
  }

  function formatSynced(timestamp?: number | null): string {
    if (!timestamp) return 'Never downloaded';
    const d = new Date(timestamp * 1000);
    return `Downloaded ${d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}`;
  }

  /**
   * Round 7: a profile pull is a citizen of Downloads, like every
   * other download — visible while checking/downloading with real
   * counts, landing in Completed/Failed when it ends. Previously
   * pulls existed only as a blank status line on this page.
   */
  function startPullCitizen(profile: Profile, downloadId: string) {
    const qId = Date.now() + Math.floor(Math.random() * 100000);
    const title = `${profile.username || profile.url} — ${activePlatform} profile`;
    registerGenericDownload(qId, title, activePlatform, null, profile.username ?? null, 'image', false, {
      status: 'downloading',
      externalKey: downloadId,
      namiPull: true,
    });
    let info: NamiPullInfo | null = null;
    return {
      qId,
      onProgress(p: NamiProgressPayload) {
        // Round 8 honest progress: percent only with a true total;
        // otherwise null + counts. (The old files/posts-checked
        // formula mixed units, pinned at 99, walked backwards.)
        const derived = deriveNamiProgress(info, p);
        info = derived.info;
        upsertGenericProgress(
          qId,
          title,
          activePlatform,
          derived.percent,
          0,
          0,
          null,
          derived.info.stage || 'checking',
          null,
          { fileCount: derived.info.filesLanded, nami: derived.info, namiPull: true },
        );
      },
      finish(success: boolean, message: string, files: number) {
        const finalInfo = deriveNamiProgress(info, {
          files_landed: files,
          stage: 'finishing',
        }, { finished: true }).info;
        info = finalInfo;
        if (success) {
          markGenericComplete(qId, true, undefined, undefined, files, null, finalInfo);
        } else if (message.toLowerCase().includes('cancelled')) {
          markGenericComplete(qId, false, message, undefined, files, null, finalInfo);
          setGenericStatus(qId, 'cancelled');
        } else {
          markGenericComplete(qId, false, message.split('\n')[0], undefined, files, null, finalInfo);
        }
      },
    };
  }

  async function handlePull(profile: Profile) {
    syncingProfileUrl = profile.url;
    syncFeedback = null;
    error = '';
    const downloadId = generateDownloadId();
    const citizen = startPullCitizen(profile, downloadId);
    livePulls[profile.url] = {
      stage: null,
      stageIndex: null,
      stageTotal: null,
      filesDownloaded: 0,
      hasFiles: false,
      message: '',
      postsChecked: 0,
      postsTotal: null,
      currentFile: null,
      skipped: 0,
      failed: 0,
    };
    let unlisten: (() => void) | undefined;
    try {
      unlisten = await listenToDownloadProgress(downloadId, (p) => {
        citizen.onProgress(p);
        const cur = livePulls[profile.url];
        if (!cur) return;
        livePulls[profile.url] = {
          stage: p.stage ?? cur.stage,
          stageIndex: typeof p.stage_index === 'number' ? p.stage_index : cur.stageIndex,
          stageTotal: typeof p.stage_total === 'number' ? p.stage_total : cur.stageTotal,
          filesDownloaded:
            typeof p.files_downloaded === 'number' ? p.files_downloaded : cur.filesDownloaded,
          hasFiles: typeof p.files_downloaded === 'number' ? true : cur.hasFiles,
          message: p.message || cur.message,
          postsChecked:
            typeof p.posts_checked === 'number' && p.posts_checked > 0
              ? p.posts_checked
              : cur.postsChecked,
          postsTotal: typeof p.posts_total === 'number' ? p.posts_total : cur.postsTotal,
          currentFile: p.current_file ?? cur.currentFile,
          skipped:
            typeof (p.files_skipped ?? p.skipped_count) === 'number'
              ? (p.files_skipped ?? p.skipped_count)!
              : cur.skipped,
          failed:
            typeof (p.files_failed ?? p.failed_count) === 'number'
              ? (p.files_failed ?? p.failed_count)!
              : cur.failed,
        };
      });
    } catch {
      // Live progress is best-effort; the pull itself still runs.
    }
    try {
      const res = await pullCreator(profile.url, activePlatform, 'all', undefined, downloadId);
      citizen.finish(res.success, res.message || '', res.files_downloaded);
      if (isPartialResult(res)) {
        // Partial pulls report success=false on the backend; the guidance
        // panel (not a plain error) is the right surface for them.
        lastPullResults[profile.url] = res;
        syncFeedback = `Downloaded ${res.files_downloaded} new files from ${profile.username || profile.url} — some stages finished only partly, see below`;
        showToast('info', syncFeedback);
        await loadPlatformProfiles();
      } else if (res.success) {
        delete lastPullResults[profile.url];
        syncFeedback = `Downloaded ${res.files_downloaded} new files from ${profile.username || profile.url}`;
        showToast('success', syncFeedback);
        await loadPlatformProfiles();
      } else {
        if (res.stages && res.stages.length > 0) lastPullResults[profile.url] = res;
        error = res.message || 'Download failed';
        showToast('error', error);
      }
    } catch (err) {
      citizen.finish(false, errorMessage(err, 'Failed to download profile'), 0);
      error = errorMessage(err, 'Failed to download profile');
      showToast('error', error);
    } finally {
      try {
        unlisten?.();
      } catch {}
      delete livePulls[profile.url];
      syncingProfileUrl = null;
    }
  }

  async function handlePullAll() {
    if (profiles.length === 0 || syncingAll) return;
    syncingAll = true;
    syncFeedback = null;
    error = '';
    batchSummary = null;
    batchProgress = null;
    let unlisten: (() => void) | undefined;
    // Round 7: each profile in the batch gets its own Downloads card
    // with live counts, finished when that profile finishes.
    const citizens = new Map<string, { citizen: ReturnType<typeof startPullCitizen>; unlisten?: () => void }>();
    try {
      unlisten = await listenToPullBatchProgress(async (p) => {
        batchProgress = p;
        if (!p.download_id) return;
        if (p.status === 'syncing' && !citizens.has(p.download_id)) {
          const prof = profiles.find((pr) => pr.url === p.profile_url) ?? {
            url: p.profile_url,
            platform: p.platform,
            username: p.username ?? undefined,
            added_at: 0,
          };
          const citizen = startPullCitizen(prof, p.download_id);
          const entry: { citizen: typeof citizen; unlisten?: () => void } = { citizen };
          citizens.set(p.download_id, entry);
          try {
            entry.unlisten = await listenToDownloadProgress(p.download_id, (prog) =>
              citizen.onProgress(prog),
            );
          } catch {}
        } else if (p.status !== 'syncing') {
          const entry = citizens.get(p.download_id);
          if (entry) {
            entry.citizen.finish(
              p.status === 'done',
              p.status === 'partial'
                ? 'Some stages finished only partly'
                : p.status === 'done'
                  ? ''
                  : 'Download failed',
              p.profile_files_downloaded ?? 0,
            );
            try {
              entry.unlisten?.();
            } catch {}
            citizens.delete(p.download_id);
          }
        }
      });
    } catch {
      // Batch progress events are best-effort.
    }
    try {
      const summary = await pullAllCreators(activePlatform);
      batchSummary = summary;
      for (const res of summary.results) {
        if (isPartialResult(res)) lastPullResults[res.profile_url] = res;
      }
      syncFeedback = `Batch download complete: ${summary.total_downloaded} files downloaded across ${summary.succeeded} creators`;
      showToast('success', syncFeedback);
      await loadPlatformProfiles();
    } catch (err) {
      error = errorMessage(err, 'Failed to download all creators');
      showToast('error', error);
    } finally {
      try {
        unlisten?.();
      } catch {}
      batchProgress = null;
      syncingAll = false;
    }
  }

  function profileForResult(res: PullResult): Profile {
    return (
      profiles.find((p) => p.url === res.profile_url) ?? {
        url: res.profile_url,
        platform: res.platform,
        username: res.username ?? undefined,
        added_at: 0,
      }
    );
  }

  function switchPlatform(p: string) {
    activePlatform = p;
    loadPlatformProfiles(p);
  }

  onMount(() => {
    loadPlatformProfiles(activePlatform);
  });
</script>

<div class="pm-page">
  <!-- Platform Selector -->
  <div class="segmented segmented-lg" role="tablist">
    {#each platforms as platform (platform.key)}
      <button
        type="button"
        role="tab"
        aria-selected={activePlatform === platform.key}
        class="segmented-btn"
        class:active={activePlatform === platform.key}
        onclick={() => switchPlatform(platform.key)}
      >
        {platform.label}
      </button>
    {/each}
  </div>

  <!-- Add Profile Row -->
  <div class="surface-card pm-add-card">
    <input
      class="input input-lg"
      type="text"
      bind:value={newUrl}
      placeholder="Add creator profile URL or @username..."
      onkeydown={(e) => e.key === 'Enter' && addProfile()}
      autocomplete="off"
      spellcheck="false"
    />
    <button
      type="button"
      class="btn btn-lg btn-primary"
      onclick={addProfile}
      disabled={!newUrl.trim() || loading}
    >
      Add Profile
    </button>
  </div>

  <!-- Sync Feedback or Alert -->
  {#if error}
    <div class="notice notice-danger" role="alert">
      <span>{error}</span>
    </div>
  {/if}

  {#if syncFeedback}
    <div class="notice notice-success" role="status">
      <span>{syncFeedback}</span>
      <button type="button" class="btn btn-sm btn-ghost" onclick={() => (syncFeedback = null)}>×</button>
    </div>
  {/if}

  {#if syncingAll && batchProgress}
    <div class="notice notice-info" role="status">
      <span>
        {$t('nami.batch_progress', {
            index: batchProgress.current_index,
            total: batchProgress.total,
            name: batchProgress.username || batchProgress.profile_url,
            count: batchProgress.files_downloaded,
        })}
      </span>
    </div>
  {/if}

  {#if batchSummary && (batchSummary.partial_count ?? 0) > 0}
    <div class="notice notice-info pm-batch-partial" role="status">
      <span>
        {$t('nami.batch_partial', {
          partial: batchSummary.partial_count ?? 0, total: batchSummary.total,
        })}
      </span>
      <span class="pm-batch-partial-actions">
        {#each batchSummary.results.filter((r) => isPartialResult(r)) as res (res.profile_url)}
          <button
            type="button"
            class="btn btn-sm btn-primary"
            onclick={() => handlePull(profileForResult(res))}
            disabled={syncingProfileUrl === res.profile_url}
          >
            {$t('nami.resume_continue')}: {res.username || res.profile_url}
          </button>
        {/each}
        <button type="button" class="btn btn-sm btn-ghost" onclick={() => (batchSummary = null)}>×</button>
      </span>
    </div>
  {/if}

  <!-- Header Bar -->
  <div class="pm-section-head">
    <div class="pm-count-badge">
      <span class="section-header-title">{activePlatform.toUpperCase()} PROFILES</span>
      <span class="badge badge-neutral">{profiles.length}</span>
    </div>

    <button
      type="button"
      class="btn btn-sm btn-secondary"
      onclick={handlePullAll}
      disabled={profiles.length === 0 || syncingAll}
    >
      <svg
        viewBox="0 0 16 16"
        width="13"
        height="13"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linecap="round"
        stroke-linejoin="round"
        class:spin={syncingAll}
      >
        <path d="M8 1.5v8.5M4.5 6.5l3.5 3.5 3.5-3.5M2 13.5h12" />
      </svg>
      <span>{syncingAll ? 'Downloading...' : 'Download All'}</span>
    </button>
  </div>

  <!-- Profiles List -->
  {#if loading}
    <div class="empty-state">
      <div class="spinner"></div>
      <p class="empty-state-hint">Loading profiles...</p>
    </div>
  {:else if profiles.length === 0}
    <div class="empty-state surface-card">
      <p class="empty-state-title">No profiles added for {activePlatform}</p>
      <p class="empty-state-hint">Paste a username or profile URL above to track and download creator media.</p>
    </div>
  {:else}
    <div class="surface-card">
      {#each profiles as profile (profile.url)}
        {@const avatarSrc = profileAvatars[profile.url] || getCachedCreator(profile.platform || activePlatform, profile.username || profile.url)?.avatar}
        <div
          class="list-row interactive"
          role="button"
          tabindex="0"
          onclick={() => onSelectProfileForDownload?.(profile.url)}
          onkeydown={(e) => {
            if (e.key === 'Enter') onSelectProfileForDownload?.(profile.url);
          }}
        >
          {#if avatarSrc && !failedAvatars[profile.url]}
            <img
              src={avatarSrc}
              alt={profile.username || profile.platform}
              class="pm-avatar-thumb"
              referrerpolicy="no-referrer"
              onerror={() => {
                failedAvatars[profile.url] = true;
                delete profileAvatars[profile.url];
              }}
            />
          {:else}
            <div class="pm-initials-badge" data-platform={activePlatform}>
              <span>{(profile.username || profile.platform || '?').slice(0, 2).toUpperCase()}</span>
            </div>
          {/if}

          <span class="list-row-content">
            <span class="list-row-title">{profile.username || profile.url}</span>
            <span class="list-row-sub">{profile.url} • {formatSynced(profile.last_pulled_at)}</span>
          </span>

          <span class="list-row-trailing">
            <button
              type="button"
              class="btn btn-sm btn-primary"
              onclick={(e) => {
                e.stopPropagation();
                handlePull(profile);
              }}
              disabled={syncingProfileUrl === profile.url}
              title="Download creator updates"
            >
              <svg
                viewBox="0 0 16 16"
                width="12"
                height="12"
                fill="none"
                stroke="currentColor"
                stroke-width="1.5"
                class:spin={syncingProfileUrl === profile.url}
              >
                <path d="M8 1.5v8.5M4.5 6.5l3.5 3.5 3.5-3.5M2 13.5h12" />
              </svg>
              <span>{syncingProfileUrl === profile.url ? 'Downloading...' : 'Download'}</span>
            </button>

            <button
              type="button"
              class="btn btn-sm btn-ghost"
              title="Remove Profile"
              onclick={(e) => {
                e.stopPropagation();
                removeProfile(profile.url);
              }}
            >
              <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2">
                <polyline points="3 6 5 6 21 6" />
                <path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
              </svg>
            </button>
          </span>
        </div>

        {#if syncingProfileUrl === profile.url && livePulls[profile.url]}
          {@const live = livePulls[profile.url]}
          {#if live.stage || live.hasFiles || live.message}
            <div class="pm-live-row" role="status">
              {#if live.stage && live.stageTotal && live.stageTotal > 1 && live.stageIndex !== null}
                <span>{$t('nami.live_stage_of', { index: live.stageIndex, total: live.stageTotal, stage: live.stage })}</span>
              {:else if live.stage}
                <span>{$t('nami.live_stage', { stage: live.stage })}</span>
              {:else if live.message}
                <span>{live.message}</span>
              {/if}
              {#if live.postsTotal !== null}
                <span>{$t('nami.live_checked_of', { checked: live.postsChecked, total: live.postsTotal })}</span>
              {:else if live.postsChecked > 0}
                <span>{$t('nami.live_checked', { count: live.postsChecked })}</span>
              {/if}
              {#if live.currentFile}
                <span class="pm-live-message" title={live.currentFile}>{live.currentFile}</span>
              {/if}
              {#if live.hasFiles}
                <span>{$t('nami.live_files_so_far', { count: live.filesDownloaded })}</span>
              {/if}
              {#if live.skipped > 0}
                <span>{$t('nami.live_skipped', { count: live.skipped })}</span>
              {/if}
              {#if live.failed > 0}
                <span>{$t('nami.live_failed', { count: live.failed })}</span>
              {/if}
              {#if live.message && live.stage}
                <span class="pm-live-message">{live.message}</span>
              {/if}
            </div>
          {/if}
        {/if}

        {#if lastPullResults[profile.url] && isPartialResult(lastPullResults[profile.url])}
          {@const res = lastPullResults[profile.url]}
          <div class="pm-partial-panel">
            <div class="pm-partial-head">
              <strong>{$t('nami.partial_title')}</strong>
              <button
                type="button"
                class="btn btn-sm btn-ghost"
                onclick={() => delete lastPullResults[profile.url]}
              >×</button>
            </div>
            {#each res.stages ?? [] as stage (stage.stage)}
              <div class="pm-stage-row">
                <span class="pm-stage-line">
                  <strong>{stage.stage}</strong> — {stageStatusLabel(stage.status)} ·
                  {$t('nami.partial_stage_files', { count: stage.files_downloaded })}
                  {#if stage.skipped_count !== null && stage.skipped_count !== undefined}
                    · {$t('nami.partial_stage_skipped', { count: stage.skipped_count })}
                  {/if}
                </span>
                {#if partialReasonMessage(stage.partial_reason)}
                  <span class="pm-stage-sub">{partialReasonMessage(stage.partial_reason)}</span>
                {/if}
                {#if stage.output_folder}
                  <span class="pm-stage-sub">{$t('nami.partial_folder', { folder: stage.output_folder })}</span>
                {/if}
              </div>
            {/each}
            {#if anyStageAdvisesWait(res.stages)}
              <p class="pm-partial-note">{$t('nami.partial_wait_advised')}</p>
            {/if}
            <p class="pm-partial-note">{$t('nami.resume_hint')}</p>
            <div>
              <button
                type="button"
                class="btn btn-sm btn-primary"
                onclick={() => handlePull(profile)}
                disabled={syncingProfileUrl === profile.url}
              >
                {syncingProfileUrl === profile.url ? 'Downloading...' : $t('nami.resume_continue')}
              </button>
            </div>
          </div>
        {/if}
      {/each}
    </div>
  {/if}
</div>

<style>
  .pm-page {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    width: 100%;
  }

  .pm-add-card {
    display: flex;
    gap: var(--space-2);
    padding: var(--space-2);
  }

  .pm-add-card .input {
    flex: 1;
  }

  .pm-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 var(--space-1);
  }

  .pm-count-badge {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .pm-avatar-thumb {
    width: 34px;
    height: 34px;
    border-radius: var(--radius-sm);
    object-fit: cover;
    flex-shrink: 0;
  }

  .pm-initials-badge {
    width: 34px;
    height: 34px;
    border-radius: var(--radius-sm);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 12px;
    font-weight: 700;
    color: var(--on-accent);
    background: var(--accent);
    flex-shrink: 0;
  }

  .pm-initials-badge[data-platform="instagram"] {
    background: linear-gradient(135deg, #833ab4, #fd1d1d, #fcb045);
    color: #ffffff;
  }

  .pm-initials-badge[data-platform="tiktok"] {
    background: #010101;
    color: #00f2fe;
  }

  .pm-initials-badge[data-platform="x"] {
    background: #000000;
    color: #ffffff;
  }

  .pm-initials-badge[data-platform="facebook"] {
    background: #1877f2;
    color: #ffffff;
  }

  .pm-live-row {
    display: flex;
    gap: var(--space-3);
    flex-wrap: wrap;
    padding: var(--space-2) var(--space-4);
    font-size: var(--text-sm);
    color: var(--text-muted);
    border-top: var(--hairline) solid var(--separator);
  }

  .pm-partial-panel {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-4);
    border-top: var(--hairline) solid var(--separator);
    background: var(--fill-2);
    font-size: var(--text-sm);
  }

  .pm-partial-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .pm-stage-row {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .pm-stage-sub {
    color: var(--text-muted);
    word-break: break-all;
  }

  .pm-partial-note {
    margin: 0;
    color: var(--text-muted);
  }

  .pm-batch-partial {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    flex-wrap: wrap;
  }

  .pm-batch-partial-actions {
    display: flex;
    gap: var(--space-2);
    flex-wrap: wrap;
  }

  .spin {
    animation: spin 1s linear infinite;
  }

  @keyframes spin {
    to { transform: rotate(360deg); }
  }
</style>
