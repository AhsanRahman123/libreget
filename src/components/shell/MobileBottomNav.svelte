<script lang="ts">
  import { page } from "$app/state";
  import { t } from "$lib/i18n";
  import NavIcon from "$components/shell/NavIcon.svelte";
  import { getUpdateInfo } from "$lib/stores/update-store.svelte";
  import type { NavItem } from "$lib/nav-config";

  interface Props {
    primaryNav?: NavItem[];
    appNav?: NavItem[];
    pluginNav?: NavItem[];
    badgeLabel?: string;
    badgeCount?: number;
  }

  let {
    primaryNav = [],
    appNav = [],
    pluginNav = [],
    badgeLabel = "",
    badgeCount = 0,
  }: Props = $props();

  let moreOpen = $state(false);
  let updateInfo = $derived(getUpdateInfo());
  let secondaryItems = $derived([...appNav, ...pluginNav]);

  function isActive(href: string): boolean {
    if (href === "/") return page.url.pathname === "/";
    return page.url.pathname.startsWith(href);
  }

  function itemTitle(item: NavItem): string {
    return item.label || (item.labelKey ? $t(item.labelKey) : "");
  }

  let moreActive = $derived(secondaryItems.some((item) => isActive(item.href)));

  $effect(() => {
    void page.url.pathname;
    moreOpen = false;
  });

  function onWindowKeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && moreOpen) {
      moreOpen = false;
    }
  }
</script>

<svelte:window onkeydown={onWindowKeydown} />

<nav class="mobile-bottom-nav" aria-label={$t("nav.section_primary")}>
  {#each primaryNav as item (item.href)}
    {@const title = itemTitle(item)}
    {@const active = isActive(item.href)}
    <a
      href={item.href}
      class="mobile-nav-tab"
      class:active
      aria-label={item.badge === "downloads" && badgeCount > 0 ? `${title} (${badgeLabel})` : title}
      aria-current={active ? "page" : undefined}
    >
      <span class="mobile-nav-icon-wrap">
        <NavIcon icon={item.icon} iconSvg={item.iconSvg} size={22} {active} />
        {#if item.badge === "downloads" && badgeCount > 0}
          <span class="mobile-nav-badge">{badgeLabel}</span>
        {/if}
      </span>
      <span class="mobile-nav-label">{title}</span>
    </a>
  {/each}

  <button
    type="button"
    class="mobile-nav-tab"
    class:active={moreOpen || moreActive}
    onclick={() => (moreOpen = !moreOpen)}
    aria-expanded={moreOpen}
    aria-haspopup="dialog"
    aria-label={$t("nav.more")}
  >
    <span class="mobile-nav-icon-wrap">
      <svg
        viewBox="0 0 24 24"
        width="22"
        height="22"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
        aria-hidden="true"
      >
        <rect x="4" y="4" width="6.5" height="6.5" rx="1.5" />
        <rect x="13.5" y="4" width="6.5" height="6.5" rx="1.5" />
        <rect x="4" y="13.5" width="6.5" height="6.5" rx="1.5" />
        <rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.5" />
      </svg>
      {#if updateInfo.available}
        <span class="mobile-nav-dot" aria-hidden="true"></span>
      {/if}
    </span>
    <span class="mobile-nav-label">{$t("nav.more")}</span>
  </button>
</nav>

{#if moreOpen}
  <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_static_element_interactions -->
  <div class="mobile-sheet-backdrop" role="presentation" onclick={() => (moreOpen = false)}>
    <!-- svelte-ignore a11y_click_events_have_key_events a11y_no_static_element_interactions -->
    <div
      class="mobile-sheet"
      role="dialog"
      aria-modal="true"
      aria-label={$t("nav.more")}
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
    >
      <div class="mobile-sheet-header">
        <span class="mobile-sheet-title">{$t("nav.more")}</span>
        <button
          type="button"
          class="mobile-sheet-close"
          onclick={() => (moreOpen = false)}
          aria-label={$t("common.close")}
          title={$t("common.close")}
        >
          <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
            <path d="M6 6l12 12M18 6 6 18" />
          </svg>
        </button>
      </div>

      <div class="mobile-sheet-group">
        <div class="mobile-sheet-section">{$t("nav.section_app")}</div>
        {#each appNav as item (item.href)}
          {@const title = itemTitle(item)}
          {@const active = isActive(item.href)}
          <a
            href={item.href}
            class="mobile-sheet-item"
            class:active
            aria-current={active ? "page" : undefined}
            onclick={() => (moreOpen = false)}
          >
            <NavIcon icon={item.icon} iconSvg={item.iconSvg} size={28} {active} />
            <span class="mobile-sheet-item-label">{title}</span>
            {#if item.href === "/settings" && updateInfo.available}
              <span class="mac-nav-badge live update-badge">UPDATE</span>
            {/if}
          </a>
        {/each}
      </div>

      {#if pluginNav.length > 0}
        <div class="mobile-sheet-group">
          <div class="mobile-sheet-section">{$t("nav.section_plugins")}</div>
          {#each pluginNav as item (item.href)}
            {@const title = itemTitle(item)}
            {@const active = isActive(item.href)}
            <a
              href={item.href}
              class="mobile-sheet-item"
              class:active
              aria-current={active ? "page" : undefined}
              onclick={() => (moreOpen = false)}
            >
              <NavIcon icon={item.icon} iconSvg={item.iconSvg} size={28} {active} />
              <span class="mobile-sheet-item-label">{title}</span>
            </a>
          {/each}
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .mobile-bottom-nav {
    display: none;
  }

  @media (max-width: 680px) {
    .mobile-bottom-nav {
      display: grid;
      grid-template-columns: repeat(5, minmax(0, 1fr));
      align-items: center;
      gap: 2px;
      min-height: calc(56px + var(--safe-area-bottom));
      padding: var(--space-1) var(--space-2) calc(var(--space-1) + var(--safe-area-bottom));
      background: var(--sidebar-bg);
      border-top: var(--hairline) solid var(--separator);
      flex-shrink: 0;
      z-index: 40;
      user-select: none;
    }
  }

  .mobile-nav-tab {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: 44px;
    min-height: 48px;
    padding: 4px 2px;
    border: none;
    border-radius: var(--radius-md);
    background: transparent;
    color: var(--text-muted);
    text-decoration: none;
    cursor: pointer;
    -webkit-tap-highlight-color: transparent;
    transition: background var(--duration-fast) var(--ease-out), color var(--duration-fast) var(--ease-out);
  }

  .mobile-nav-tab:active {
    background: var(--fill-1);
  }

  .mobile-nav-tab.active {
    color: var(--accent-hi);
    font-weight: 600;
  }

  .mobile-nav-tab:focus-visible {
    outline: var(--focus-ring);
    outline-offset: -2px;
  }

  .mobile-nav-icon-wrap {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 24px;
  }

  .mobile-nav-badge {
    position: absolute;
    top: -4px;
    right: -10px;
    min-width: 18px;
    height: 16px;
    padding: 0 4px;
    border-radius: var(--radius-full);
    background: var(--accent);
    color: var(--on-accent);
    font-size: var(--text-xs);
    font-weight: 700;
    line-height: 16px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .mobile-nav-dot {
    position: absolute;
    top: 0;
    right: -2px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--accent);
  }

  .mobile-nav-label {
    font-size: var(--text-xs);
    line-height: var(--leading-xs);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mobile-sheet-backdrop {
    position: fixed;
    inset: 0;
    background: var(--dialog-backdrop);
    z-index: 160;
    display: flex;
    align-items: flex-end;
    justify-content: center;
    animation: mobile-fade-in var(--duration-fast) var(--ease-out);
  }

  .mobile-sheet {
    width: 100%;
    max-width: 560px;
    max-height: 78dvh;
    overflow-y: auto;
    overscroll-behavior: contain;
    background: var(--popup-bg);
    color: var(--text);
    border-radius: var(--radius-xl) var(--radius-xl) 0 0;
    box-shadow: var(--elev-3), inset 0 1px 0 color-mix(in srgb, var(--secondary) 6%, transparent);
    padding: var(--space-3) var(--space-4) calc(var(--space-5) + var(--safe-area-bottom));
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    animation: mobile-sheet-up var(--duration-base) var(--ease-out);
  }

  .mobile-sheet-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding-bottom: var(--space-1);
  }

  .mobile-sheet-title {
    font-family: var(--font-display);
    font-size: var(--text-lg);
    font-weight: 700;
    color: var(--text);
  }

  .mobile-sheet-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 44px;
    min-height: 44px;
    border: none;
    border-radius: var(--radius-md);
    background: var(--fill-1);
    color: var(--text);
    cursor: pointer;
  }

  .mobile-sheet-close:active {
    background: var(--fill-2);
  }

  .mobile-sheet-close:focus-visible {
    outline: var(--focus-ring);
    outline-offset: var(--focus-ring-offset);
  }

  .mobile-sheet-group {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  .mobile-sheet-section {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--text-dim);
    padding: 0 var(--space-2) var(--space-1);
  }

  .mobile-sheet-item {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: 48px;
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-lg);
    color: var(--text);
    text-decoration: none;
    font-size: var(--text-base);
    font-weight: 500;
    background: var(--surface);
    box-shadow: inset 0 0 0 var(--hairline) var(--content-border);
    transition: background var(--duration-fast) var(--ease-out);
  }

  .mobile-sheet-item:active {
    background: var(--fill-1);
  }

  .mobile-sheet-item.active {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
    font-weight: 600;
  }

  .mobile-sheet-item:focus-visible {
    outline: var(--focus-ring);
    outline-offset: -2px;
  }

  .mobile-sheet-item-label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @keyframes mobile-fade-in {
    from { opacity: 0; }
    to { opacity: 1; }
  }

  @keyframes mobile-sheet-up {
    from { transform: translateY(20px); opacity: 0; }
    to { transform: translateY(0); opacity: 1; }
  }

  @media (prefers-reduced-motion: reduce) {
    .mobile-sheet-backdrop,
    .mobile-sheet,
    .mobile-nav-tab,
    .mobile-sheet-item {
      animation: none;
      transition: none;
    }
  }
</style>
