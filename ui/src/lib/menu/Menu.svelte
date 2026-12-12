<script lang="ts">
  import { needsPermission } from '../labels';
  import type { MenuScreen } from './model';
  import PatientIdentityBanner from '../PatientIdentityBanner.svelte';

  type PatientContext = {
    name: string;
    birthDate: string | null;
    chartNumber: string | null;
  };

  type Props = {
    screen: MenuScreen;
    patient?: PatientContext | null;
    onchoose: (id: string, alt?: boolean) => void;
    onconfirm: () => void;
    onclose: () => void;
    onpress?: (key: string) => void;
    ontype?: (value: string) => void;
    oninputconfirm?: () => void;
  };

  let { screen, patient = null, onchoose, onconfirm, onclose, onpress, ontype, oninputconfirm }: Props = $props();
  let field = $state<HTMLInputElement | null>(null);

  $effect(() => {
    screen.title;
    field?.focus();
  });

  $effect(() => {
    const id = screen.rows.find((row) => row.highlighted)?.id;
    if (id === undefined) return;
    document.getElementById('menu-row-' + id)?.scrollIntoView({ block: 'nearest' });
  });
</script>

{#snippet icon(name: string)}
  <svg class="glyph" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    {#if name === 'compass'}
      <circle cx="12" cy="12" r="9"></circle>
      <path d="m15.5 8.5-1.8 4.2-4.2 1.8 1.8-4.2z"></path>
    {:else if name === 'sun'}
      <circle cx="12" cy="12" r="4"></circle>
      <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"></path>
    {:else if name === 'arrow-right' || name === 'go'}
      <path d="M5 12h14M13 6l6 6-6 6"></path>
    {:else if name === 'arrow-left'}
      <path d="M19 12H5M11 6l-6 6 6 6"></path>
    {:else if name === 'arrow-down'}
      <path d="M12 5v14M6 13l6 6 6-6"></path>
    {:else if name === 'arrow-up'}
      <path d="M12 19V5M6 11l6-6 6 6"></path>
    {:else if name === 'eye'}
      <path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z"></path>
      <circle cx="12" cy="12" r="3"></circle>
    {:else if name === 'rows'}
      <path d="M4 7h16M4 12h16M4 17h16"></path>
    {:else if name === 'lock'}
      <rect x="5" y="11" width="14" height="10" rx="2"></rect>
      <path d="M8 11V8a4 4 0 0 1 8 0v3"></path>
    {:else if name === 'help'}
      <circle cx="12" cy="12" r="9"></circle>
      <path d="M9.5 9a2.5 2.5 0 1 1 3.2 2.4c-.8.4-1.2.9-1.2 1.8V14"></path>
      <path d="M12 17h.01"></path>
    {:else if name === 'undo'}
      <path d="M9 14 4 9l5-5"></path>
      <path d="M4 9h10a6 6 0 0 1 0 12h-3"></path>
    {:else if name === 'check'}
      <path d="M5 13l4 4L19 7"></path>
    {:else if name === 'search'}
      <circle cx="11" cy="11" r="7"></circle>
      <path d="M20 20l-4-4"></path>
    {:else if name === 'user'}
      <circle cx="12" cy="8" r="3"></circle>
      <path d="M5 19a7 7 0 0 1 14 0"></path>
    {:else if name === 'calendar'}
      <rect x="4" y="5" width="16" height="15" rx="2"></rect>
      <path d="M8 3v4M16 3v4M4 10h16"></path>
    {:else if name === 'clock'}
      <circle cx="12" cy="12" r="9"></circle>
      <path d="M12 7v6l4 2"></path>
    {:else if name === 'x'}
      <path d="M6 6l12 12M18 6L6 18"></path>
    {:else if name === 'tooth'}
      <path d="M7.5 4.5C5.6 4.5 4.5 6.2 4.5 8.4c0 2.1.8 3.8 1.4 5.7.5 1.8.9 4.4 2.1 4.4 1.1 0 1.4-2.1 2-3.4.4-.8 1.6-.8 2 0 .6 1.3.9 3.4 2 3.4 1.2 0 1.6-2.6 2.1-4.4.6-1.9 1.4-3.6 1.4-5.7 0-2.2-1.1-3.9-3-3.9-1.1 0-1.9.6-2.5.6s-1.4-.6-2.5-.6z"></path>
    {:else if name === 'star'}
      <polygon points="12 2.5 15 8.6 21.5 9.5 16.8 14.1 17.9 20.6 12 17.5 6.1 20.6 7.2 14.1 2.5 9.5 9 8.6 12 2.5"></polygon>
    {:else}
      <circle cx="12" cy="12" r="8"></circle>
    {/if}
  </svg>
{/snippet}

<div class="layer">
  <button type="button" class="scrim" aria-label="Close menu" onclick={onclose}></button>
  <div class="menu" id="command-menu" role="dialog" aria-modal="true" aria-label="Command menu" data-testid="command-menu" data-mode={screen.mode} data-alt-held={screen.altHeld ? 'true' : undefined} tabindex="-1">
    <header class="head">
      <nav class="crumbs" aria-label="Menu path">
        {#each screen.crumbs as crumb, index (crumb.id + ':' + index)}
          {#if index > 0}<span class="sep" aria-hidden="true">›</span>{/if}
          <span class="crumb" class:current={crumb.current}>{crumb.label}</span>
        {/each}
      </nav>
      <h2 data-testid="menu-title">{screen.title}</h2>
      {#if patient !== null}
        <PatientIdentityBanner
          compact
          name={patient.name}
          birthDate={patient.birthDate}
          chartNumber={patient.chartNumber}
        />
      {/if}
      {#if screen.note}
        <p class="menu-note" data-testid="menu-note">{screen.note}</p>
      {/if}
      <label class="filter">
        <span class="sr">{screen.mode === 'input' ? screen.title : 'Filter commands'}</span>
        <input
          bind:this={field}
          value={screen.filter}
          data-testid="menu-filter"
          aria-label={screen.mode === 'input' ? screen.title : 'Filter commands'}
          aria-controls="menu-rows"
          autocomplete="off"
          autocorrect="off"
          autocapitalize="off"
          enterkeyhint={screen.mode === 'input' ? 'done' : 'go'}
          spellcheck={false}
          oninput={(event) => {
            const target = event.currentTarget;
            if (screen.mode === 'input' && ontype !== undefined) {
              ontype(target.value);
              return;
            }
            const inputType = 'inputType' in event && typeof event.inputType === 'string' ? event.inputType : '';
            const inputData = 'data' in event && typeof event.data === 'string' ? event.data : null;
            const prev = screen.filter;
            const next = target.value;
            if (
              inputType === 'deleteContentBackward' ||
              (inputType === '' && next.length < prev.length)
            ) {
              onpress?.('Backspace');
            } else if (
              inputType === 'insertLineBreak' ||
              inputType === 'insertParagraph'
            ) {
              onpress?.('Enter');
            } else {
              const inserted =
                inputData !== null && inputData.length > 0
                  ? inputData
                  : next.startsWith(prev)
                    ? next.slice(prev.length)
                    : next;
              for (const ch of inserted) onpress?.(ch);
            }
            target.value = screen.filter;
          }}
        />
      </label>
      {#if screen.echo}
        <p class="step-echo" class:refused={screen.echo.refused} data-testid="menu-step-echo">{screen.echo.text}</p>
      {/if}
    </header>
    {#if screen.denied}
      <p class="denied" role="status">{screen.denied}</p>
    {/if}
    <div class="body" id="menu-rows">
      {#if screen.confirm}
        <div class="confirm" data-testid="menu-confirm">
          <p>{screen.confirm.prompt}</p>
          <button type="button" class="row hi" onclick={onconfirm}>
            <kbd class="key">↵</kbd>
            {@render icon('check')}
            <span class="label">Confirm</span>
          </button>
        </div>
      {:else if screen.mode !== 'input' && screen.rows.length === 0}
        <p class="empty">No matches</p>
      {:else if screen.mode !== 'input'}
        {#each screen.rows as row (row.id)}
          <button
            type="button"
            id={'menu-row-' + row.id}
            class="row"
            class:hi={row.highlighted}
            class:dimmed={row.dimmed}
            class:disabled={row.disabled === true}
            class:alt-active={row.altActive === true}
            disabled={row.disabled === true}
            aria-disabled={row.dimmed ? 'true' : undefined}
            aria-pressed={row.checkable ? row.checked : undefined}
            data-testid={'menu-row-' + row.id}
            data-alt-active={row.altActive ? 'true' : undefined}
            onclick={(event) => onchoose(row.id, event.altKey)}
          >
            {#if row.key !== ''}
              <kbd class="key">{row.key}</kbd>
            {/if}
            {@render icon(row.glyph)}
            <span class="label">
              {#each row.pieces as piece, index (`${row.id}:${index}`)}
                {#if piece.match}<mark>{piece.text}</mark>{:else}{piece.text}{/if}
              {/each}
            </span>
            {#if row.altActive}
              <span class="alt-badge" data-testid="menu-alt-badge">Alt</span>
            {/if}
            {#if row.detail}
              <span class="hint">{row.detail}</span>
            {/if}
            {#if row.path.length > 0}
              <span class="hint">{row.path.join(' › ')}</span>
            {/if}
            {#if row.permission}
              <span class="hint">{needsPermission(row.permission)}</span>
            {/if}
            {#if row.disabled}
              <span class="hint" data-testid={'menu-reason-' + row.id}>{row.reason}</span>
            {/if}
            <span class="grow"></span>
            {#if row.favorite}
              <span class="fav" data-testid={'menu-favorite-' + row.id} role="img" aria-label="Favorite" title="Favorite">{@render icon('star')}</span>
            {/if}
            {#if row.checked}
              <span class="mark" aria-hidden="true">{@render icon('check')}</span>
            {/if}
          </button>
        {/each}
      {:else if oninputconfirm}
        <button
          type="button"
          class="row hi"
          data-testid="menu-input-confirm"
          disabled={screen.filter.trim() === ''}
          onclick={() => {
            ontype?.(field?.value ?? screen.filter);
            oninputconfirm?.();
          }}
        >
          <kbd class="key">↵</kbd>
          {@render icon('check')}
          <span class="label">Confirm</span>
        </button>
      {/if}
    </div>
  </div>
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    z-index: 40;
  }

  .scrim {
    position: absolute;
    inset: 0;
    border: 0;
    padding: 0;
    background: rgba(18, 21, 28, 0.35);
    cursor: default;
  }

  .menu {
    position: absolute;
    top: max(16px, 16vh);
    left: 50%;
    transform: translateX(-50%);
    z-index: 1;
    width: min(520px, calc(100vw - 32px));
    max-height: calc(100vh - 32px);
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: 0 16px 40px rgba(16, 24, 40, 0.16);
  }

  @media (any-pointer: coarse) {
    .menu {
      top: 12px;
      max-height: calc(100dvh - 24px);
    }
  }

  .head {
    display: grid;
    gap: 8px;
    padding: 12px 12px 8px;
  }

  h2 {
    margin: 0;
    font-size: 16px;
    font-weight: 650;
    letter-spacing: -0.01em;
  }

  .menu-note {
    margin: 0;
    font-size: var(--text-base);
    color: var(--secondary);
    white-space: pre-line;
    overflow-wrap: anywhere;
  }

  .crumbs {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }

  .crumb {
    font-size: 12px;
    font-weight: 500;
    color: var(--secondary);
    background: var(--ground);
    border: 1px solid var(--hairline);
    border-radius: 999px;
    padding: 2px 8px;
  }

  .crumb.current {
    color: var(--accent-ink);
    background: var(--accent-soft);
    border-color: var(--accent-line);
  }

  .step-echo {
    margin: 0;
    font-size: 13px;
    color: var(--accent-ink);
  }

  .step-echo.refused {
    color: var(--muted);
  }

  .sep {
    color: var(--muted);
    font-size: 12px;
  }

  .filter {
    display: flex;
    align-items: center;
    height: 36px;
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

  .body {
    padding: 4px 8px 8px;
    overflow-y: auto;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 40px;
    padding: 0 8px 0 10px;
    border: 0;
    border-radius: 8px;
    background: transparent;
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  .row.hi {
    background: var(--accent-soft);
  }

  .row.dimmed {
    color: var(--muted);
    cursor: default;
  }

  .row.dimmed .label {
    font-weight: 400;
  }

  .key {
    min-width: 1.4rem;
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    font-family: var(--font-mono);
    font-size: 12px;
    text-align: center;
  }

  .glyph {
    flex: 0 0 auto;
    color: var(--secondary);
  }

  .row.hi .glyph {
    color: var(--accent);
  }

  .label {
    font-weight: 600;
  }

  mark {
    background: transparent;
    color: var(--accent);
    font-weight: 750;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .hint {
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
  }

  .alt-badge {
    padding: 1px 6px;
    border: 1px solid var(--accent-line);
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 600;
    line-height: 1.3;
  }

  .row.dimmed .alt-badge {
    border-color: var(--hairline);
    background: var(--ground);
    color: var(--muted);
  }

  .grow {
    flex: 1;
  }

  .mark {
    font-weight: 700;
  }

  .fav {
    color: var(--accent-ink);
    font-size: var(--text-base);
    line-height: 1;
  }

  .empty,
  .denied,
  .confirm p {
    margin: 0;
    padding: 8px 12px 12px;
  }

  .empty,
  .denied {
    color: var(--muted);
  }

  .confirm p {
    color: var(--ink);
    font-size: 15px;
    font-weight: 600;
    line-height: 1.45;
  }
</style>
