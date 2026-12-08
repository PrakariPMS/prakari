<script lang="ts">
  import { tick } from 'svelte';
  import {
    ApiError,
    readMode,
    signIn,
    signInWithCredentials,
    verifySecondFactor,
  } from './api/api';
  import type { DemoUserPayload, ModeKind, SessionPayload } from './api/types';

  type Props = { onsignedin: (session: SessionPayload, mode: ModeKind) => void };

  const DEMO_FAILURE = 'Sign-in is unavailable right now. Try again in a moment.';

  let { onsignedin }: Props = $props();

  let mode = $state<ModeKind | null>(null);
  let demoUsers = $state<DemoUserPayload[]>([]);
  let login = $state('');
  let password = $state('');
  let challengeId = $state<string | null>(null);
  let code = $state('');
  let busy = $state(false);
  let failure = $state('');
  let listElement = $state<HTMLDivElement | null>(null);
  let codeInput = $state<HTMLInputElement | null>(null);
  let initialFocusDone = false;

  function rows(): HTMLButtonElement[] {
    if (listElement === null) return [];
    return Array.from(listElement.querySelectorAll<HTMLButtonElement>('[data-testid="demo-role"]'));
  }

  function moveFocus(delta: -1 | 1): void {
    const buttons = rows();
    if (buttons.length === 0) return;
    const currentIndex = buttons.findIndex((button) => button === document.activeElement);
    if (currentIndex < 0) {
      buttons[delta > 0 ? 0 : buttons.length - 1]?.focus();
      return;
    }
    const nextIndex = Math.max(0, Math.min(buttons.length - 1, currentIndex + delta));
    buttons[nextIndex]?.focus();
  }

  $effect(() => {
    let current = true;
    readMode()
      .then((payload) => {
        if (!current) return;
        mode = payload.mode;
        if (payload.mode === 'demo') {
          const users = Array.isArray(payload.demo_users) ? payload.demo_users : [];
          if (users.length === 0) {
            demoUsers = [];
            failure = DEMO_FAILURE;
          } else {
            demoUsers = users;
          }
        } else {
          demoUsers = [];
        }
      })
      .catch(() => {
        if (current) failure = 'Sign-in is unavailable right now. Try again in a moment.';
      });
    return () => {
      current = false;
    };
  });

  $effect(() => {
    if (mode !== 'demo' || demoUsers.length === 0 || listElement === null || initialFocusDone) return;
    const first = rows()[0];
    if (first !== undefined) {
      initialFocusDone = true;
      first.focus();
    }
  });

  $effect(() => {
    if (mode !== 'demo' || demoUsers.length === 0) return;
    function onKeyDown(event: KeyboardEvent): void {
      if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.key >= '1' && event.key <= '9') {
        event.preventDefault();
        if (busy) return;
        const chosen = demoUsers[Number(event.key) - 1];
        if (chosen !== undefined) void enter(chosen.user_id);
        return;
      }
      if (event.shiftKey) return;
      if (event.key === 'ArrowDown' || event.key === 'j') {
        event.preventDefault();
        if (!busy) moveFocus(1);
        return;
      }
      if (event.key === 'ArrowUp' || event.key === 'k') {
        event.preventDefault();
        if (!busy) moveFocus(-1);
      }
    }
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  });

  function credentialFailure(error: unknown): string {
    if (error instanceof ApiError && error.status === 401) {
      return 'Login or password is incorrect.';
    }
    if (error instanceof ApiError && error.status === 423) {
      return 'This account is locked. Try again in 15 minutes.';
    }
    if (error instanceof ApiError && error.body.message !== null) {
      return error.body.message;
    }
    return 'Sign-in is unavailable. Try again.';
  }

  async function enter(userId: string) {
    if (busy) return;
    busy = true;
    failure = '';
    let failed = false;
    try {
      const session = await signIn(userId);
      onsignedin(session, 'demo');
    } catch {
      failed = true;
      failure = DEMO_FAILURE;
    } finally {
      busy = false;
    }
    if (failed) {
      await tick();
      rows().find((button) => button.dataset.userId === userId)?.focus();
    }
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    failure = '';
    try {
      const result = await signInWithCredentials(login, password);
      password = '';
      if (result.kind === 'challenge') {
        challengeId = result.challengeId;
        code = '';
        await tick();
        codeInput?.focus();
      } else {
        onsignedin(result.session, 'database');
      }
    } catch (error) {
      password = '';
      failure = credentialFailure(error);
    } finally {
      busy = false;
    }
  }

  async function submitCode(event: SubmitEvent) {
    event.preventDefault();
    if (busy || challengeId === null) return;
    busy = true;
    failure = '';
    const active = challengeId;
    try {
      const session = await verifySecondFactor(active, code);
      code = '';
      challengeId = null;
      onsignedin(session, 'database');
    } catch (error) {
      code = '';
      if (
        error instanceof ApiError &&
        (error.status === 423 ||
          error.status === 401 ||
          error.code === 'second_factor_expired' ||
          error.code === 'second_factor_required')
      ) {
        challengeId = null;
      }
      failure = credentialFailure(error);
      if (challengeId !== null) {
        await tick();
        codeInput?.focus();
      }
    } finally {
      busy = false;
    }
  }

  function backToPassword() {
    if (busy) return;
    challengeId = null;
    code = '';
    failure = '';
  }
</script>

<main class="wrap">
  <section class="card" class:demo={mode === 'demo'}>
    <h1>Prakari</h1>
    {#if mode === 'demo' && demoUsers.length > 0}
      <p>Demo practice. Pick a role to sign in as.</p>
      <div
        class="roles"
        data-testid="demo-roles"
        data-keeps-focus
        aria-busy={busy}
        bind:this={listElement}
      >
        {#each demoUsers as user, index (user.user_id)}
          <button
            type="button"
            class="role"
            data-testid="demo-role"
            data-user-id={user.user_id}
            aria-labelledby={`demo-role-name-${user.user_id}`}
            aria-describedby={`demo-role-purpose-${user.user_id}`}
            disabled={busy}
            onclick={() => void enter(user.user_id)}
          >
            {#if index < 9}
              <kbd class="key" aria-hidden="true">{index + 1}</kbd>
            {/if}
            <span class="role-body">
              <span class="role-name" id={`demo-role-name-${user.user_id}`}>{user.role_name}</span>
              <span class="role-purpose" id={`demo-role-purpose-${user.user_id}`}>{user.purpose}</span>
            </span>
          </button>
        {/each}
      </div>
    {:else if mode === 'database' && challengeId !== null}
      <p>Enter the 6-digit code from your authenticator app.</p>
      <form onsubmit={submitCode}>
        <label>
          <span>Authenticator code</span>
          <input
            bind:this={codeInput}
            type="text"
            name="code"
            inputmode="numeric"
            autocomplete="one-time-code"
            data-testid="second-factor-code"
            required
            bind:value={code}
          />
        </label>
        <button type="submit" class="primary" disabled={busy}>Verify</button>
        <button type="button" class="secondary-action" disabled={busy} onclick={backToPassword}>Back</button>
      </form>
    {:else if mode === 'database'}
      <form onsubmit={submit}>
        <label>
          <span>Login</span>
          <input
            type="text"
            name="login"
            autocomplete="username"
            autocapitalize="none"
            spellcheck="false"
            required
            bind:value={login}
          />
        </label>
        <label>
          <span>Password</span>
          <input
            type="password"
            name="password"
            autocomplete="current-password"
            required
            bind:value={password}
          />
        </label>
        <button type="submit" class="primary" disabled={busy}>Sign in</button>
      </form>
    {/if}
    {#if failure}
      <p class="failure" role="alert">{failure}</p>
    {/if}
  </section>
</main>

<style>
  .wrap {
    min-height: 100vh;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
  }

  .card {
    width: 100%;
    max-width: 360px;
    padding: 24px;
    background: var(--surface);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .card.demo {
    max-width: 480px;
  }

  h1 {
    margin: 0;
    font-size: 20px;
    letter-spacing: -0.02em;
  }

  p {
    margin: 0;
    color: var(--secondary);
  }

  .roles {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .role {
    display: grid;
    grid-template-columns: 1.5rem minmax(0, 1fr);
    align-items: start;
    gap: 10px;
    width: 100%;
    min-height: 44px;
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-card);
    background: var(--surface);
    color: var(--ink);
    text-align: left;
  }

  .role:hover:not(:disabled) {
    background: var(--hover);
  }

  .role:disabled {
    color: var(--muted);
    cursor: default;
  }

  .role:disabled .role-name,
  .role:disabled .role-purpose,
  .role:disabled .key {
    color: var(--muted);
  }

  .key {
    grid-column: 1;
    min-width: 1.4rem;
    margin-top: 1px;
    padding: 1px 5px;
    border: 1px solid var(--hairline);
    border-radius: 4px;
    background: var(--ground);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
    text-align: center;
  }

  .role-body {
    grid-column: 2;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .role-name {
    font-size: var(--text-base);
    font-weight: 600;
    line-height: 1.3;
    color: var(--ink);
    overflow-wrap: break-word;
  }

  .role-purpose {
    font-size: var(--text-sm);
    font-weight: 400;
    line-height: 16px;
    color: var(--secondary);
    overflow-wrap: break-word;
  }

  form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-weight: 600;
    color: var(--secondary);
  }

  input {
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-weight: 400;
  }

  input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .primary {
    height: 36px;
    border: 0;
    border-radius: 8px;
    background: var(--accent);
    color: #ffffff;
    font-size: 13px;
    font-weight: 600;
  }

  .primary:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .secondary-action {
    height: 36px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .secondary-action:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .failure {
    color: var(--alert);
  }
</style>
