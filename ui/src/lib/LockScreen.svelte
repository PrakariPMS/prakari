<script lang="ts">
  import { tick } from 'svelte';
  import { ApiError, readMode, unlockSession } from './api/api';
  import type { ModeKind, SessionPayload } from './api/types';
  import { fieldKind } from './menu/fields';

  type Props = {
    userName: string;
    mode: ModeKind | null;
    unsaved: readonly string[];
    onunlock: (session: SessionPayload) => void;
    onswitchuser: () => Promise<void>;
    onsignedout: () => void;
  };

  let { userName, mode, unsaved, onunlock, onswitchuser, onsignedout }: Props = $props();

  let detectedMode = $state<ModeKind | null>(null);
  const resolvedMode = $derived(mode ?? detectedMode ?? 'database');
  let password = $state('');
  let busy = $state(false);
  let failure = $state('');
  let confirmingSwitch = $state(false);
  let cardElement = $state<HTMLElement | null>(null);
  let passwordInput = $state<HTMLInputElement | null>(null);
  let unlockButton = $state<HTMLButtonElement | null>(null);
  let confirmButton = $state<HTMLButtonElement | null>(null);

  $effect(() => {
    if (mode !== null) return;
    let active = true;
    readMode()
      .then((payload) => {
        if (active) detectedMode = payload.mode;
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  });

  $effect(() => {
    if (confirmingSwitch) {
      confirmButton?.focus();
      return;
    }
    if (resolvedMode === 'database') {
      passwordInput?.focus();
    } else {
      unlockButton?.focus();
    }
  });

  function unlockFailure(error: unknown): string {
    if (error instanceof ApiError && error.status === 401 && error.code === 'invalid_credentials') {
      return 'Password is incorrect.';
    }
    if (error instanceof ApiError && error.status === 423) {
      return 'This account is locked. Try again in 15 minutes.';
    }
    return 'Could not unlock. Try again.';
  }

  async function tryUnlock(secret: string): Promise<void> {
    if (busy) return;
    busy = true;
    failure = '';
    try {
      const session = await unlockSession(secret);
      password = '';
      onunlock(session);
    } catch (error) {
      password = '';
      if (error instanceof ApiError && error.status === 401 && error.code === 'unauthenticated') {
        onsignedout();
        return;
      }
      failure = unlockFailure(error);
      await tick();
      passwordInput?.focus();
    } finally {
      busy = false;
    }
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    void tryUnlock(password);
  }

  function requestSwitch(): void {
    if (busy) return;
    failure = '';
    if (unsaved.length > 0) {
      confirmingSwitch = true;
      return;
    }
    void confirmSwitch();
  }

  async function confirmSwitch(): Promise<void> {
    if (busy) return;
    busy = true;
    try {
      await onswitchuser();
    } finally {
      busy = false;
    }
  }

  function cancelSwitch(): void {
    if (busy) return;
    confirmingSwitch = false;
  }

  $effect(() => {
    function onKeyDown(event: KeyboardEvent): void {
      if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
      if (confirmingSwitch) {
        if (event.key === 'Escape') {
          event.preventDefault();
          event.stopPropagation();
          cancelSwitch();
          return;
        }
        if (event.key === 'Enter' || event.key === 'y' || event.key === 'Y') {
          event.preventDefault();
          event.stopPropagation();
          void confirmSwitch();
        }
        return;
      }
      if (fieldKind(event.target) === 'text') {
        if (event.key === 'Escape') {
          event.preventDefault();
          event.stopPropagation();
          cardElement?.focus();
        }
        return;
      }
      if (event.key === 's' || event.key === 'S') {
        event.preventDefault();
        event.stopPropagation();
        requestSwitch();
      }
    }
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  });
</script>

<div
  class="lock-layer"
  role="dialog"
  aria-modal="true"
  aria-labelledby="lock-title"
  data-testid="lock-screen"
>
  <section class="card" tabindex="-1" bind:this={cardElement}>
    <h1 id="lock-title">Session locked</h1>
    <p class="who" data-testid="lock-user">{userName}</p>
    {#if confirmingSwitch}
      <div class="confirm" data-testid="lock-discard-confirm">
        <p class="warn" role="alert" data-testid="lock-discard-message">Discard: {unsaved.join('; ')}?</p>
        <div class="confirm-actions">
          <button
            type="button"
            class="primary"
            disabled={busy}
            bind:this={confirmButton}
            onclick={() => void confirmSwitch()}
            data-testid="lock-discard-accept"
          >
            <kbd class="key" aria-hidden="true">Enter</kbd>
            <span>Discard and sign out</span>
          </button>
          <button
            type="button"
            class="secondary"
            disabled={busy}
            onclick={cancelSwitch}
            data-testid="lock-discard-cancel"
          >
            <kbd class="key" aria-hidden="true">Esc</kbd>
            <span>Keep locked</span>
          </button>
        </div>
      </div>
    {:else}
      {#if resolvedMode === 'database'}
        <form onsubmit={submit}>
          <label>
            <span>Password</span>
            <input
              type="password"
              name="password"
              autocomplete="current-password"
              required
              bind:this={passwordInput}
              bind:value={password}
              data-testid="lock-password"
            />
          </label>
          <button type="submit" class="primary" disabled={busy} data-testid="lock-unlock">Unlock</button>
        </form>
      {:else}
        <button
          type="button"
          class="primary"
          disabled={busy}
          bind:this={unlockButton}
          onclick={() => void tryUnlock('')}
          data-testid="lock-unlock"
        >
          Unlock
        </button>
      {/if}
      <button
        type="button"
        class="secondary"
        disabled={busy}
        onclick={requestSwitch}
        data-testid="lock-switch"
      >
        <kbd class="key" aria-hidden="true">s</kbd>
        <span>Sign in as someone else</span>
      </button>
      {#if failure}
        <p class="failure" role="alert" data-testid="lock-failure">{failure}</p>
      {/if}
    {/if}
  </section>
</div>

<style>
  .lock-layer {
    position: fixed;
    inset: 0;
    z-index: 200;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: var(--space-4);
    background: var(--ground);
    color: var(--ink);
  }

  .card {
    width: 100%;
    max-width: 360px;
    padding: var(--space-5);
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    outline: none;
  }

  h1 {
    margin: 0;
    font-size: var(--text-xl);
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .who {
    margin: 0;
    font-size: var(--text-base);
    color: var(--secondary);
  }

  form {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  label {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--secondary);
  }

  input {
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-weight: 400;
  }

  input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .primary,
  .secondary {
    height: 36px;
    padding: 0 10px;
    border-radius: var(--radius-card);
    font-size: var(--text-base);
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
  }

  .primary {
    border: 1px solid var(--accent);
    background: var(--accent);
    color: var(--on-accent);
  }

  .primary:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .secondary {
    border: 1px solid var(--hairline);
    background: var(--surface);
    color: var(--ink);
  }

  .secondary:hover:not(:disabled) {
    background: var(--hover);
  }

  .secondary:disabled {
    color: var(--muted);
    cursor: default;
  }

  .key {
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-weight: 400;
  }

  .primary .key {
    background: var(--surface);
    color: var(--ink);
  }

  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .warn {
    margin: 0;
    padding: var(--space-3);
    border: 1px solid var(--alert-border);
    border-radius: var(--radius-card);
    background: var(--alert-bg);
    color: var(--alert);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .confirm-actions {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .failure {
    margin: 0;
    font-size: var(--text-base);
    color: var(--alert);
  }
</style>
