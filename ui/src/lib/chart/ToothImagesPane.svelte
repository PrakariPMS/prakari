<script lang="ts">
  import { IMAGES_FAILED, OPEN_FILE_LABEL } from './toothCard';
  import { RADIOGRAPH_NOTICE, type ToothImageItem } from './toothImages';

  type Props = {
    teeth: readonly string[];
    images: readonly ToothImageItem[];
    status: 'loading' | 'ready' | 'failed';
    onclose: () => void;
  };

  let { teeth, images, status, onclose }: Props = $props();
  let expanded = $state<ToothImageItem | null>(null);

  const heading = $derived(
    teeth.length === 1 ? `Tooth #${teeth[0]}` : `Teeth ${teeth.map((t) => `#${t}`).join(', ')}`,
  );

  const countLabel = $derived(
    status === 'loading'
      ? 'Loading…'
      : images.length === 0
        ? 'No images'
        : images.length === 1
          ? '1 image'
          : `${images.length} images`,
  );

  function onWindowKeyDown(event: KeyboardEvent) {
    if (expanded !== null && event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      expanded = null;
    }
  }
</script>

<svelte:window onkeydowncapture={onWindowKeyDown} />

<aside class="pane" aria-label={`Images for ${heading}`} data-testid="tooth-images-pane">
  <header class="pane-head">
    <h2 class="pane-title">{heading}</h2>
    <div class="pane-head-end">
      <span class="pane-count" data-testid="tooth-images-count">{countLabel}</span>
      <button
        type="button"
        class="pane-close"
        aria-label="Close images"
        data-testid="tooth-images-close"
        onclick={onclose}
      >
        ×
      </button>
    </div>
  </header>

  <div class="pane-scroll">
    {#if status === 'loading'}
      <p class="empty" data-testid="tooth-images-loading">Loading images…</p>
    {:else if status === 'failed'}
      <p class="empty" data-testid="tooth-images-failed">{IMAGES_FAILED}</p>
    {:else if images.length === 0}
      <p class="empty" data-testid="tooth-images-empty">No images filed for {heading.toLowerCase()}.</p>
    {:else}
      {#each images as image (image.id)}
        <article class="card" data-testid="tooth-image-card" data-document-id={image.id}>
          {#if image.showsInline}
            <button
              type="button"
              class="thumb-btn"
              aria-label={`Inspect ${image.caption}`}
              onclick={() => (expanded = image)}
            >
              <img src={image.url} alt={image.caption} loading="lazy" />
            </button>
          {:else}
            <a
              class="file-link"
              href={image.url}
              target="_blank"
              rel="noopener noreferrer"
            >
              {OPEN_FILE_LABEL} · {image.kindLabel}
            </a>
          {/if}
          <div class="meta">
            <div class="meta-top">
              <span class="kind">{image.kindLabel}</span>
              {#if image.dateLabel}
                <span class="date">{image.dateLabel}</span>
              {/if}
            </div>
            {#if image.providerName}
              <p class="provider">{image.providerName}</p>
            {/if}
            {#if image.radiograph}
              <p class="notice">{RADIOGRAPH_NOTICE}</p>
            {/if}
          </div>
        </article>
      {/each}
    {/if}
  </div>
</aside>

{#if expanded !== null}
  <div
    class="lightbox-scrim"
    role="presentation"
    onclick={(event) => {
      if (event.target === event.currentTarget) expanded = null;
    }}
  >
    <div
      class="lightbox"
      role="dialog"
      aria-label={expanded.caption}
      data-testid="tooth-image-lightbox"
      tabindex="-1"
    >
      <header class="lightbox-head">
        <div>
          <p class="lightbox-caption">{expanded.caption}</p>
          {#if expanded.radiograph}
            <p class="notice">{RADIOGRAPH_NOTICE}</p>
          {/if}
        </div>
        <div class="lightbox-actions">
          <a href={expanded.url} target="_blank" rel="noopener noreferrer" class="lightbox-open">{OPEN_FILE_LABEL}</a>
          <button type="button" class="lightbox-close" onclick={() => (expanded = null)}>Close</button>
        </div>
      </header>
      <div class="lightbox-body">
        <img src={expanded.url} alt={expanded.caption} />
      </div>
    </div>
  </div>
{/if}

<style>
  .pane {
    flex: 1 1 100%;
    width: 100%;
    min-width: 220px;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border-left: 1px solid var(--hairline);
    background: var(--surface);
  }

  .pane-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-3);
    border-bottom: 1px solid var(--hairline);
  }

  .pane-head-end {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .pane-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--secondary);
    font-size: var(--text-lg);
    line-height: 1;
    cursor: pointer;
  }

  .pane-close:hover {
    border-color: var(--accent);
    color: var(--ink);
  }

  @media (any-pointer: coarse) {
    .pane-close {
      width: 28px;
      height: 28px;
    }
  }

  .pane-title {
    margin: 0;
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 700;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pane-count {
    flex: none;
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .pane-scroll {
    flex: 1 1 0;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-3) var(--space-3);
  }

  .empty {
    margin: var(--space-3) 0;
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 1.4;
  }

  .card {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--ground);
    overflow: hidden;
  }

  .thumb-btn {
    display: block;
    width: 100%;
    padding: 0;
    border: 0;
    background: var(--stage);
    cursor: zoom-in;
  }

  .thumb-btn img {
    display: block;
    width: 100%;
    max-height: 170px;
    object-fit: contain;
  }

  .file-link {
    display: block;
    padding: var(--space-3);
    color: var(--accent-ink);
    font-size: var(--text-xs);
    font-weight: 600;
    text-decoration: none;
  }

  .file-link:hover {
    text-decoration: underline;
  }

  .meta {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: var(--space-2);
    border-top: 1px solid var(--hairline);
    background: var(--surface);
  }

  .meta-top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .kind {
    color: var(--ink);
    font-size: var(--text-xs);
    font-weight: 700;
  }

  .date {
    color: var(--secondary);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .provider {
    margin: 0;
    color: var(--secondary);
    font-size: var(--text-xs);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .notice {
    margin: 2px 0 0;
    color: var(--planned-ink);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .lightbox-scrim {
    position: fixed;
    z-index: 20;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--space-4);
    background: color-mix(in srgb, var(--ink) 55%, transparent);
  }

  .lightbox {
    display: flex;
    flex-direction: column;
    max-width: 90vw;
    max-height: 90vh;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    background: var(--surface);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .lightbox-head {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4);
    border-bottom: 1px solid var(--hairline);
  }

  .lightbox-caption {
    margin: 0;
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 700;
  }

  .lightbox-actions {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .lightbox-open {
    color: var(--accent-ink);
    font-size: var(--text-xs);
    font-weight: 600;
    text-decoration: none;
  }

  .lightbox-open:hover {
    text-decoration: underline;
  }

  .lightbox-close {
    height: 26px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .lightbox-body {
    flex: 1 1 0;
    min-height: 0;
    overflow: auto;
    padding: var(--space-3);
    background: var(--stage);
  }

  .lightbox-body img {
    display: block;
    max-width: 100%;
    max-height: 75vh;
    margin: 0 auto;
    object-fit: contain;
  }

  @media (max-width: 767px) {
    .pane {
      flex: none;
      min-width: 0;
      max-height: 240px;
      border-left: 0;
      border-top: 1px solid var(--hairline);
    }
  }
</style>
