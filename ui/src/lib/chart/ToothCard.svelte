<script lang="ts">
  import { chartEntryStatusLabel, sentenceWords } from '../labels';
  import { findingLabel, findingName } from './findingLabels';
  import type { FindingType } from './quickLine';
  import {
    digitRow,
    IMAGES_FAILED,
    IMAGES_TITLE,
    NOTHING_FOR_TOOTH,
    OPEN_FILE_LABEL,
    RADIOGRAPH_NOTICE,
    stepRow,
    type ImageRow,
  } from './toothCard';

  type Row = {
    id: string;
    date: string;
    kind: string;
    status: string;
    surfaces?: string | null;
    provider: string | null;
  };

  type Props = {
    x: number;
    y: number;
    tooth: string;
    rows: Row[];
    images: ImageRow[];
    imagesState: 'loading' | 'ready' | 'failed';
    onselect: (id: string) => void;
    onclose: () => void;
  };

  const EDGE = 8;
  const CARD_WIDTH = 420;
  const CARD_HEIGHT = 480;

  let { x, y, tooth, rows, images, imagesState, onselect, onclose }: Props = $props();
  let index = $state(0);
  let viewing = $state<ImageRow | null>(null);
  let panelEl = $state<HTMLDivElement | null>(null);
  let linkEl = $state<HTMLAnchorElement | null>(null);

  const total = $derived(rows.length + images.length);
  let windowWidth = $state(window.innerWidth);
  let windowHeight = $state(window.innerHeight);
  const maxHeight = $derived(Math.min(CARD_HEIGHT, windowHeight - 2 * EDGE));
  const left = $derived(Math.max(EDGE, Math.min(x, windowWidth - EDGE - CARD_WIDTH)));
  const top = $derived(Math.max(EDGE, Math.min(y, windowHeight - EDGE - maxHeight)));

  $effect(() => {
    panelEl?.focus();
  });

  $effect(() => {
    index;
    maxHeight;
    panelEl?.querySelector('[data-active="true"]')?.scrollIntoView({ block: 'nearest' });
  });

  function kindLabel(kind: string): string {
    if (findingLabel(kind as FindingType) !== undefined) return findingName(kind as FindingType);
    if (kind.includes('_')) return sentenceWords(kind);
    return kind;
  }

  function kindText(row: Row): string {
    const base = kindLabel(row.kind);
    if (row.surfaces) return `${base} ${row.surfaces}`;
    return base;
  }

  function activate(position: number) {
    const entry = rows[position];
    if (entry) {
      onselect(entry.id);
      return;
    }
    const image = images[position - rows.length];
    if (image) viewing = image;
  }

  function onPanelKey(event: KeyboardEvent) {
    if (event.altKey || event.metaKey || event.ctrlKey) return;
    const key = event.key;
    if (key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (viewing !== null) viewing = null;
      else onclose();
      return;
    }
    if (key === 'Delete' || key === 'Backspace') {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (viewing !== null) {
      if (key === 'Enter') {
        event.preventDefault();
        event.stopPropagation();
        linkEl?.click();
      }
      return;
    }
    const delta = key === 'ArrowDown' || key === 'ArrowRight' ? 1 : key === 'ArrowUp' || key === 'ArrowLeft' ? -1 : 0;
    if (delta !== 0) {
      event.preventDefault();
      event.stopPropagation();
      index = stepRow(index, total, delta);
      return;
    }
    const digit = digitRow(key, total);
    if (digit !== null) {
      event.preventDefault();
      event.stopPropagation();
      index = digit;
      return;
    }
    if (key === 'Enter') {
      event.preventDefault();
      event.stopPropagation();
      activate(index);
    }
  }

  function digitLabel(position: number): string {
    return position < 9 ? String(position + 1) : '';
  }
</script>

<svelte:window bind:innerWidth={windowWidth} bind:innerHeight={windowHeight} />
<button type="button" class="scrim" aria-label="Close tooth card" onclick={onclose}></button>
<div
  class="panel"
  role="dialog"
  tabindex="0"
  aria-label={`Tooth ${tooth}`}
  data-testid="tooth-card"
  data-tooth={tooth}
  style:left="{left}px"
  style:top="{top}px"
  style:max-height="{maxHeight}px"
  bind:this={panelEl}
  onkeydown={onPanelKey}
  data-keeps-focus
>
  {#if viewing !== null}
    <div class="viewer" data-testid="tooth-card-viewer" data-document-id={viewing.id}>
      <p class="caption">{viewing.text}</p>
      {#if viewing.radiograph}
        <p class="notice" data-testid="tooth-card-radiograph-notice">{RADIOGRAPH_NOTICE}</p>
      {/if}
      {#if viewing.showsInline}
        <img src={viewing.url} alt={viewing.text} data-testid="tooth-card-image" />
      {:else}
        <a
          href={viewing.url}
          target="_blank"
          rel="noopener noreferrer"
          data-testid="tooth-card-open-file"
          bind:this={linkEl}>{OPEN_FILE_LABEL}</a
        >
      {/if}
    </div>
  {:else}
    {#each rows as row, i (row.id)}
      <button
        type="button"
        class="row"
        data-testid="tooth-card-row"
        data-id={row.id}
        data-date={row.date}
        data-kind={row.kind}
        data-status={row.status}
        data-surfaces={row.surfaces ?? ''}
        data-provider={row.provider ?? ''}
        data-active={i === index ? 'true' : 'false'}
        aria-current={i === index}
        onclick={() => onselect(row.id)}
      >
        <span class="digit">{digitLabel(i)}</span>
        <span class="date">{row.date}</span>
        <span class="kind">{kindText(row)}</span>
        <span class="status">{chartEntryStatusLabel(row.status)}</span>
        {#if row.provider}
          <span class="provider">{row.provider}</span>
        {/if}
      </button>
    {/each}
    {#if images.length > 0 || imagesState !== 'ready'}
      <h2 class="section" data-testid="tooth-card-images-title">{IMAGES_TITLE}</h2>
    {/if}
    {#each images as image, i (image.id)}
      {@const position = rows.length + i}
      <button
        type="button"
        class="row image"
        data-testid="tooth-card-image-row"
        data-id={image.id}
        data-active={position === index ? 'true' : 'false'}
        aria-current={position === index}
        onclick={() => {
          index = position;
          viewing = image;
        }}
      >
        <span class="digit">{digitLabel(position)}</span>
        <span class="text">{image.text}</span>
      </button>
    {/each}
    {#if imagesState === 'failed'}
      <p class="note" data-testid="tooth-card-images-failed">{IMAGES_FAILED}</p>
    {/if}
    {#if total === 0 && imagesState === 'ready'}
      <p class="note" data-testid="tooth-card-empty">{NOTHING_FOR_TOOTH}</p>
    {/if}
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    z-index: 6;
    inset: 0;
    margin: 0;
    padding: 0;
    border: 0;
    background: transparent;
    cursor: default;
  }

  .panel {
    position: fixed;
    z-index: 7;
    display: flex;
    flex-direction: column;
    box-sizing: border-box;
    min-width: 280px;
    max-width: calc(100vw - 16px);
    overflow: auto;
    padding: 4px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .panel:focus {
    outline: none;
  }

  .row {
    display: grid;
    grid-template-columns: 14px 92px 1fr auto auto;
    gap: 8px;
    align-items: center;
    min-height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: 12px;
    font-weight: 600;
    text-align: left;
  }

  .row.image {
    grid-template-columns: 14px 1fr;
  }

  .row[data-active='true'] {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .digit {
    color: var(--secondary);
    font-family: var(--font-mono);
    font-weight: 500;
  }

  .date,
  .kind,
  .status,
  .provider,
  .text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .date {
    font-variant-numeric: tabular-nums;
  }

  .status,
  .provider {
    color: var(--secondary);
    font-weight: 500;
  }

  .section {
    margin: 6px 10px 2px;
    color: var(--secondary);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .note,
  .caption {
    margin: 4px 10px;
    color: var(--secondary);
    font-size: 12px;
  }

  .viewer {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 6px;
    min-height: 0;
  }

  .viewer .caption {
    margin: 0;
    color: var(--ink);
    font-weight: 600;
  }

  .notice {
    margin: 0;
    color: var(--planned-ink);
    font-size: 12px;
    font-weight: 700;
  }

  img {
    display: block;
    max-width: 100%;
    max-height: 60vh;
    object-fit: contain;
  }

  a {
    color: var(--accent-ink);
    font-size: 13px;
    font-weight: 600;
  }
</style>
