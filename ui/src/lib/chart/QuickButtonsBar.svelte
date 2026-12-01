<script lang="ts">
  import type { QuickButton } from './quickButtons';

  type Props = {
    buttons: readonly QuickButton[];
    armed: boolean;
    currentLine?: string;
    editing?: boolean;
    mode?: 'both' | 'bar' | 'editor';
    inline?: boolean;
    onpick: (button: QuickButton) => void;
    onsave?: (buttons: QuickButton[]) => void;
    onreset?: () => void;
    onopensettings?: () => void;
  };

  let {
    buttons,
    armed,
    currentLine = '',
    editing = $bindable(false),
    mode = 'both',
    inline = false,
    onpick,
    onsave,
    onreset,
    onopensettings,
  }: Props = $props();

  let draft = $state<QuickButton[]>([]);
  let newLabel = $state('');
  let newSnippet = $state('');

  function openEditor() {
    draft = buttons.map((item) => ({ ...item }));
    newLabel = '';
    newSnippet = '';
    editing = true;
  }

  function closeEditor() {
    editing = false;
  }

  function commitDraft(next: QuickButton[]) {
    draft = next;
    const valid = next
      .map((item) => ({
        id: item.id,
        label: item.label.trim(),
        snippet: item.snippet.trim(),
      }))
      .filter((item) => item.label !== '' && item.snippet !== '');
    onsave?.(valid);
  }

  function move(index: number, delta: -1 | 1) {
    const target = index + delta;
    if (target < 0 || target >= draft.length) return;
    const next = [...draft];
    const [moved] = next.splice(index, 1);
    next.splice(target, 0, moved);
    commitDraft(next);
  }

  function remove(index: number) {
    commitDraft(draft.filter((_, i) => i !== index));
  }

  function updateField(index: number, field: 'label' | 'snippet', value: string) {
    const next = draft.map((item, i) => (i === index ? { ...item, [field]: value } : item));
    commitDraft(next);
  }

  function addButton() {
    const label = newLabel.trim();
    const snippet = newSnippet.trim();
    if (label === '' || snippet === '') return;
    const id = `custom-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    commitDraft([...draft, { id, label, snippet }]);
    newLabel = '';
    newSnippet = '';
  }

  function pinCurrentLine() {
    const snippet = currentLine.trim();
    if (snippet === '') return;
    const id = `pin-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const label = snippet.length > 16 ? `${snippet.slice(0, 15)}…` : snippet;
    commitDraft([...draft, { id, label, snippet }]);
  }

  function resetToDefaults() {
    onreset?.();
    editing = false;
  }

  function onEditClick() {
    if (onopensettings !== undefined && onsave === undefined) {
      onopensettings();
      return;
    }
    if (editing) closeEditor();
    else openEditor();
  }
</script>

{#if editing && mode !== 'bar'}
  <div class="editor" data-testid="quick-buttons-editor" role="region" aria-label="Customize quick buttons">
    <div class="editor-head">
      <span class="editor-title">Quick buttons (trigger with <kbd>\1</kbd>–<kbd>\9</kbd> in Quick Line)</span>
      <div class="editor-head-actions">
        {#if currentLine.trim() !== ''}
          <button type="button" class="editor-btn" data-testid="quick-buttons-pin" onclick={pinCurrentLine}>
            Pin “{currentLine.trim()}”
          </button>
        {/if}
        <button type="button" class="editor-btn" data-testid="quick-buttons-reset" onclick={resetToDefaults}>
          Reset defaults
        </button>
        <button type="button" class="editor-btn primary" data-testid="quick-buttons-done" onclick={closeEditor}>
          Done
        </button>
      </div>
    </div>
    <div class="editor-rows">
      {#each draft as item, index (item.id)}
        <div class="editor-row" data-testid="quick-button-edit-row">
          <span class="slot-tag">{index < 9 ? `\\${index + 1}` : '·'}</span>
          <input
            type="text"
            class="editor-input label-input"
            aria-label={`Button ${index + 1} label`}
            placeholder="Label"
            value={item.label}
            oninput={(event) => updateField(index, 'label', event.currentTarget.value)}
          />
          <input
            type="text"
            class="editor-input snippet-input"
            aria-label={`Button ${index + 1} Quick Line text`}
            placeholder="Quick Line text (e.g. p crown)"
            value={item.snippet}
            oninput={(event) => updateField(index, 'snippet', event.currentTarget.value)}
          />
          <button type="button" class="icon-btn" aria-label="Move up" disabled={index === 0} onclick={() => move(index, -1)}>↑</button>
          <button type="button" class="icon-btn" aria-label="Move down" disabled={index === draft.length - 1} onclick={() => move(index, 1)}>↓</button>
          <button type="button" class="icon-btn danger" aria-label="Remove button" onclick={() => remove(index)}>×</button>
        </div>
      {/each}
      <form
        class="editor-row add-row"
        onsubmit={(event) => {
          event.preventDefault();
          addButton();
        }}
      >
        <span class="slot-tag">{draft.length < 9 ? `\\${draft.length + 1}` : '+'}</span>
        <input
          type="text"
          class="editor-input label-input"
          aria-label="New button label"
          placeholder="New label"
          data-testid="quick-button-new-label"
          bind:value={newLabel}
        />
        <input
          type="text"
          class="editor-input snippet-input"
          aria-label="New button Quick Line text"
          placeholder="Quick Line text (e.g. d mod r)"
          data-testid="quick-button-new-snippet"
          bind:value={newSnippet}
        />
        <button
          type="submit"
          class="editor-btn primary"
          data-testid="quick-button-add"
          disabled={newLabel.trim() === '' || newSnippet.trim() === ''}
        >
          Add
        </button>
      </form>
    </div>
  </div>
{/if}

{#if mode !== 'editor'}
<div class="quick-bar" class:armed class:inline data-testid="quick-buttons-bar" role="toolbar" aria-label="Quick Line buttons">
  <div class="quick-list">
    {#each buttons as button, index (button.id)}
      <button
        type="button"
        class="quick-chip"
        class:armed={armed && index < 9}
        data-testid="quick-button"
        data-slot={index < 9 ? String(index + 1) : ''}
        title={`${index < 9 ? `\\${index + 1} · ` : ''}${button.snippet}`}
        onmousedown={(event) => event.preventDefault()}
        onclick={() => onpick(button)}
      >
        {#if index < 9}
          <kbd class="chip-key">\{index + 1}</kbd>
        {/if}
        <span class="chip-label">{button.label}</span>
      </button>
    {/each}
  </div>
  <button
    type="button"
    class="customize-btn"
    data-testid="quick-buttons-customize"
    aria-expanded={editing}
    title="Customize quick buttons"
    onmousedown={(event) => event.preventDefault()}
    onclick={onEditClick}
  >
    {editing ? 'Close' : 'Edit'}
  </button>
</div>
{/if}

<style>
  .quick-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-1) 0 0;
    min-width: 0;
  }

  .quick-bar.inline {
    padding: 0;
    flex: 0 1 auto;
  }

  .quick-bar.inline .quick-chip,
  .quick-bar.inline .customize-btn {
    height: 28px;
  }

  .quick-list {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    overflow-x: auto;
    min-width: 0;
    scrollbar-width: none;
  }

  .quick-list::-webkit-scrollbar {
    display: none;
  }

  .quick-chip {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    height: 24px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--ink);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .quick-chip:hover {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .quick-chip.armed {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .chip-key {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 700;
    color: var(--secondary);
  }

  .quick-chip.armed .chip-key,
  .quick-chip:hover .chip-key {
    color: var(--accent-ink);
  }

  .chip-label {
    white-space: nowrap;
  }

  .customize-btn {
    flex: none;
    height: 24px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--muted);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    cursor: pointer;
  }

  .customize-btn:hover {
    border-color: var(--accent);
    color: var(--ink);
  }

  .editor {
    margin: var(--space-1) 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .editor-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .editor-title {
    font-size: var(--text-xs);
    font-weight: 650;
    color: var(--ink);
  }

  .editor-title kbd {
    font-family: var(--font-mono);
    padding: 0 3px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--kbd-bg);
  }

  .editor-head-actions {
    display: flex;
    align-items: center;
    gap: var(--space-1);
  }

  .editor-rows {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    max-height: 22vh;
    overflow-y: auto;
  }

  .editor-row {
    display: flex;
    align-items: center;
    gap: var(--space-1);
  }

  .slot-tag {
    flex: none;
    width: 24px;
    text-align: center;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 700;
    color: var(--muted);
  }

  .editor-input {
    height: 26px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--ink);
    font: inherit;
    font-size: var(--text-xs);
  }

  .label-input {
    flex: 0 0 130px;
    min-width: 0;
  }

  .snippet-input {
    flex: 1 1 0;
    min-width: 0;
    font-family: var(--font-mono);
  }

  .icon-btn,
  .editor-btn {
    flex: none;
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

  .icon-btn {
    width: 26px;
    padding: 0;
  }

  .icon-btn:disabled,
  .editor-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .icon-btn.danger:hover:not(:disabled) {
    border-color: var(--alert);
    color: var(--alert);
  }

  .editor-btn.primary {
    border-color: var(--accent-line);
    background: var(--accent-soft);
    color: var(--accent-ink);
  }
</style>
