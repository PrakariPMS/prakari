<script lang="ts">
  import type { QuickButton } from '../chart/quickButtons';
  import { FOUR_KEY_FLOOR, filterQuickButtonKeyItems } from '../learnContent';
  import type { KeyGroup } from './model';

  type Props = {
    groups: KeyGroup[];
    filter: string;
    highlighted: string | null;
    quickButtons?: readonly QuickButton[];
    onchoose: (id: string) => void;
    onpickquickbutton?: (button: QuickButton) => void;
    onlearn?: () => void;
    onclose: () => void;
  };

  let {
    groups,
    filter,
    highlighted,
    quickButtons = [],
    onchoose,
    onpickquickbutton,
    onlearn,
    onclose,
  }: Props = $props();
  let field = $state<HTMLInputElement | null>(null);

  const matchingQuickButtons = $derived(filterQuickButtonKeyItems(quickButtons, filter));

  $effect(() => {
    field?.focus();
  });

  $effect(() => {
    if (highlighted === null) return;
    document.getElementById('key-binding-' + highlighted)?.scrollIntoView({ block: 'nearest' });
  });
</script>

<div class="layer">
  <button type="button" class="scrim" aria-label="Close keybindings" onclick={onclose}></button>
  <div class="panel" role="dialog" aria-modal="true" aria-label="Keybindings" data-testid="key-list" tabindex="-1">
    <header class="head">
      <h2>Keybindings</h2>
      <div class="head-actions">
        {#if onlearn}
          <button type="button" class="learn-btn" data-testid="key-list-learn" onclick={onlearn}>
            Learn Prakari
          </button>
        {/if}
        <button type="button" class="close" aria-label="Close keybindings" onclick={onclose}>×</button>
      </div>
    </header>
    <div class="floor" data-testid="four-key-floor" aria-label="Four-key floor">
      {#each FOUR_KEY_FLOOR as item (item.keys)}
        <span class="floor-item" title={item.detail}>
          <kbd>{item.keys}</kbd>
          <span>{item.title}</span>
        </span>
      {/each}
    </div>
    <label class="filter">
      <span class="sr">Filter keybindings</span>
      <input
        bind:this={field}
        value={filter}
        readonly
        data-testid="key-filter"
        aria-label="Filter keybindings"
        placeholder="Filter keybindings"
        autocomplete="off"
        autocapitalize="off"
        spellcheck={false}
      />
    </label>
    <div class="list">
      {#if groups.length === 0 && matchingQuickButtons.length === 0}
        <p class="empty">No keybindings match</p>
      {:else}
        {#if matchingQuickButtons.length > 0}
          <section data-testid="key-list-quick-buttons">
            <h3>Your quick buttons (\1–\9)</h3>
            {#each matchingQuickButtons as item (item.id)}
              <button
                type="button"
                class="kb-row"
                data-testid="key-binding-quick-button"
                onclick={() => (onpickquickbutton ? onpickquickbutton(item.button) : onclose())}
              >
                <span class="path"><kbd>{item.slot}</kbd></span>
                <span class="what">{item.label}</span>
                <span class="macro-snippet">{item.snippet}</span>
              </button>
            {/each}
          </section>
        {/if}
        {#each groups as group (`${group.group}:${group.items.map((item) => item.id).join(' ')}`)}
          <section>
            <h3>{group.group}</h3>
            {#each group.items as item (item.id)}
              <button
                type="button"
                id={'key-binding-' + item.id}
                class="kb-row"
                class:hi={item.id === highlighted}
                data-testid="key-binding"
                data-path={item.path.join(' ')}
                onclick={() => onchoose(item.id)}
              >
                <span class="path">
                  {#each item.path as key, index (`${item.id}:${index}`)}
                    <kbd>{key}</kbd>
                  {/each}
                </span>
                <span class="what">{item.label}</span>
                {#if item.hotkeys.length > 0}
                  <span class="hot">
                    {#each item.hotkeys as hotkey (`${item.id}:${hotkey}`)}
                      <kbd>{hotkey}</kbd>
                    {/each}
                  </span>
                {/if}
              </button>
            {/each}
          </section>
        {/each}
      {/if}
    </div>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding: 8vh 16px 16px;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: rgba(18, 21, 28, 0.35);
    cursor: default;
  }

  .panel {
    position: relative;
    z-index: 1;
    width: min(720px, 100%);
    max-height: calc(100vh - 12vh - 16px);
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: 0 16px 40px rgba(16, 24, 40, 0.16);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 16px 8px;
  }

  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
  }

  .close {
    width: 32px;
    height: 32px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--secondary);
    font-size: 20px;
    line-height: 1;
  }

  .close:hover {
    background: var(--ground);
  }

  .filter {
    display: flex;
    align-items: center;
    height: 36px;
    margin: 0 16px 8px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
  }

  .filter:focus-within {
    border-color: var(--accent);
    box-shadow: 0 0 0 2px var(--accent-soft);
  }

  input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--ink);
    font: inherit;
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  .list {
    overflow-y: auto;
    padding: 0 16px 16px;
  }

  h3 {
    margin: 16px 0 4px;
    font-size: 12px;
    font-weight: 650;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
  }

  .kb-row {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    padding: 6px 0;
    border: 0;
    border-bottom: 1px solid var(--hairline);
    background: transparent;
    color: var(--ink);
    font: inherit;
    text-align: left;
    flex-wrap: wrap;
  }

  .kb-row.hi {
    background: var(--accent-soft);
  }

  .path,
  .hot {
    display: inline-flex;
    gap: 4px;
    align-items: center;
    flex-wrap: wrap;
  }

  .path {
    min-width: 140px;
  }

  .what {
    flex: 1 1 160px;
    font-weight: 600;
  }

  kbd {
    min-width: 1.4rem;
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    font-family: var(--font-mono);
    font-size: 12px;
    text-align: center;
  }

  .empty {
    margin: 0;
    padding: 12px 0;
    color: var(--muted);
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .learn-btn {
    height: 26px;
    padding: 0 var(--space-2);
    border: 1px solid var(--accent-line);
    border-radius: 6px;
    background: var(--accent-soft);
    color: var(--accent-ink);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .floor {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0 16px 8px;
    padding: var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--ground);
  }

  .floor-item {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .macro-snippet {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--muted);
  }
</style>
