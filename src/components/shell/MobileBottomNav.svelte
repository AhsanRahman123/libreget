<script lang="ts">
  import { page } from "$app/state";
  import { t } from "$lib/i18n";
  import { isAndroid } from "$lib/platform";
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

  const android = isAndroid();
  let moreOpen = $state(false);
  let updateInfo = $derived(getUpdateInfo());

  const TAB_VECTORS: Record<string, string> = {
    home: "M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6h-5v6H4a1 1 0 0 1-1-1z",
    downloads: "M12 4v11m0 0-4.5-4.5M12 15l4.5-4.5M4 19h16",
    courses: "M4 5.5A2.5 2.5 0 0 1 6.5 3H20v16H6.5A2.5 2.5 0 0 0 4 21.5z",
    tools: "M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z",
    nami: "M12 3c4.97 0 9 3.58 9 8s-4.03 8-9 8a9.86 9.86 0 0 1-4.3-.98L3 20l1.42-3.79C3.52 14.87 3 13.01 3 11c0-4.42 4.03-8 9-8z",
    settings: "M12 15.5a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1.08-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.08A1.65 1.65 0 0 0 10 3.09V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.08a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z",
  };

  let tabItems = $derived.by(() => {
    if (!android) return primaryNav;
    const items: NavItem[] = [...primaryNav];
    const courses = pluginNav.find((p) => p.href === "/courses");
    if (courses && !items.some((i) => i.href === "/courses")) {
      items.push(courses);
    }
    const settingsItem = appNav.find((a) => a.href === "/settings");
    if (settingsItem && !items.some((i) => i.href === "/settings")) {
      items.push(settingsItem);
    }
    return items.slice(0, 4);
  });

  let barHrefSet = $derived(new Set(tabItems.map((i) => i.href)));
  let sheetAppNav = $derived(android ? appNav.filter((i) => !barHrefSet.has(i.href)) : appNav);
  let sheetPluginNav = $derived(android ? pluginNav.filter((i) => !barHrefSet.has(i.href)) : pluginNav);
  let secondaryItems = $derived([...sheetAppNav, ...sheetPluginNav]);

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
  {#each tabItems as item (item.href)}
    {@const title = itemTitle(item)}
    {@const active = isActive(item.href)}
    {@const vectorPath = TAB_VECTORS[item.icon] ?? item.iconSvg ?? TAB_VECTORS.home}
    <a
      href={item.href}
      class="mobile-nav-tab"
      class:active
      aria-label={item.badge === "downloads" && badgeCount > 0 ? `${title} (${badgeLabel})` : title}
      title={title}
      aria-current={active ? "page" : undefined}
    >
      <span class="mobile-nav-icon-wrap">
        <svg
          viewBox="0 0 24 24"
          width="24"
          height="24"
          fill="none"
          stroke="currentColor"
          stroke-width={active ? "2.1" : "1.8"}
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d={vectorPath} />
        </svg>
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
    title={$t("nav.more")}
  >
    <span class="mobile-nav-icon-wrap">
      <svg
        viewBox="0 0 24 24"
        width="24"
        height="24"
        fill="none"
        stroke="currentColor"
        stroke-width="1.9"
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

      {#if sheetAppNav.length > 0}
        <div class="mobile-sheet-group">
          <div class="mobile-sheet-section">{$t("nav.section_app")}</div>
          {#each sheetAppNav as item (item.href)}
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
      {/if}

      {#if sheetPluginNav.length > 0}
        <div class="mobile-sheet-group">
          <div class="mobile-sheet-section">{$t("nav.section_plugins")}</div>
          {#each sheetPluginNav as item (item.href)}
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
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    align-items: center;
    gap: 4px;
    min-height: calc(58px + var(--safe-area-bottom));
    padding: var(--space-1) var(--space-2) calc(var(--space-1) + var(--safe-area-bottom));
    background: var(--sidebar-bg);
    border-top: var(--hairline) solid var(--separator);
    flex-shrink: 0;
    z-index: 40;
    user-select: none;
  }

  @media (max-width: 680px) {
    .mobile-bottom-nav {
      display: grid;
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
    color: var(--text);
    font-weight: 600;
  }

  .mobile-nav-tab.active .mobile-nav-icon-wrap {
    background: var(--accent-soft);
    color: var(--text);
    border-radius: var(--radius-full);
    width: 44px;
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
