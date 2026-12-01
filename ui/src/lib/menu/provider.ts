import type { Row } from './model.ts';

export const SEARCH_DEBOUNCE_MS = 150;

export type PendingSearch<T> = {
  query: string;
  at: number;
  armed: boolean;
  nextGeneration: number;
  rows: T | null;
};

export function pendingSearch<T>(rows: T | null = null): PendingSearch<T> {
  return { query: '', at: 0, armed: false, nextGeneration: 1, rows };
}

export function armSearch<T>(state: PendingSearch<T>, query: string, now: number): PendingSearch<T> {
  return { ...state, query, at: now, armed: true };
}

export function releaseSearch<T>(
  state: PendingSearch<T>,
  now: number,
  debounceMs = SEARCH_DEBOUNCE_MS,
): { state: PendingSearch<T>; call: { generation: number; query: string } | null } {
  if (!state.armed || now < state.at + debounceMs) return { state, call: null };
  const generation = state.nextGeneration;
  return {
    state: { ...state, armed: false, nextGeneration: generation + 1 },
    call: { generation, query: state.query },
  };
}

export function acceptSearch<T>(
  state: PendingSearch<T>,
  generation: number,
  rows: T,
): { state: PendingSearch<T>; accepted: boolean } {
  if (state.armed || generation !== state.nextGeneration - 1) return { state, accepted: false };
  return { state: { ...state, rows }, accepted: true };
}

export function planProviderFetch(input: { volatile: boolean; loaded: boolean }): 'run' | 'skip' {
  if (input.volatile || !input.loaded) return 'run';
  return 'skip';
}

export type ProviderOpenFrame = {
  menuId: string;
  filter: string;
  step?: 'input' | 'select';
};

export function providerOpenKey(frame: {
  open: boolean;
  stack: readonly ProviderOpenFrame[];
  provider?: { volatile?: boolean; keystroke?: boolean };
}): string {
  if (!frame.open) return 'closed';
  const top = frame.stack[frame.stack.length - 1];
  if (top === undefined || top.step !== undefined) return 'menu';
  const provider = frame.provider;
  if (provider === undefined || provider.keystroke === true) return 'menu';
  const path = frame.stack.map((level) => level.menuId).join('/');
  if (provider.volatile === true) return 'volatile:' + path;
  return 'once:' + path;
}

export function providerFailureRows(menuId: string, query: string): Row[] {
  const label = query === '' ? 'The list could not be loaded.' : 'Could not load ' + query + '.';
  const id = menuId === '' ? 'provider-error' : menuId + '.provider-error';
  return [
    {
      id,
      key: '',
      glyph: 'circle',
      label,
      title: label,
      kind: 'action',
      checked: false,
      dimmed: true,
      failed: true,
    },
  ];
}

export function providerFailed(rows: readonly Row[]): boolean {
  return rows.some((row) => row.id === 'provider-error' || row.id.endsWith('.provider-error'));
}

export type KeystrokeSearch<T> = {
  note(query: string): void;
  receive(generation: number, rows: T): void;
  reset(): void;
  rows(): T | null;
  pending(): boolean;
};

export function createKeystrokeSearch<T>(deps: {
  debounceMs?: number;
  now(): number;
  later(ms: number, run: () => void): void;
  cancel(): void;
  load(query: string, generation: number): void;
  apply(generation: number, rows: T): void;
}): KeystrokeSearch<T> {
  const debounceMs = deps.debounceMs ?? SEARCH_DEBOUNCE_MS;
  let state = pendingSearch<T>(null);
  let waiting = false;
  return {
    note(query: string) {
      waiting = true;
      state = armSearch(state, query, deps.now());
      deps.cancel();
      deps.later(debounceMs, () => {
        const now = deps.now();
        const due = state.at + debounceMs;
        const released = releaseSearch(state, now < due ? due : now, debounceMs);
        state = released.state;
        if (released.call === null) return;
        deps.load(released.call.query, released.call.generation);
      });
    },
    receive(generation: number, rows: T) {
      const accepted = acceptSearch(state, generation, rows);
      state = accepted.state;
      if (!accepted.accepted) return;
      waiting = false;
      deps.apply(generation, rows);
    },
    reset() {
      deps.cancel();
      waiting = false;
      state = {
        query: '',
        at: 0,
        armed: false,
        nextGeneration: state.nextGeneration + 1,
        rows: null,
      };
    },
    rows() {
      return state.rows;
    },
    pending() {
      return waiting;
    },
  };
}

export function peopleSearchRows<T>(query: string, load: (query: string) => Promise<T[]>): Promise<T[]> {
  if (query.trim() === '') return Promise.resolve([]);
  return load(query);
}
