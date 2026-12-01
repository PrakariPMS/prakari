export const DEFAULT_WAIT_MS = 5_000;
const MIN_WAIT_MS = 1_000;
const MAX_WAIT_MS = 120_000;
const WAIT_VARIABLE = 'PRAKARI_TEST_WAIT_MS';

export function readWaitMs(env: NodeJS.ProcessEnv): number {
  const raw = env[WAIT_VARIABLE];
  if (raw === undefined || raw === '') return DEFAULT_WAIT_MS;
  if (!/^[0-9]+$/.test(raw)) throw new Error(waitError(raw));
  const value = Number(raw);
  if (!Number.isInteger(value) || value < MIN_WAIT_MS || value > MAX_WAIT_MS) throw new Error(waitError(raw));
  return value;
}

function waitError(raw: string): string {
  return `${WAIT_VARIABLE} must be a whole number from ${MIN_WAIT_MS} to ${MAX_WAIT_MS}, not ${JSON.stringify(raw)}`;
}

let cached: number | undefined;

export function waitDeadline(): number {
  if (cached === undefined) cached = readWaitMs(process.env);
  return cached;
}

export function announceWait(env: NodeJS.ProcessEnv, write: (line: string) => void): number {
  const ms = readWaitMs(env);
  if (ms !== DEFAULT_WAIT_MS) write(`wait deadline ${ms}ms`);
  return ms;
}

export function browserTestEnv(env: NodeJS.ProcessEnv, extra: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const next: NodeJS.ProcessEnv = { ...env, ...extra };
  const raw = env[WAIT_VARIABLE];
  if (raw === undefined || raw === '') delete next[WAIT_VARIABLE];
  else next[WAIT_VARIABLE] = raw;
  return next;
}
