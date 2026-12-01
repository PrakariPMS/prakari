import assert from 'node:assert/strict';
import type { SelectOption } from './model.ts';
import type { TypedSpec } from './parsers.ts';

type AskExtra = boolean | { initial?: string; confirms?: boolean } | undefined;

const SETTLE_TURNS = 100;
const TYPED_ANSWERS: Record<string, string> = {
  name: JSON.stringify({ first_name: 'Ada', last_name: 'Lovelace' }),
  phone: '5550100',
  birthdate: '1990-01-01',
  time: '9:00',
  number: '1',
  money: '10',
};

export type GuardTrace = { steps: string[]; stoppedAt: string | null };

function confirmsOf(extra: AskExtra): boolean {
  return typeof extra === 'object' ? extra.confirms === true : extra === true;
}

function initialOf(extra: AskExtra): string | undefined {
  return typeof extra === 'object' ? extra.initial : undefined;
}

function typedAnswer(spec: TypedSpec): string | null {
  if (spec.optional === true) return null;
  if (spec.kind === 'date') return spec.today;
  return TYPED_ANSWERS[spec.kind] ?? '1';
}

function firstEnabled(options: readonly SelectOption[], initial: string | undefined): string {
  const preselected = options.find((option) => option.id === initial && option.disabled === undefined);
  const chosen = preselected ?? options.find((option) => option.disabled === undefined);
  if (chosen === undefined) throw new Error('no enabled option to answer with');
  return chosen.id;
}

export function guardedMenu(picks: Readonly<Record<string, string>> = {}, typedAnswers: Readonly<Record<string, string | null>> = {}) {
  const trace: GuardTrace = { steps: [], stoppedAt: null };
  const hang = <T>(): Promise<T> => new Promise<T>(() => undefined);

  function step(prompt: string, confirms: boolean): boolean {
    trace.steps.push(prompt);
    if (!confirms) return false;
    trace.stoppedAt = prompt;
    return true;
  }

  async function ask(options: readonly SelectOption[], prompt: string, extra?: AskExtra): Promise<string> {
    if (step(prompt, confirmsOf(extra))) return hang();
    return firstEnabled(options, picks[prompt] ?? initialOf(extra));
  }

  const menu = {
    async select(options: readonly SelectOption[], opts?: { prompt?: string; initial?: string; confirms?: boolean; multiple?: boolean }) {
      if (step(opts?.prompt ?? '', opts?.confirms === true)) return hang<string>();
      const chosen = firstEnabled(options, picks[opts?.prompt ?? ''] ?? opts?.initial);
      return opts?.multiple === true ? [chosen] : chosen;
    },
    async input(prompt: string, opts?: { initial?: string; confirms?: boolean }) {
      if (step(prompt, opts?.confirms === true)) return hang<string>();
      return prompt in typedAnswers ? (typedAnswers[prompt] ?? '') : (opts?.initial ?? 'x');
    },
    async typed(prompt: string, spec: TypedSpec) {
      if (step(prompt, spec.confirms === true)) return hang<string | null>();
      return prompt in typedAnswers ? (typedAnswers[prompt] ?? null) : typedAnswer(spec);
    },
    wait: <T>(read: Promise<T>): Promise<T> => read,
  };

  return {
    trace,
    menu,
    ask,
    askText: async (prompt: string) => {
      trace.steps.push(prompt);
      return '30';
    },
    askDate: async (prompt: string) => {
      trace.steps.push(prompt);
      return '2026-11-09';
    },
    askTime: async (prompt: string) => {
      trace.steps.push(prompt);
      return '9:00';
    },
  };
}

export async function assertStopsBeforeWrites(
  guard: ReturnType<typeof guardedMenu>,
  run: () => Promise<unknown>,
  writes: () => readonly unknown[],
  stopsAt: string | RegExp,
): Promise<void> {
  const state = { ended: false, failure: null as unknown };
  void run().then(
    () => {
      state.ended = true;
    },
    (failure: unknown) => {
      state.ended = true;
      state.failure = failure;
    },
  );
  for (let turn = 0; turn < SETTLE_TURNS && !state.ended && guard.trace.stoppedAt === null; turn += 1) {
    await new Promise((done) => setImmediate(done));
  }
  const reached = guard.trace.steps.join(' > ');
  assert.deepEqual(writes(), [], `the flow wrote before a confirming step; steps: ${reached}`);
  const message = `the flow did not stop at the confirming step; steps: ${reached}; failure: ${String(state.failure)}`;
  assert.notEqual(guard.trace.stoppedAt, null, message);
  if (typeof stopsAt === 'string') assert.equal(guard.trace.stoppedAt, stopsAt, message);
  else assert.match(guard.trace.stoppedAt ?? '', stopsAt, message);
}
