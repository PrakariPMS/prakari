<script lang="ts">
  import type { KeyHintItem, ViewKeyHints } from './keyHints';

  type Props = {
    hints: ViewKeyHints;
    onchoose: (item: KeyHintItem) => void;
    onclose: () => void;
  };

  let { hints, onchoose, onclose }: Props = $props();
</script>

<div class="hints-layer">
  <button type="button" class="scrim" aria-label="Close key hints" onclick={onclose}></button>
  <div
    class="hints-panel"
    role="dialog"
    aria-label={hints.title}
    data-testid="key-hints"
  >
    <header class="hints-head">
      <h2>{hints.title}</h2>
      <div class="hints-meta">
        <span class="dismiss-hint"><kbd>Esc</kbd> or <kbd>⌘?</kbd> to close</span>
        <button type="button" class="close" aria-label="Close key hints" onclick={onclose}>×</button>
      </div>
    </header>
    <div class="hints-body">
      {#each hints.sections as section (section.heading)}
        <section class="hints-section">
          <h3>{section.heading}</h3>
          <div class="hints-grid">
            {#each section.items as item (item.id)}
              {#if item.route !== undefined}
                <button
                  type="button"
                  class="hint-item actionable"
                  data-testid="key-hint-item"
                  data-route={item.route}
                  onclick={() => onchoose(item)}
                >
                  <kbd class="chord">{item.chord}</kbd>
                  <span class="label">{item.label}</span>
                </button>
              {:else}
                <div class="hint-item" data-testid="key-hint-item">
                  <kbd class="chord">{item.chord}</kbd>
                  <span class="label">{item.label}</span>
                </div>
              {/if}
            {/each}
          </div>
        </section>
      {/each}
    </div>
  </div>
</div>

<style>
  .hints-layer {
    position: fixed;
    inset: 0;
    z-index: 45;
    display: flex;
    justify-content: center;
    align-items: flex-end;
    padding: var(--space-4) var(--space-4) calc(var(--command-bar-offset, 52px) + var(--space-3));
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: transparent;
    cursor: default;
  }

  .hints-panel {
    position: relative;
    z-index: 1;
    width: min(860px, 100%);
    max-height: 62vh;
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    color: var(--ink);
  }

  .hints-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4) var(--space-2);
    border-bottom: 1px solid var(--hairline);
  }

  h2 {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 650;
    color: var(--ink);
  }

  .hints-meta {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }

  .dismiss-hint {
    font-size: var(--text-xs);
    color: var(--muted);
  }

  .close {
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--secondary);
    font-size: var(--text-lg);
    line-height: 1;
    cursor: pointer;
  }

  .close:hover {
    background: var(--ground);
  }

  .hints-body {
    overflow-y: auto;
    padding: var(--space-2) var(--space-4) var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .hints-section h3 {
    margin: 0 0 var(--space-2);
    font-size: var(--text-xs);
    font-weight: 650;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .hints-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: var(--space-1) var(--space-3);
  }

  .hint-item {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font: inherit;
    font-size: var(--text-sm);
    text-align: left;
  }

  .hint-item.actionable {
    cursor: pointer;
  }

  .hint-item.actionable:hover {
    background: var(--accent-soft);
  }

  .chord {
    flex: none;
    min-width: 1.6rem;
    padding: 1px 6px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    text-align: center;
    color: var(--ink);
  }

  .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  kbd {
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }
</style>
