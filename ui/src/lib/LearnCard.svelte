<script lang="ts">
  import { FOUR_KEY_FLOOR, QUICKLINE_EXAMPLES } from './learnContent';

  type TabId = 'start' | 'quickline';

  type Props = {
    onclose: () => void;
    onrunroute: (route: string) => void;
  };

  let { onclose, onrunroute }: Props = $props();

  let tab = $state<TabId>('start');

  function onWindowKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onclose();
    }
  }
</script>

<svelte:window onkeydowncapture={onWindowKeyDown} />

<div
  class="scrim"
  role="presentation"
  onclick={(event) => {
    if (event.target === event.currentTarget) onclose();
  }}
>
  <div
    class="modal"
    role="dialog"
    aria-modal="true"
    aria-label="Learn Prakari"
    data-testid="learn-card"
  >
    <header class="head">
      <div>
        <h2 class="title">Learn Prakari</h2>
        <p class="subtitle">Master the four-key floor first—discover everything else as you work.</p>
      </div>
      <button type="button" class="btn" data-testid="learn-close" onclick={onclose}>Done</button>
    </header>

    <div class="tabs" role="tablist" aria-label="Learn sections">
      <button
        type="button"
        role="tab"
        class="tab"
        class:active={tab === 'start'}
        aria-selected={tab === 'start'}
        data-testid="learn-tab-start"
        onclick={() => (tab = 'start')}
      >
        Start here
      </button>
      <button
        type="button"
        role="tab"
        class="tab"
        class:active={tab === 'quickline'}
        aria-selected={tab === 'quickline'}
        data-testid="learn-tab-quickline"
        onclick={() => (tab = 'quickline')}
      >
        Quick Line grammar
      </button>
    </div>

    <div class="body">
      {#if tab === 'start'}
        <section class="section">
          <h3 class="section-title">The Four-Key Floor</h3>
          <div class="floor-grid">
            {#each FOUR_KEY_FLOOR as item (item.keys)}
              <div class="floor-card">
                <kbd class="floor-kbd">{item.keys}</kbd>
                <strong class="floor-name">{item.title}</strong>
                <p class="floor-detail">{item.detail}</p>
              </div>
            {/each}
          </div>
        </section>

        <section class="section">
          <h3 class="section-title">How each screen works</h3>
          <ul class="tips">
            <li><strong>Schedule:</strong> Start typing a patient's name to highlight and hit <kbd>Enter</kbd> to open—or tap a column number (<kbd>1</kbd>–<kbd>9</kbd>) then card number to jump directly. Use <kbd>←</kbd><kbd>→</kbd> for days and <kbd>↑</kbd><kbd>↓</kbd> to scroll hours.</li>
            <li><strong>Chart:</strong> Click a tooth to see its newest-first radiographs on the right and filter the Progress timeline below. Press <kbd>P</kbd> to toggle Perio, or type directly into Quick Line.</li>
            <li><strong>Quick macros:</strong> Press <kbd>\</kbd> then <kbd>1</kbd>–<kbd>9</kbd> on Schedule, Chart, or Perio to trigger your custom buttons without Shift.</li>
          </ul>
        </section>
      {:else}
        <section class="section">
          <h3 class="section-title">One predictable formula</h3>
          <p class="formula"><code>[tooth] [status: p / d / e] [procedure or finding] [surfaces] [material]</code></p>
          <p class="note">Press <kbd>⌘?</kbd> while typing in Quick Line to see valid next tokens and click to insert.</p>
          <div class="examples">
            {#each QUICKLINE_EXAMPLES as example (example.command)}
              <div class="example-row">
                <code class="example-cmd">{example.command}</code>
                <span class="example-desc">{example.meaning}</span>
              </div>
            {/each}
          </div>
        </section>
        <div class="inline-action">
          <button
            type="button"
            class="btn primary"
            onclick={() => onrunroute('setup.quick_buttons')}
          >
            Customize \1–\9 Quick Buttons
          </button>
        </div>
      {/if}
    </div>

    <footer class="foot">
      <span class="foot-hint">Open anytime with <kbd>Space</kbd> <kbd>s</kbd> <kbd>h</kbd> or from <kbd>?</kbd> · Press <kbd>Esc</kbd> to close</span>
    </footer>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    z-index: 45;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--space-4);
    background: color-mix(in srgb, var(--ink) 45%, transparent);
  }

  .modal {
    width: min(720px, 100%);
    max-height: 85vh;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-4);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .title {
    margin: 0;
    font-size: var(--text-lg);
    font-weight: 700;
  }

  .subtitle {
    margin: var(--space-1) 0 0;
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .tabs {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
    padding-bottom: var(--space-2);
    border-bottom: 1px solid var(--hairline);
  }

  .tab {
    height: 28px;
    padding: 0 var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--secondary);
    font: inherit;
    font-size: var(--text-sm);
    font-weight: 600;
    cursor: pointer;
  }

  .tab.active {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .section {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .section-title {
    margin: 0;
    font-size: var(--text-xs);
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .floor-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
    gap: var(--space-2);
  }

  .floor-card {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--ground);
  }

  .floor-kbd {
    align-self: flex-start;
    padding: 2px 6px;
    border: 1px solid var(--accent-line);
    border-radius: 5px;
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 700;
  }

  .floor-name {
    font-size: var(--text-sm);
    color: var(--ink);
  }

  .floor-detail {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--secondary);
    line-height: 1.4;
  }

  .tips {
    margin: 0;
    padding-left: var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    font-size: var(--text-sm);
    color: var(--secondary);
    line-height: 1.45;
  }

  .tips strong {
    color: var(--ink);
  }

  .formula {
    margin: 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--ground);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    color: var(--ink);
  }

  .note {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .examples {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    overflow: hidden;
  }

  .example-row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border-bottom: 1px solid var(--hairline);
    background: var(--surface);
  }

  .example-row:last-child {
    border-bottom: 0;
  }

  .example-cmd {
    flex: 0 0 130px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 700;
    color: var(--accent-ink);
  }

  .example-desc {
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .inline-action {
    display: flex;
  }

  .tips kbd,
  .note kbd,
  .foot-hint kbd {
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .btn {
    flex: none;
    height: 28px;
    padding: 0 var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .btn.primary {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .foot {
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
  }

  .foot-hint {
    font-size: var(--text-xs);
    color: var(--muted);
  }
</style>
