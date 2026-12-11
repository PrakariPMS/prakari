<script lang="ts">
  import type { Snippet } from 'svelte';

  type Props = {
    testid: string;
    ariaLabel: string;
    onclose: () => void;
    title?: string;
    titleTestid?: string;
    width?: string;
    zIndex?: number;
    variant?: 'dialog' | 'centered' | 'drawer';
    layout?: 'scroll' | 'flex' | 'flush' | 'modal';
    headAlign?: 'start' | 'center';
    layerPadding?: string;
    panelPadding?: string;
    panelMaxHeight?: string;
    modal?: boolean;
    printable?: boolean;
    printHost?: boolean;
    printStatementOnly?: boolean;
    closeDisabled?: boolean;
    hideClose?: boolean;
    phase?: string;
    drilled?: boolean;
    panelEl?: HTMLDivElement | null;
    heading?: Snippet;
    headerActions?: Snippet;
    children: Snippet;
    footer?: Snippet;
  };

  let {
    testid,
    ariaLabel,
    onclose,
    title,
    titleTestid,
    width,
    zIndex,
    variant = 'dialog',
    layout = 'scroll',
    headAlign,
    layerPadding,
    panelPadding,
    panelMaxHeight,
    modal = false,
    printable = false,
    printHost = false,
    printStatementOnly = false,
    closeDisabled = false,
    hideClose = false,
    phase,
    drilled,
    panelEl = $bindable(null),
    heading,
    headerActions,
    children,
    footer,
  }: Props = $props();
</script>

<div
  class="layer"
  class:centered={variant === 'centered'}
  class:drawer-layer={variant === 'drawer'}
  class:printable
  data-testid={testid}
  data-print-host={printHost ? '' : undefined}
  data-phase={phase}
  data-drilled={drilled}
  role="dialog"
  aria-modal={modal ? 'true' : undefined}
  aria-label={ariaLabel}
  style:--overlay-width={width}
  style:--overlay-z={zIndex}
  style:--overlay-layer-pad={layerPadding}
  style:--overlay-panel-pad={panelPadding}
  style:--overlay-max-h={panelMaxHeight}
>
  <button
    class="scrim"
    type="button"
    aria-label="Close"
    disabled={closeDisabled}
    onclick={onclose}
  ></button>
  <div
    class="panel overlay-panel"
    class:flex-panel={layout === 'flex'}
    class:flush-panel={layout === 'flush'}
    class:modal-panel={layout === 'modal'}
    class:drawer-panel={variant === 'drawer'}
    class:statement-only-print={printStatementOnly}
    bind:this={panelEl}
  >
    <div
      class="head"
      class:head-center={headAlign === 'center'}
      class:head-start-align={headAlign === 'start'}
    >
      <div class="head-title-slot">
        {#if heading}
          {@render heading()}
        {:else if title !== undefined}
          <h2 data-testid={titleTestid}>{title}</h2>
        {/if}
      </div>
      {#if headerActions || !hideClose}
        <div class="head-actions">
          {#if headerActions}
            {@render headerActions()}
          {/if}
          {#if !hideClose}
            <button
              class="close"
              type="button"
              aria-label="Close"
              disabled={closeDisabled}
              onclick={onclose}
            >
              ×
            </button>
          {/if}
        </div>
      {/if}
    </div>
    {@render children()}
    {#if footer}
      {@render footer()}
    {/if}
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: var(--overlay-z, 40);
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: var(--overlay-layer-pad, 8vh 16px 16px);
  }

  .layer.centered {
    align-items: center;
    padding: var(--overlay-layer-pad, var(--space-4));
  }

  .layer.drawer-layer {
    justify-content: flex-end;
    align-items: stretch;
    padding: 0;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: color-mix(in srgb, var(--ink) 35%, transparent);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(var(--overlay-width, 880px), 100%);
    max-height: var(--overlay-max-h, calc(100vh - 12vh - 16px));
    overflow: auto;
    padding: var(--overlay-panel-pad, 0 16px 16px);
    background: var(--surface);
    color: var(--ink);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    font-size: var(--text-base);
  }

  .panel.flex-panel {
    max-height: var(--overlay-max-h, calc(100vh - 8vh - 80px));
    overflow: hidden;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--overlay-panel-pad, var(--space-4));
  }

  .panel.flush-panel {
    width: min(var(--overlay-width, 1040px), 94vw);
    max-height: var(--overlay-max-h, 88vh);
    overflow: hidden;
    display: flex;
    flex-direction: column;
    padding: 0;
  }

  .panel.modal-panel {
    max-height: var(--overlay-max-h, 85vh);
    overflow: hidden;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--overlay-panel-pad, var(--space-4));
  }

  .panel.drawer-panel {
    width: min(var(--overlay-width, 560px), 100%);
    height: 100vh;
    max-height: 100vh;
    border-radius: 0;
    border: 0;
    border-left: 1px solid var(--hairline);
    padding: var(--overlay-panel-pad, 16px);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 0 8px;
  }

  .head.head-center {
    align-items: center;
  }

  .head.head-start-align {
    align-items: flex-start;
  }

  .flex-panel > .head,
  .modal-panel > .head,
  .drawer-panel > .head {
    padding: 0;
  }

  .flush-panel > .head {
    align-items: center;
    padding: 14px 18px;
    border-bottom: 1px solid var(--hairline);
  }

  .head-title-slot {
    min-width: 0;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .close {
    width: 32px;
    height: 32px;
    flex-shrink: 0;
    border: 0;
    border-radius: var(--radius-card);
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-xl);
    line-height: 1;
  }

  .close:hover:not(:disabled) {
    background: var(--hover);
  }

  .close:disabled {
    opacity: 0.45;
    cursor: default;
  }

  @media print {
    :global(.app-shell:has(> [data-print-host]) > :not([data-print-host])),
    :global(.app-shell:has(> [data-testid='daysheet-card']) > :not([data-testid='daysheet-card'])) {
      display: none;
    }

    .layer.printable {
      position: static;
      padding: 0;
    }

    .layer.printable .scrim,
    .layer.printable .close,
    .layer.printable .head-actions,
    .layer.printable :global(.keys),
    .layer.printable :global(.print-hide) {
      display: none;
    }

    .layer.printable .panel {
      width: 100%;
      max-height: none;
      overflow: visible;
      border: 0;
      box-shadow: none;
      padding: 0;
    }

    .layer.printable .panel.statement-only-print > :global(:not([data-testid='statement'])) {
      display: none;
    }

    .layer.printable :global(tr.highlighted td) {
      background: transparent;
    }
  }
</style>
