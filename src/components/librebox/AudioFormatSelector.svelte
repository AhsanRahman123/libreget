<script lang="ts">
  import { t } from "$lib/i18n";
  import { AUDIO_FORMAT_OPTIONS, type AudioFormat } from "$lib/home/download-plan";

  let { audioFormat = $bindable("opus" as AudioFormat) } = $props();
</script>

<div class="audio-format-group">
  <span class="audio-format-label">{$t('librebox.audio_format')}</span>
  <div class="audio-format-pills">
    {#each AUDIO_FORMAT_OPTIONS as opt (opt.value)}
      <button
        type="button"
        class="audio-format-pill"
        class:active={audioFormat === opt.value}
        aria-pressed={audioFormat === opt.value}
        onclick={() => { audioFormat = opt.value; }}
      >
        {$t(opt.labelKey)}
      </button>
    {/each}
  </div>
</div>

<style>
  .audio-format-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .audio-format-label {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--text-dim);
  }

  .audio-format-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .audio-format-pill {
    height: 26px;
    padding: 0 var(--space-3);
    font-size: var(--text-sm);
    font-weight: 500;
    color: var(--text-muted);
    background: var(--fill-1);
    border: none;
    border-radius: var(--radius-full);
    cursor: pointer;
    white-space: nowrap;
    transition: background var(--duration-fast) var(--ease-out), color var(--duration-fast) var(--ease-out), box-shadow var(--duration-fast) var(--ease-out);
  }

  .audio-format-pill.active {
    background: var(--accent-soft);
    color: var(--accent-hi);
    box-shadow: inset 0 0 0 var(--hairline) color-mix(in srgb, var(--accent) 40%, transparent);
  }

  @media (hover: hover) {
    .audio-format-pill:not(.active):hover {
      background: var(--fill-2);
      color: var(--text);
    }
  }

  .audio-format-pill:focus-visible {
    outline: var(--focus-ring);
    outline-offset: var(--focus-ring-offset);
  }
</style>
