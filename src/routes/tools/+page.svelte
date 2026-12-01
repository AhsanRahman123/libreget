<script lang="ts">
  import { page } from "$app/state";
  import { t } from "$lib/i18n";
  import { getCapabilities, isToolReady } from "$lib/stores/capabilities.svelte";
  import ToolTile from "$components/tools/ToolTile.svelte";
  import ToolsSearchBar from "$components/tools/ToolsSearchBar.svelte";
  import {
    CATEGORIES,
    buildIndex,
    search,
    toolHref,
    type PlatformFilter,
  } from "$lib/tools/catalog";

  const caps = $derived(getCapabilities());
  const toolsAvailable = $derived(caps.toolsPage || caps.toolsReady.length > 0);

  // `/tools?q=instagram` abre o hub já filtrado, para a paleta e para links.
  let query = $state(page.url.searchParams.get("q") ?? "");
  let filter = $state<PlatformFilter>("all");

  let allIndex = $derived(buildIndex((k) => $t(k) as string));
  let index = $derived(caps.toolsPage ? allIndex : allIndex.filter((e) => isToolReady(e.tool.id)));
  let browsing = $derived(query.trim() === "" && filter === "all");
  let groups = $derived(search(index, query, filter));
  let resultCount = $derived(groups.reduce((n, g) => n + g.tools.length, 0));
  let ready = $derived(index.filter((e) => e.tool.status !== "soon"));
  let categoryCounts = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const entry of index) {
      counts.set(entry.tool.category, (counts.get(entry.tool.category) ?? 0) + 1);
    }
    return counts;
  });
  let categories = $derived(
    [...CATEGORIES]
      .filter((c) => caps.toolsPage || (categoryCounts.get(c.id) ?? 0) > 0)
      .sort((a, b) => a.order - b.order),
  );

  const BATCH_SIZE = 24;
  let visibleReadyCount = $state(BATCH_SIZE);
  let visibleReady = $derived(ready.slice(0, visibleReadyCount));
  let sentinelEl = $state<HTMLElement | null>(null);

  $effect(() => {
    if (!browsing) {
      visibleReadyCount = BATCH_SIZE;
      return;
    }
    if (!sentinelEl || visibleReadyCount >= ready.length) return;

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries[0]?.isIntersecting) {
          visibleReadyCount = Math.min(ready.length, visibleReadyCount + BATCH_SIZE);
        }
      },
      { rootMargin: "400px" },
    );

    observer.observe(sentinelEl);
    return () => observer.disconnect();
  });

  function countLabel(n: number): string {
    return n === 1 ? ($t("tools.hub.tool_count_one") as string) : ($t("tools.hub.tool_count", { count: n }) as string);
  }
</script>

<section class="tools-hub">
  <header class="tools-head">
    <img src="/icons/explore-64.png" alt="" class="tools-hero-icon" width="56" height="56" draggable="false" />
    <div class="tools-identity">
      <h1>{$t("tools.hub.title")}</h1>
      <p class="tools-subtitle">{$t("tools.hub.subtitle")}</p>
    </div>
  </header>

  {#if !toolsAvailable}
    <div class="tools-empty">
      <img class="empty-state-art" src="/emoji/warning.png" alt="" width="72" height="72" />
      <h2>{$t("mobile.desktop_only_title")}</h2>
      <p>{$t("mobile.desktop_only_desc")}</p>
    </div>
  {:else}
  <ToolsSearchBar bind:query bind:filter autofocus resultCount={browsing ? undefined : resultCount} />

  {#if browsing}
    <div class="tools-section">
      <div class="section-header">
        <span class="section-header-title">{$t("tools.hub.categories")}</span>
      </div>
      <div class="tools-grid">
        {#each categories as cat (cat.id)}
          <ToolTile
            href="/tools/{cat.id}"
            label={$t(`tools.categories.${cat.id}.name`)}
            sublabel={countLabel(categoryCounts.get(cat.id) ?? 0)}
            icon={cat.icon}
            from={cat.from}
            to={cat.to}
            via={cat.via}
          />
        {/each}
      </div>
    </div>

    <div class="tools-section">
      <div class="section-header">
        <span class="section-header-title">{$t("tools.hub.ready_now")}</span>
      </div>
      <div class="tools-grid">
        {#each visibleReady as entry (entry.tool.id)}
          <ToolTile
            href={toolHref(entry.tool)}
            label={entry.name}
            icon={entry.tool.icon}
            from={entry.tool.from}
            to={entry.tool.to}
            via={entry.tool.via}
            platforms={entry.tool.platforms}
            status={entry.tool.status}
          />
        {/each}
      </div>
      {#if visibleReadyCount < ready.length}
        <div bind:this={sentinelEl} class="tools-sentinel" aria-hidden="true"></div>
      {/if}
    </div>
  {:else if groups.length === 0}
    <div class="tools-empty">
      <img class="empty-state-art" src="/emoji/magnifying_glass_tilted_left.png" alt="" width="96" height="96" />
      <h2>{$t("tools.hub.empty_title")}</h2>
      <p>{$t("tools.hub.empty_desc")}</p>
    </div>
  {:else}
    {#each groups as group (group.category.id)}
      <div class="tools-section">
        <div class="section-header">
          <span class="section-header-title">{$t(`tools.categories.${group.category.id}.name`)}</span>
          <a class="section-header-action" href="/tools/{group.category.id}">{$t("tools.hub.open_category")}</a>
        </div>
        <div class="tools-grid">
          {#each group.tools as entry (entry.tool.id)}
            <ToolTile
              href={toolHref(entry.tool)}
              label={entry.name}
              icon={entry.tool.icon}
              from={entry.tool.from}
              to={entry.tool.to}
              via={entry.tool.via}
              platforms={entry.tool.platforms}
              status={entry.tool.status}
            />
          {/each}
        </div>
      </div>
    {/each}
  {/if}
  {/if}
</section>

<style>
  .tools-hub {
    display: flex;
    flex-direction: column;
    gap: var(--space-6);
    width: 100%;
    max-width: 1040px;
    margin-inline: auto;
    padding: var(--space-4) var(--space-5) var(--space-9);
  }

  .tools-head {
    display: flex;
    align-items: center;
    gap: var(--space-4);
  }

  .tools-hero-icon {
    width: 56px;
    height: 56px;
    border-radius: 14px;
    object-fit: contain;
    flex-shrink: 0;
  }

  .tools-identity {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .tools-head h1 {
    margin: 0 0 var(--space-1);
    font-family: var(--font-display);
    font-size: var(--text-2xl);
    font-weight: 700;
    letter-spacing: var(--track-tight);
    color: var(--text);
  }

  .tools-subtitle {
    margin: 0;
    font-size: var(--text-base);
    color: var(--text-muted);
  }

  .tools-section {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .tools-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(148px, 1fr));
    gap: var(--space-2) var(--space-3);
  }

  .tools-empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-8) var(--space-4);
    text-align: center;
  }

  .tools-empty h2 {
    margin: var(--space-2) 0 0;
    font-size: var(--text-lg);
    font-weight: 600;
    color: var(--text);
  }

  .tools-empty p {
    margin: 0;
    font-size: var(--text-base);
    color: var(--text-muted);
  }

  .tools-sentinel {
    height: 1px;
    width: 100%;
    pointer-events: none;
  }

  @media (max-width: 680px) {
    .tools-hub {
      padding: var(--space-3) var(--space-3) var(--space-7);
    }
  }
</style>
