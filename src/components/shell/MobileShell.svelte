<script lang="ts">
  import { page } from "$app/state";
  import { t } from "$lib/i18n";
  import { openCommandPalette } from "$lib/stores/command-palette-store.svelte";
  import { getToolbar } from "$lib/stores/toolbar-store.svelte";
  import MobileBottomNav from "$components/shell/MobileBottomNav.svelte";
  import GlobalDownloadBar from "$components/download/GlobalDownloadBar.svelte";
  import type { NavItem } from "$lib/nav-config";
  import type { Snippet } from "svelte";

  interface Props {
    primaryNav?: NavItem[];
    appNav?: NavItem[];
    pluginNav?: NavItem[];
    badgeLabel?: string;
    badgeCount?: number;
    reduceMotion?: boolean;
    reduceTransparency?: boolean;
    isFlushRoute?: boolean;
    updateAvailable?: boolean;
    updateDismissed?: boolean;
    updateVersion?: string | null;
    isUpdating?: boolean;
    onUpdate?: () => void;
    onDismissUpdate?: () => void;
    ytdlpMissing?: boolean;
    ytdlpDismissed?: boolean;
    onDismissYtdlp?: () => void;
    children: Snippet;
  }

  let {
    primaryNav = [],
    appNav = [],
    pluginNav = [],
    badgeLabel = "",
    badgeCount = 0,
    reduceMotion = false,
    reduceTransparency = false,
    isFlushRoute = false,
    updateAvailable = false,
    updateDismissed = false,
    updateVersion = null,
    isUpdating = false,
    onUpdate,
    onDismissUpdate,
    ytdlpMissing = false,
    ytdlpDismissed = false,
    onDismissYtdlp,
    children,
  }: Props = $props();

  let toolbar = $derived(getToolbar());

  let pageTitle = $derived.by(() => {
    const path = page.url.pathname;
    if (path === "/") return "LibreGet";
    if (path.startsWith("/downloads")) return $t("nav.downloads");
    if (path.startsWith("/tools")) return $t("tools.hub.title");
    if (path.startsWith("/nami")) return "Nami";
    if (path.startsWith("/marketplace")) return $t("nav.marketplace");
    if (path.startsWith("/settings")) return $t("nav.settings");
    if (path.startsWith("/about")) return $t("nav.about");
    if (path.startsWith("/courses")) return $t("courses.title");
    if (path.startsWith("/convert")) return $t("convert.title");
    if (path.startsWith("/telegram")) return $t("telegram.title");
    if (path.startsWith("/misc/file-clip")) return $t("tools.catalog.video-clip.name");
    return "LibreGet";
  });

  let allActions = $derived(toolbar.actions ?? []);
  let hasOverflowActions = $derived(allActions.length > 2);
  let visibleActions = $derived(hasOverflowActions ? allActions.slice(0, 2) : allActions);
  let overflowActions = $derived(hasOverflowActions ? allActions.slice(2) : []);
  let moreActionsOpen = $state(false);
  let moreActionsDialogEl = $state<HTMLDialogElement | null>(null);

  $effect(() => {
    allActions;
    moreActionsOpen = false;
  });

  $effect(() => {
    const el = moreActionsDialogEl;
    if (!el) return;
    if (moreActionsOpen && !el.open) {
      el.showModal();
    } else if (!moreActionsOpen && el.open) {
      el.close();
    }
  });
</script>

<div
  class="android-shell"
  data-reduce-motion={reduceMotion}
  data-reduce-transparency={reduceTransparency}
>
  <header class="android-appbar" aria-label={pageTitle}>
    <div class="android-appbar-row">
      <div class="android-appbar-leading">
        {#if toolbar.onBack}
          <button
            type="button"
            class="android-appbar-btn"
            onclick={() => toolbar.onBack?.()}
            aria-label={toolbar.backLabel ?? ($t("common.back") as string)}
            title={toolbar.backLabel ?? ($t("common.back") as string)}
          >
            <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M15 18l-6-6 6-6" />
            </svg>
          </button>
        {/if}
        <h1 class="android-appbar-title">{pageTitle}</h1>
      </div>

      <div class="android-appbar-actions">
        {#each visibleActions as action (action.id)}
          <button
            type="button"
            class="android-appbar-btn"
            class:active={action.active}
            class:prominent={action.prominent}
            disabled={action.disabled}
            onclick={action.onClick}
            title={action.label}
            aria-label={action.label}
            aria-pressed={action.active !== undefined ? action.active : undefined}
          >
            {#if action.icon}
              <svg
                viewBox="0 0 24 24"
                width="18"
                height="18"
                fill={action.iconFilled ? "currentColor" : "none"}
                stroke={action.iconFilled ? "none" : "currentColor"}
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
              >
                <path d={action.icon} />
              </svg>
            {/if}
            {#if action.showLabel || !action.icon}
              <span>{action.label}</span>
            {/if}
          </button>
        {/each}
        {#if hasOverflowActions}
          <button
            type="button"
            class="android-appbar-btn"
            onclick={() => (moreActionsOpen = !moreActionsOpen)}
            aria-label={$t("nav.more") as string}
            title={$t("nav.more") as string}
            aria-expanded={moreActionsOpen}
          >
            <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor" aria-hidden="true">
              <circle cx="5" cy="12" r="1.8" />
              <circle cx="12" cy="12" r="1.8" />
              <circle cx="19" cy="12" r="1.8" />
            </svg>
          </button>
        {/if}
        <button
          type="button"
          class="android-appbar-btn"
          onclick={() => openCommandPalette()}
          aria-label={$t("command_palette.open") as string}
          title={$t("command_palette.open") as string}
        >
          <svg viewBox="0 0 16 16" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true">
            <circle cx="7" cy="7" r="4.5" />
            <path d="m10.5 10.5 3 3" />
          </svg>
        </button>
      </div>
    </div>

    {#if toolbar.segments && toolbar.segments.length > 0}
      <div class="android-appbar-segments">
        <div class="segmented" role="tablist">
          {#each toolbar.segments as seg (seg.id)}
            <button
              type="button"
              class="segmented-btn"
              class:active={toolbar.activeSegment === seg.id}
              role="tab"
              aria-selected={toolbar.activeSegment === seg.id}
              onclick={() => toolbar.onSegment?.(seg.id)}
            >
              {seg.label}
              {#if seg.count !== undefined && seg.count > 0}
                <span class="mac-nav-badge">{seg.count > 99 ? "99+" : seg.count}</span>
              {/if}
            </button>
          {/each}
        </div>
      </div>
    {/if}
  </header>

  {#if updateAvailable && !updateDismissed}
    <div class="global-update-banner" role="alert">
      <span class="global-update-text">
        {#if isUpdating}
          {$t("settings.update_downloading")}
        {:else}
          {$t("settings.update_available", { version: updateVersion ?? "" })}
        {/if}
      </span>
      <div class="global-update-actions">
        <button
          type="button"
          class="global-update-btn"
          onclick={() => onUpdate?.()}
          disabled={isUpdating}
        >
          {#if isUpdating}
            <span class="global-update-spinner"></span>
          {:else}
            {$t("settings.update_button")}
          {/if}
        </button>
        <button
          type="button"
          class="global-update-close"
          onclick={() => onDismissUpdate?.()}
          aria-label={$t("ytdlp_missing_banner.dismiss") as string}
          title={$t("ytdlp_missing_banner.dismiss") as string}
        >
          ✕
        </button>
      </div>
    </div>
  {/if}

  {#if ytdlpMissing && !ytdlpDismissed}
    <div class="ytdlp-banner" role="alert">
      <span class="ytdlp-banner-text">
        {$t("ytdlp_missing_banner.text")}
      </span>
      <div class="ytdlp-banner-actions">
        <a href="/settings?tab=plugins" class="button ytdlp-banner-link">
          {$t("ytdlp_missing_banner.open_settings")}
        </a>
        <button
          type="button"
          class="ytdlp-banner-close"
          onclick={() => onDismissYtdlp?.()}
          aria-label={$t("ytdlp_missing_banner.dismiss") as string}
          title={$t("ytdlp_missing_banner.dismiss") as string}
        >
          ✕
        </button>
      </div>
    </div>
  {/if}

  <main id="main-content" class="content">
    <div class="mac-pane" class:mac-pane--flush={isFlushRoute}>
      <div class="mac-pane-scroll core-shell" class:core-shell--flush={isFlushRoute}>
        {@render children()}
      </div>
    </div>
    <GlobalDownloadBar />
  </main>

  <MobileBottomNav
    {primaryNav}
    {appNav}
    {pluginNav}
    {badgeLabel}
    badgeCount={badgeCount}
  />

  {#if moreActionsOpen && overflowActions.length > 0}
    <dialog
      bind:this={moreActionsDialogEl}
      class="mobile-actions-sheet"
      aria-modal="true"
      aria-label={$t("nav.more") as string}
      onclick={(e) => {
        if (e.target === moreActionsDialogEl) moreActionsOpen = false;
      }}
      oncancel={(e) => {
        e.preventDefault();
        moreActionsOpen = false;
      }}
    >
      <div class="mobile-actions-inner">
        <div class="mobile-actions-head">
          <span class="mobile-actions-title">{$t("nav.more")}</span>
          <button
            type="button"
            class="mobile-actions-close"
            onclick={() => (moreActionsOpen = false)}
            aria-label={$t("common.close") as string}
          >
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6 6 18" />
            </svg>
          </button>
        </div>
        <div class="mobile-actions-list">
          {#each overflowActions as action (action.id)}
            <button
              type="button"
              class="mobile-actions-item"
              class:active={action.active}
              class:prominent={action.prominent}
              disabled={action.disabled}
              onclick={() => {
                moreActionsOpen = false;
                action.onClick();
              }}
            >
              {#if action.icon}
                <svg
                  viewBox="0 0 24 24"
                  width="18"
                  height="18"
                  fill={action.iconFilled ? "currentColor" : "none"}
                  stroke={action.iconFilled ? "none" : "currentColor"}
                  stroke-width="1.9"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                  aria-hidden="true"
                >
                  <path d={action.icon} />
                </svg>
              {/if}
              <span>{action.label}</span>
            </button>
          {/each}
        </div>
      </div>
    </dialog>
  {/if}
</div>

<style>
  .mobile-actions-sheet {
    border: none;
    background: var(--popup-bg);
    color: var(--text);
    padding: 0;
  }

  .mobile-actions-sheet::backdrop {
    background: var(--dialog-backdrop);
  }

  .mobile-actions-inner {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-4);
  }

  .mobile-actions-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .mobile-actions-title {
    font-family: var(--font-display);
    font-size: var(--text-md);
    font-weight: 700;
    color: var(--text);
  }

  .mobile-actions-close {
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

  .mobile-actions-list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-height: 55dvh;
    overflow-y: auto;
  }

  .mobile-actions-item {
    display: flex;
    align-items: center;
    gap: var(--space-3);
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

  .mobile-actions-item:active {
    background: var(--fill-2);
  }

  .mobile-actions-item.active {
    background: var(--accent-soft);
    color: var(--accent-hi);
    font-weight: 600;
  }

  .mobile-actions-item.prominent {
    color: var(--accent-hi);
    font-weight: 600;
  }

  .mobile-actions-item:disabled {
    opacity: 0.45;
  }
</style>
