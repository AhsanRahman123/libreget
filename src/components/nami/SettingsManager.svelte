<script lang="ts">
  import { open } from '@tauri-apps/plugin-dialog';
  import {
    getOutputDir,
    getCookiesFile,
    getBrowserCookies,
    loadSettings,
    saveSettings,
  } from '$lib/stores/nami_settings_store.svelte';
  import {
    detectBrowsers,
    downloadLogExport,
    downloadLogImport,
    extractBrowserCookies,
    migrateOutputDirectory,
    type DetectedBrowser,
    type NamiMigrationReport,
  } from '$lib/api/nami';
  import { showToast } from '$lib/stores/toast-store.svelte';
  import { downloadLogExportFilename } from '$lib/nami/download-log';
  import { onMount } from 'svelte';
  import { t } from '$lib/i18n';

  let outputDir = $state('');
  let cookiesFile = $state('');
  let browserCookies = $state('auto');
  let detectedBrowsers = $state<DetectedBrowser[]>([]);
  let saving = $state(false);
  let testingBridge = $state(false);

  /** Dry-run report awaiting the user's Move / Leave choice on a base change. */
  let pendingMigration = $state<{ report: NamiMigrationReport; oldDir: string; newDir: string } | null>(null);
  /** Dry-run report for a doubled Nami\Nami layout found under the saved base. */
  let cleanupOffer = $state<NamiMigrationReport | null>(null);
  let migrationOutcome = $state<NamiMigrationReport | null>(null);
  let migrating = $state(false);

  /** FIXED12 download-log export/import (whole log, all profiles). */
  let logBusy = $state(false);
  let logNotice = $state('');
  let logError = $state('');
  let logPasteOpen = $state(false);
  let logPasteText = $state('');
  let logFileInput = $state<HTMLInputElement | null>(null);

  function logErrorMessage(err: unknown, fallback: string): string {
    if (typeof err === 'string' && err.trim()) return err;
    if (err instanceof Error && err.message.trim()) return err.message;
    return fallback;
  }

  async function exportLogToFile() {
    logBusy = true;
    logNotice = '';
    logError = '';
    try {
      const json = await downloadLogExport();
      const file = downloadLogExportFilename();
      const url = URL.createObjectURL(new Blob([json], { type: 'application/json' }));
      const link = document.createElement('a');
      link.href = url;
      link.download = file;
      link.click();
      URL.revokeObjectURL(url);
      logNotice = $t('nami.log_exported', { file }) as string;
      showToast('success', logNotice);
    } catch (err) {
      logError = `${$t('nami.log_export_failed')} ${logErrorMessage(err, '')}`.trim();
      showToast('error', logError);
      console.error(err);
    } finally {
      logBusy = false;
    }
  }

  async function copyLog() {
    logBusy = true;
    logNotice = '';
    logError = '';
    try {
      const json = await downloadLogExport();
      await navigator.clipboard.writeText(json);
      logNotice = $t('nami.log_copied') as string;
      showToast('success', logNotice);
    } catch (err) {
      logError = `${$t('nami.log_export_failed')} ${logErrorMessage(err, '')}`.trim();
      showToast('error', logError);
      console.error(err);
    } finally {
      logBusy = false;
    }
  }

  async function importLogJson(json: string) {
    if (!json.trim()) {
      logError = $t('nami.log_import_empty') as string;
      return;
    }
    logBusy = true;
    logNotice = '';
    logError = '';
    try {
      const imported = await downloadLogImport(json);
      logNotice = $t('nami.log_imported', { count: imported }) as string;
      showToast('success', logNotice);
      logPasteText = '';
      logPasteOpen = false;
    } catch (err) {
      logError = `${$t('nami.log_import_failed')} ${logErrorMessage(err, '')}`.trim();
      showToast('error', logError);
      console.error(err);
    } finally {
      logBusy = false;
    }
  }

  async function importLogFile(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    // Reset so picking the same file again still fires a change.
    input.value = '';
    if (!file) return;
    try {
      await importLogJson(await file.text());
    } catch (err) {
      logError = `${$t('nami.log_import_failed')} ${logErrorMessage(err, '')}`.trim();
      showToast('error', logError);
      console.error(err);
    }
  }

  function migrationHasContent(report: NamiMigrationReport): boolean {
    return report.profiles_found > 0 || report.archives_found > 0 || report.files_moved > 0;
  }

  let isDirty = $derived(
    outputDir.trim() !== getOutputDir().trim() ||
    cookiesFile.trim() !== getCookiesFile().trim() ||
    browserCookies.trim() !== getBrowserCookies().trim()
  );

  onMount(async () => {
    await loadSettings();
    outputDir = getOutputDir();
    cookiesFile = getCookiesFile();
    browserCookies = getBrowserCookies();

    // Detect a legacy doubled Nami\Nami layout under the saved base and
    // offer (never force) its cleanup. Dry-run only at this point.
    const savedBase = getOutputDir().trim();
    if (savedBase) {
      try {
        const report = await migrateOutputDirectory(savedBase, savedBase, true);
        if (migrationHasContent(report)) {
          cleanupOffer = report;
        }
      } catch (err) {
        console.warn('Failed to check for a doubled Nami layout:', err);
      }
    }

    try {
      detectedBrowsers = await detectBrowsers();
    } catch (err) {
      console.warn('Failed to detect browsers:', err);
    }
  });

  async function browseOutputDir() {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: 'Select Nami Output Directory',
      });
      if (selected && typeof selected === 'string') {
        outputDir = selected;
      }
    } catch (err) {
      console.error('Failed to open directory dialog:', err);
    }
  }

  async function browseCookiesFile() {
    try {
      const selected = await open({
        directory: false,
        multiple: false,
        title: 'Select Netscape Cookies File',
        filters: [
          { name: 'Netscape Cookies (*.txt, *.cookies)', extensions: ['txt', 'cookies'] },
          { name: 'All Files (*.*)', extensions: ['*'] },
        ],
      });
      if (selected && typeof selected === 'string') {
        cookiesFile = selected;
      }
    } catch (err) {
      console.error('Failed to open file dialog:', err);
    }
  }

  function clearCookies() {
    cookiesFile = '';
  }

  async function handleTestBridge() {
    testingBridge = true;
    try {
      const result = await extractBrowserCookies(browserCookies, 'instagram');
      showToast('success', result || 'Browser bridge connected successfully');
    } catch (err: unknown) {
      const msg = typeof err === 'string' ? err : err instanceof Error ? err.message : 'Bridge test failed';
      showToast('error', msg);
    } finally {
      testingBridge = false;
    }
  }

  async function doSave() {
    saving = true;
    try {
      await saveSettings(outputDir, cookiesFile, browserCookies);
      outputDir = getOutputDir();
      cookiesFile = getCookiesFile();
      browserCookies = getBrowserCookies();
      showToast('success', 'Nami settings saved successfully');
    } catch (error) {
      console.error('Failed to save settings:', error);
      showToast('error', 'Failed to save settings');
    } finally {
      saving = false;
    }
  }

  async function handleSave() {
    const oldDir = getOutputDir().trim();
    const newDir = outputDir.trim();
    // On a base change, dry-run the migration first: if Nami folders or
    // download archives exist under the old base, the user chooses whether
    // they move (archives included, so downloads resume) or stay put.
    if (oldDir && newDir && oldDir !== newDir && !pendingMigration) {
      saving = true;
      try {
        const report = await migrateOutputDirectory(oldDir, newDir, true);
        if (migrationHasContent(report)) {
          pendingMigration = { report, oldDir, newDir };
          return;
        }
      } catch (err) {
        console.warn('Migration dry-run failed; saving without moving:', err);
      } finally {
        saving = false;
      }
    }
    await doSave();
  }

  async function handleMoveThenSave() {
    if (!pendingMigration) return;
    migrating = true;
    try {
      migrationOutcome = await migrateOutputDirectory(
        pendingMigration.oldDir,
        pendingMigration.newDir,
        false
      );
    } catch (err) {
      console.error('Migration failed:', err);
      showToast('error', 'Failed to move Nami folders');
      migrating = false;
      return;
    }
    pendingMigration = null;
    migrating = false;
    await doSave();
  }

  async function handleLeaveThenSave() {
    pendingMigration = null;
    await doSave();
  }

  async function handleCleanup() {
    const base = getOutputDir().trim();
    if (!base) return;
    migrating = true;
    try {
      migrationOutcome = await migrateOutputDirectory(base, base, false);
      cleanupOffer = null;
    } catch (err) {
      console.error('Doubled-layout cleanup failed:', err);
      showToast('error', 'Failed to clean up the doubled Nami folder');
    } finally {
      migrating = false;
    }
  }
</script>

<div class="sm-page">
  <div class="section-header">
    <span class="section-header-title">STORAGE & DESTINATION</span>
  </div>

  <div class="surface-card sm-group">
    <div class="sm-row">
      <div class="sm-label-col">
        <span class="sm-title">Output Directory</span>
        <span class="sm-desc">Destination directory for all saved media and archives. {$t('nami.output_dir_hint')}</span>
      </div>
      <div class="sm-action-col">
        <span class="sm-path-text" title={outputDir || 'Not configured'}>
          {outputDir || 'Not configured'}
        </span>
        <button type="button" class="btn btn-secondary" onclick={browseOutputDir}>
          Browse...
        </button>
      </div>
    </div>
  </div>

  {#if cleanupOffer}
    <div class="surface-card sm-group" role="status">
      <div class="sm-row">
        <div class="sm-label-col">
          <span class="sm-title">{$t('nami.migration_cleanup_title')}</span>
          <span class="sm-desc">
            {$t('nami.migration_cleanup_body', {
                profiles: cleanupOffer.profiles_found,
                archives: cleanupOffer.archives_found,
                entries: cleanupOffer.archive_entries_counted,
            })}
          </span>
        </div>
        <div class="sm-action-col">
          <button type="button" class="btn btn-secondary" onclick={handleCleanup} disabled={migrating}>
            {$t('nami.migration_cleanup_apply')}
          </button>
          <button type="button" class="btn btn-ghost" onclick={() => (cleanupOffer = null)} disabled={migrating}>
            {$t('nami.migration_dismiss')}
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if pendingMigration}
    <div class="surface-card sm-group" role="alert">
      <div class="sm-row">
        <div class="sm-label-col">
          <span class="sm-title">{$t('nami.migration_found_title')}</span>
          <span class="sm-desc">
            {$t('nami.migration_found_body', {
                profiles: pendingMigration.report.profiles_found,
                archives: pendingMigration.report.archives_found,
                entries: pendingMigration.report.archive_entries_counted,
            })}
          </span>
        </div>
        <div class="sm-action-col">
          <button type="button" class="btn btn-primary" onclick={handleMoveThenSave} disabled={migrating || saving}>
            {$t('nami.migration_move')}
          </button>
          <button type="button" class="btn btn-secondary" onclick={handleLeaveThenSave} disabled={migrating || saving}>
            {$t('nami.migration_leave')}
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if migrationOutcome}
    <div class="notice notice-success" role="status">
      <span>
        {$t('nami.migration_done', {
          moved: migrationOutcome.files_moved, conflicts: migrationOutcome.conflicts,
        })}
      </span>
      <button type="button" class="btn btn-sm btn-ghost" onclick={() => (migrationOutcome = null)}>×</button>
    </div>
  {/if}

  <div class="section-header" style="margin-top: var(--space-4);">
    <span class="section-header-title">AUTOMATIC BROWSER COOKIE BRIDGE</span>
  </div>

  <div class="surface-card sm-group">
    <div class="sm-row">
      <div class="sm-label-col">
        <span class="sm-title">Browser Session Bridge</span>
        <span class="sm-desc">Automatically reads session credentials to download private posts, stories, and highlights without manual file exports.</span>
      </div>
      <div class="sm-action-col">
        <select bind:value={browserCookies} class="sm-select">
          <option value="auto">System Default (Automatic)</option>
          {#each detectedBrowsers as browser (browser.id)}
            <option value={browser.id}>
              {browser.name} {browser.is_default ? '(Default)' : ''}
            </option>
          {/each}
          <option value="none">Disabled (No Browser Cookies)</option>
        </select>

        <button
          type="button"
          class="btn btn-secondary"
          onclick={handleTestBridge}
          disabled={testingBridge || browserCookies === 'none'}
          title="Verify session cookies can be reached"
        >
          {testingBridge ? 'Testing...' : 'Test Bridge'}
        </button>
      </div>
    </div>

    <div class="sm-row">
      <div class="sm-label-col">
        <span class="sm-title">Manual Cookie Jar (Optional)</span>
        <span class="sm-desc">Use a Netscape cookies.txt file instead of the automatic browser bridge.</span>
      </div>
      <div class="sm-action-col">
        {#if cookiesFile}
          <span class="sm-path-text" title={cookiesFile}>{cookiesFile}</span>
          <button type="button" class="btn btn-ghost" onclick={clearCookies}>Clear</button>
        {/if}
        <button type="button" class="btn btn-secondary" onclick={browseCookiesFile}>
          {cookiesFile ? 'Change...' : 'Select File...'}
        </button>
      </div>
    </div>
  </div>

  <div class="section-header" style="margin-top: var(--space-4);">
    <span class="section-header-title">{$t('nami.log_settings_title')}</span>
  </div>

  <div class="surface-card sm-group">
    <div class="sm-row">
      <div class="sm-label-col">
        <span class="sm-title">{$t('nami.log_title')}</span>
        <span class="sm-desc">{$t('nami.log_settings_desc')}</span>
      </div>
      <div class="sm-action-col">
        <button type="button" class="btn btn-secondary" onclick={exportLogToFile} disabled={logBusy}>
          {$t('nami.log_export_file')}
        </button>
        <button type="button" class="btn btn-secondary" onclick={copyLog} disabled={logBusy}>
          {$t('nami.log_export_copy')}
        </button>
        <button
          type="button"
          class="btn btn-secondary"
          onclick={() => logFileInput?.click()}
          disabled={logBusy}
        >
          {$t('nami.log_import_file')}
        </button>
        <button
          type="button"
          class="btn btn-ghost"
          aria-expanded={logPasteOpen}
          onclick={() => (logPasteOpen = !logPasteOpen)}
          disabled={logBusy}
        >
          {$t('nami.log_import_paste')}
        </button>
        <input
          bind:this={logFileInput}
          type="file"
          accept=".json,application/json"
          class="sm-hidden-file"
          onchange={importLogFile}
        />
      </div>
    </div>

    {#if logPasteOpen}
      <div class="sm-row sm-log-paste-row">
        <textarea
          class="input sm-log-paste"
          bind:value={logPasteText}
          placeholder={$t('nami.log_import_paste_placeholder') as string}
          rows="5"
          spellcheck="false"
        ></textarea>
        <div class="sm-action-col">
          <button
            type="button"
            class="btn btn-primary"
            onclick={() => importLogJson(logPasteText)}
            disabled={logBusy || !logPasteText.trim()}
          >
            {$t('nami.log_import_button')}
          </button>
          <button
            type="button"
            class="btn btn-ghost"
            onclick={() => {
              logPasteOpen = false;
              logPasteText = '';
            }}
            disabled={logBusy}
          >
            {$t('common.cancel')}
          </button>
        </div>
      </div>
    {/if}
  </div>

  {#if logError}
    <div class="notice notice-danger" role="alert"><span>{logError}</span></div>
  {:else if logNotice}
    <div class="notice notice-success" role="status">
      <span>{logNotice}</span>
      <button type="button" class="btn btn-sm btn-ghost" onclick={() => (logNotice = '')}>×</button>
    </div>
  {/if}

  <!-- Save Button -->
  <div class="sm-save-row">
    <button
      type="button"
      class="btn btn-lg btn-primary"
      onclick={handleSave}
      disabled={saving || !isDirty}
    >
      {saving ? 'Saving...' : 'Save Settings'}
    </button>
  </div>
</div>

<style>
  .sm-page {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    width: 100%;
  }

  .sm-group {
    display: flex;
    flex-direction: column;
  }

  .sm-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--space-4);
    padding: var(--space-4);
    border-bottom: var(--hairline) solid var(--separator);
  }

  .sm-row:last-child {
    border-bottom: none;
  }

  .sm-label-col {
    display: flex;
    flex-direction: column;
    gap: 3px;
    flex: 1;
    min-width: 0;
  }

  .sm-title {
    font-size: var(--text-base);
    font-weight: 500;
    color: var(--text);
  }

  .sm-desc {
    font-size: var(--text-sm);
    color: var(--text-dim);
    line-height: 1.4;
  }

  .sm-action-col {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    flex-shrink: 0;
    flex-wrap: wrap;
    justify-content: flex-end;
  }

  .sm-hidden-file {
    display: none;
  }

  .sm-log-paste-row {
    flex-direction: column;
    align-items: stretch;
  }

  .sm-log-paste {
    width: 100%;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    resize: vertical;
  }

  .sm-path-text {
    max-width: 200px;
    font-size: var(--text-sm);
    color: var(--text-muted);
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sm-select {
    min-width: 190px;
  }

  .sm-save-row {
    display: flex;
    justify-content: flex-end;
    margin-top: var(--space-4);
  }
</style>
