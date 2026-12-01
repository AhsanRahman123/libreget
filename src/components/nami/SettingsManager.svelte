<script lang="ts">
  import { formatOutputDisplayPath, pickDirectory, pickFile } from '$lib/platform-picker';
  import {
    getOutputDir,
    getCookiesFile,
    getBrowserCookies,
    loadSettings,
    saveSettings,
  } from '$lib/stores/nami_settings_store.svelte';
  import { detectBrowsers, extractBrowserCookies, type DetectedBrowser } from '$lib/api/nami';
  import { getCapabilities } from '$lib/stores/capabilities.svelte';
  import { showToast } from '$lib/stores/toast-store.svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { onMount } from 'svelte';
  import { t } from '$lib/i18n';

  const caps = $derived(getCapabilities());

  type AuthCookie = {
    name: string;
    value: string;
    domain: string;
    path: string;
    httpOnly?: boolean;
    secure?: boolean;
  };

  const WEBVIEW_PLATFORMS = [
    {
      id: 'instagram.com',
      label: 'Instagram',
      url: 'https://www.instagram.com/accounts/login/',
      cookieDomains: ['.instagram.com', 'www.instagram.com'],
      waitForCookie: 'sessionid',
      requiredCookie: 'sessionid',
      sourceUrl: 'https://www.instagram.com',
    },
    {
      id: 'tiktok.com',
      label: 'TikTok',
      url: 'https://www.tiktok.com/login',
      cookieDomains: ['.tiktok.com', 'www.tiktok.com'],
      waitForCookie: 'sessionid,sid_tt',
      requiredCookie: 'sessionid',
      sourceUrl: 'https://www.tiktok.com',
    },
    {
      id: 'facebook.com',
      label: 'Facebook',
      url: 'https://www.facebook.com/login',
      cookieDomains: ['.facebook.com', 'www.facebook.com', 'm.facebook.com'],
      waitForCookie: 'c_user',
      requiredCookie: 'c_user',
      sourceUrl: 'https://www.facebook.com',
    },
    {
      id: 'x.com',
      label: 'X / Twitter',
      url: 'https://x.com/i/flow/login',
      cookieDomains: ['.x.com', 'x.com', '.twitter.com', 'twitter.com'],
      waitForCookie: 'auth_token',
      requiredCookie: 'auth_token',
      sourceUrl: 'https://x.com',
    },
  ] as const;

  let outputDir = $state('');
  let cookiesFile = $state('');
  let browserCookies = $state('auto');
  let detectedBrowsers = $state<DetectedBrowser[]>([]);
  let connectedDomains = $state<Record<string, number>>({});
  let loggingInPlatform = $state<string | null>(null);
  let saving = $state(false);
  let testingBridge = $state(false);

  let isDirty = $derived(
    outputDir.trim() !== getOutputDir().trim() ||
    cookiesFile.trim() !== getCookiesFile().trim() ||
    browserCookies.trim() !== getBrowserCookies().trim()
  );

  async function refreshManagedCookies() {
    try {
      const res = await invoke<{
        registry?: { buckets?: Record<string, { enabled?: boolean; accounts?: Array<{ cookie_count: number }> }> };
      }>('cookies_list');
      const next: Record<string, number> = {};
      for (const [domain, bucket] of Object.entries(res?.registry?.buckets ?? {})) {
        if (bucket.enabled === false) continue;
        const count = (bucket.accounts ?? []).reduce((sum, a) => sum + (a.cookie_count || 0), 0);
        if (count > 0) next[domain] = count;
      }
      connectedDomains = next;
    } catch {
      connectedDomains = {};
    }
  }

  onMount(async () => {
    await loadSettings();
    outputDir = getOutputDir();
    cookiesFile = getCookiesFile();
    browserCookies = getBrowserCookies();

    await refreshManagedCookies();

    if (caps.cookiesFromBrowser) {
      try {
        detectedBrowsers = await detectBrowsers();
      } catch (err) {
        console.warn('Failed to detect browsers:', err);
      }
    }
  });

  async function handleWebViewLogin(cfg: (typeof WEBVIEW_PLATFORMS)[number]) {
    loggingInPlatform = cfg.id;
    try {
      const result = await invoke<{ cookies: AuthCookie[]; finalUrl: string }>('open_auth_webview', {
        request: {
          url: cfg.url,
          title: `${cfg.label} Login`,
          cookieDomains: [...cfg.cookieDomains],
          successUrlContains: null,
          waitForCookie: cfg.waitForCookie,
          initializationScript: null,
          width: 720,
          height: 760,
        },
      });
      const valid = (result?.cookies ?? []).filter((c) => c.name && c.value);
      if (valid.length === 0) {
        showToast('error', `No session cookies captured for ${cfg.label}`);
        return;
      }
      const exp = Math.floor(Date.now() / 1000) + 3600 * 24 * 365;
      const payload = valid.map((c) => ({
        domain: c.domain || `.${cfg.id}`,
        name: c.name,
        value: c.value,
        path: c.path || '/',
        secure: c.secure ?? true,
        httpOnly: c.httpOnly ?? false,
        hostOnly: false,
        session: false,
        expirationDate: exp,
      }));
      await invoke('cookies_import', {
        request: {
          content: JSON.stringify(payload),
          source_url: cfg.sourceUrl,
          source_label: `Nami ${cfg.label} WebView`,
          alias: null,
        },
      });
      await refreshManagedCookies();
      showToast('success', `${cfg.label} session connected`);
    } catch (err: unknown) {
      const msg = typeof err === 'string' ? err : err instanceof Error ? err.message : 'Login cancelled';
      if (!msg.toLowerCase().includes('cancel')) {
        showToast('error', msg);
      }
    } finally {
      loggingInPlatform = null;
    }
  }

  async function browseOutputDir() {
    try {
      const selected = await pickDirectory({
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
      const selected = await pickFile({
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

  async function handleSave() {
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
</script>

<div class="sm-page">
  <div class="section-header">
    <span class="section-header-title">STORAGE & DESTINATION</span>
  </div>

  <div class="surface-card sm-group">
    <div class="sm-row">
      <div class="sm-label-col">
        <span class="sm-title">Output Directory</span>
        <span class="sm-desc">Destination directory for all saved media and archives.</span>
      </div>
      <div class="sm-action-col">
        <span class="sm-path-text" title={outputDir || 'Not configured'}>
          {outputDir ? formatOutputDisplayPath(outputDir) : 'Not configured'}
        </span>
        <button type="button" class="btn btn-secondary" onclick={browseOutputDir}>
          Browse...
        </button>
      </div>
    </div>
  </div>

  <div class="section-header" style="margin-top: var(--space-4);">
    <span class="section-header-title">
      {caps.cookiesFromBrowser ? 'AUTOMATIC BROWSER COOKIE BRIDGE' : 'IN-APP SESSION & COOKIES'}
    </span>
  </div>

  <div class="surface-card sm-group">
    {#if caps.cookiesFromBrowser}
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
    {:else}
      {#each WEBVIEW_PLATFORMS as cfg (cfg.id)}
        {@const count = connectedDomains[cfg.id] ?? (cfg.id === 'x.com' ? connectedDomains['twitter.com'] ?? 0 : 0)}
        <div class="sm-row">
          <div class="sm-label-col">
            <span class="sm-title">{cfg.label} Session</span>
            <span class="sm-desc">
              {count > 0
                ? `Connected (${count} cookies in Managed Cookie Store)`
                : 'Sign in with in-app browser to unlock private posts, stories, and highlights.'}
            </span>
          </div>
          <div class="sm-action-col">
            <button
              type="button"
              class="btn btn-secondary"
              onclick={() => handleWebViewLogin(cfg)}
              disabled={loggingInPlatform !== null}
            >
              {loggingInPlatform === cfg.id ? 'Signing in...' : count > 0 ? 'Reconnect...' : 'Sign In...'}
            </button>
          </div>
        </div>
      {/each}
    {/if}

    <div class="sm-row">
      <div class="sm-label-col">
        <span class="sm-title">Manual Cookie Jar (Optional)</span>
        <span class="sm-desc">Use a Netscape cookies.txt file instead of the session cookie store.</span>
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

  @media (max-width: 640px) {
    .sm-row {
      flex-direction: column;
      align-items: stretch;
      gap: var(--space-3);
      padding: var(--space-3);
    }

    .sm-action-col {
      justify-content: flex-start;
      flex-wrap: wrap;
    }

    .sm-select {
      min-width: 0;
      width: 100%;
    }

    .sm-path-text {
      max-width: 100%;
    }
  }
</style>
