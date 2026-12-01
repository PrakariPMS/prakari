<script lang="ts">
  import { untrack } from 'svelte';
  import {
    QUICK_BUTTON_AREAS,
    SCHEDULE_ACTION_PRESETS,
    clearQuickButtons,
    defaultQuickButtons,
    loadQuickButtons,
    saveQuickButtons,
    type QuickButton,
    type QuickButtonArea,
  } from './chart/quickButtons';
  import type { ChartRoleProfile } from './chart/railOrder';

  type Props = {
    userId: string;
    roleProfile: ChartRoleProfile;
    initialArea?: QuickButtonArea;
    onclose: () => void;
  };

  let { userId, roleProfile, initialArea = 'chart', onclose }: Props = $props();

  let area = $state<QuickButtonArea>(untrack(() => initialArea));
  let draft = $state<QuickButton[]>([]);
  let newLabel = $state('');
  let newSnippet = $state('');

  const areaMeta = $derived(
    QUICK_BUTTON_AREAS.find((item) => item.id === area) ?? QUICK_BUTTON_AREAS[0],
  );

  const missingSchedulePresets = $derived(
    area === 'schedule'
      ? SCHEDULE_ACTION_PRESETS.filter(
          (preset) => !draft.some((item) => item.snippet === preset.snippet),
        )
      : [],
  );

  $effect(() => {
    draft = loadQuickButtons(userId, area, roleProfile);
    newLabel = '';
    newSnippet = '';
  });

  function commit(next: QuickButton[]) {
    draft = next;
    const valid = next
      .map((item) => ({
        id: item.id,
        label: item.label.trim(),
        snippet: item.snippet.trim(),
      }))
      .filter((item) => item.label !== '' && item.snippet !== '');
    saveQuickButtons(userId, area, valid);
  }

  function move(index: number, delta: -1 | 1) {
    const target = index + delta;
    if (target < 0 || target >= draft.length) return;
    const next = [...draft];
    const [moved] = next.splice(index, 1);
    next.splice(target, 0, moved);
    commit(next);
  }

  function remove(index: number) {
    commit(draft.filter((_, i) => i !== index));
  }

  function updateField(index: number, field: 'label' | 'snippet', value: string) {
    commit(draft.map((item, i) => (i === index ? { ...item, [field]: value } : item)));
  }

  function addButton() {
    const label = newLabel.trim();
    const snippet = newSnippet.trim();
    if (label === '' || snippet === '') return;
    const id = `custom-${area}-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    commit([...draft, { id, label, snippet }]);
    newLabel = '';
    newSnippet = '';
  }

  function addPreset(preset: QuickButton) {
    const id = `preset-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    commit([...draft, { id, label: preset.label, snippet: preset.snippet }]);
  }

  function resetArea() {
    clearQuickButtons(userId, area);
    draft = defaultQuickButtons(area, roleProfile);
  }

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
    aria-label="Quick buttons settings"
    data-testid="quick-buttons-settings"
  >
    <header class="head">
      <div>
        <h2 class="title">Quick buttons</h2>
        <p class="subtitle">
          Configure <kbd>\1</kbd>–<kbd>\9</kbd> macros per focus. Saved per user on this browser.
        </p>
      </div>
      <button type="button" class="btn" data-testid="quick-buttons-settings-close" onclick={onclose}>
        Done
      </button>
    </header>

    <div class="tabs" role="tablist" aria-label="Focus area">
      {#each QUICK_BUTTON_AREAS as tab (tab.id)}
        <button
          type="button"
          role="tab"
          class="tab"
          class:active={area === tab.id}
          aria-selected={area === tab.id}
          data-testid={`quick-buttons-tab-${tab.id}`}
          onclick={() => (area = tab.id)}
        >
          {tab.label}
        </button>
      {/each}
    </div>

    <p class="help">{areaMeta.help}</p>

    <div class="rows">
      {#each draft as item, index (item.id)}
        <div class="row" data-testid="quick-buttons-settings-row">
          <span class="slot">{index < 9 ? `\\${index + 1}` : '·'}</span>
          <input
            type="text"
            class="field label-field"
            aria-label={`Macro ${index + 1} label`}
            placeholder="Label"
            value={item.label}
            oninput={(event) => updateField(index, 'label', event.currentTarget.value)}
          />
          <input
            type="text"
            class="field snippet-field"
            aria-label={`Macro ${index + 1} command`}
            placeholder={areaMeta.placeholder}
            list={area === 'schedule' ? 'schedule-route-presets' : undefined}
            value={item.snippet}
            oninput={(event) => updateField(index, 'snippet', event.currentTarget.value)}
          />
          <button type="button" class="icon-btn" aria-label="Move up" disabled={index === 0} onclick={() => move(index, -1)}>↑</button>
          <button type="button" class="icon-btn" aria-label="Move down" disabled={index === draft.length - 1} onclick={() => move(index, 1)}>↓</button>
          <button type="button" class="icon-btn danger" aria-label="Remove" onclick={() => remove(index)}>×</button>
        </div>
      {/each}

      <form
        class="row add-row"
        onsubmit={(event) => {
          event.preventDefault();
          addButton();
        }}
      >
        <span class="slot">{draft.length < 9 ? `\\${draft.length + 1}` : '+'}</span>
        <input
          type="text"
          class="field label-field"
          aria-label="New macro label"
          placeholder="New label"
          data-testid="quick-buttons-settings-new-label"
          bind:value={newLabel}
        />
        <input
          type="text"
          class="field snippet-field"
          aria-label="New macro command"
          placeholder={areaMeta.placeholder}
          list={area === 'schedule' ? 'schedule-route-presets' : undefined}
          data-testid="quick-buttons-settings-new-snippet"
          bind:value={newSnippet}
        />
        <button
          type="submit"
          class="btn primary"
          data-testid="quick-buttons-settings-add"
          disabled={newLabel.trim() === '' || newSnippet.trim() === ''}
        >
          Add
        </button>
      </form>
    </div>

    {#if missingSchedulePresets.length > 0}
      <div class="presets">
        <span class="presets-label">Quick add:</span>
        {#each missingSchedulePresets as preset (preset.id)}
          <button type="button" class="preset-chip" onclick={() => addPreset(preset)}>
            + {preset.label}
          </button>
        {/each}
      </div>
    {/if}

    <datalist id="schedule-route-presets">
      {#each SCHEDULE_ACTION_PRESETS as preset (preset.id)}
        <option value={preset.snippet}>{preset.label}</option>
      {/each}
    </datalist>

    <footer class="foot">
      <button type="button" class="btn" data-testid="quick-buttons-settings-reset" onclick={resetArea}>
        Reset {areaMeta.label} defaults
      </button>
      <span class="foot-hint">Press <kbd>Esc</kbd> to close</span>
    </footer>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    z-index: 20;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--space-4);
    background: color-mix(in srgb, var(--ink) 45%, transparent);
  }

  .modal {
    width: min(640px, 100%);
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
    color: var(--ink);
  }

  .subtitle {
    margin: var(--space-1) 0 0;
    font-size: var(--text-xs);
    color: var(--secondary);
  }

  .subtitle kbd,
  .foot-hint kbd {
    font-family: var(--font-mono);
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
  }

  .tabs {
    display: flex;
    gap: var(--space-1);
    border-bottom: 1px solid var(--hairline);
    padding-bottom: var(--space-2);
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

  .help {
    margin: 0;
    font-size: var(--text-xs);
    color: var(--muted);
  }

  .rows {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .slot {
    flex: none;
    width: 28px;
    text-align: center;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 700;
    color: var(--muted);
  }

  .field {
    height: 30px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--ink);
    font: inherit;
    font-size: var(--text-sm);
  }

  .label-field {
    flex: 0 0 150px;
    min-width: 0;
  }

  .snippet-field {
    flex: 1 1 0;
    min-width: 0;
    font-family: var(--font-mono);
  }

  .btn,
  .icon-btn {
    flex: none;
    height: 30px;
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

  .icon-btn {
    width: 28px;
    padding: 0;
  }

  .icon-btn:disabled,
  .btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .icon-btn.danger:hover:not(:disabled) {
    border-color: var(--alert);
    color: var(--alert);
  }

  .btn.primary {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .presets {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }

  .presets-label {
    font-size: var(--text-xs);
    color: var(--muted);
    margin-right: var(--space-1);
  }

  .preset-chip {
    height: 24px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .preset-chip:hover {
    border-color: var(--accent);
    color: var(--ink);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding-top: var(--space-2);
    border-top: 1px solid var(--hairline);
  }

  .foot-hint {
    font-size: var(--text-xs);
    color: var(--muted);
  }
</style>
