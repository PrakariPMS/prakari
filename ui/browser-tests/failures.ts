import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';

export const FAILURES_DIRECTORY = 'prakari-browser-failures';
export const FAILURE_KEEP_COUNT = 30;

const FAILURE_NAME = /^\d{4}-\d{2}-\d{2}T\d{6}\.\d{3}Z-[A-Za-z0-9._-]+$/;
const SEGMENT_UNSAFE = /[^A-Za-z0-9._-]+/g;
const BROWSER_TEST_SUFFIX = '.test.ts';
const UNIT_TEST_SUFFIX = '.unit.test.ts';
const SESSION_PREFIX = 'prakari-';
const DECLARED_SESSION = /new Browser\(\s*'([^']+)'/g;

const KEPT_LOGS: { key: keyof FailureLogPaths; name: string }[] = [
  { key: 'tests', name: 'tests.log' },
  { key: 'demo', name: 'demo.log' },
  { key: 'database', name: 'database.log' },
];

export type FailureLogPaths = { tests: string | null; demo: string | null; database: string | null };

export type FailureKeepInput = {
  code: number | null;
  thrownError: string | null;
  gitCommonDir: string | null;
  branch: string;
  file: string;
  at: Date;
  logs: FailureLogPaths;
  runnerError: string | null;
};

export type FailureKeep = { directory: string | null; warning: string | null; tail: string };

export type FailureIo = {
  exists(path: string): boolean;
  copy(from: string, to: string): void;
  write(path: string, text: string): void;
  read(path: string): string;
  mkdir(path: string): void;
  readNames(directory: string): string[];
  remove(path: string): void;
};

const realFailureIo: FailureIo = {
  exists(path: string): boolean {
    return existsSync(path);
  },
  mkdir(path: string): void {
    mkdirSync(path, { recursive: true });
  },
  copy(from: string, to: string): void {
    copyFileSync(from, to);
  },
  write(path: string, text: string): void {
    writeFileSync(path, text);
  },
  read(path: string): string {
    return readFileSync(path, 'utf8');
  },
  readNames(directory: string): string[] {
    return readdirSync(directory);
  },
  remove(path: string): void {
    rmSync(path, { recursive: true, force: true });
  },
};

function oneLine(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  const single = message.replace(/\r?\n/g, ' ').trim();
  return single === '' ? 'unknown error' : single;
}

export function failureKeepWarning(file: string, error: unknown): string {
  return `could not keep browser failure logs for ${basename(file)}: ${oneLine(error)}`;
}

function failurePruneWarning(directory: string, error: unknown): string {
  return `could not prune browser failure logs in ${directory}: ${oneLine(error)}`;
}

function safePathSegment(value: string): string {
  const cleaned = value.replace(SEGMENT_UNSAFE, '-').replace(/^-+|-+$/g, '');
  if (cleaned === '' || cleaned === '.' || cleaned === '..') return 'unknown';
  return cleaned;
}

function failureStamp(at: Date): string {
  return at.toISOString().replace(/:/g, '');
}

export function failureDirectoryName(at: Date, branch: string, file: string): string {
  const stem = basename(file).replace(/\.test\.ts$/, '');
  return `${failureStamp(at)}-${safePathSegment(branch)}-${safePathSegment(stem)}`;
}

export function failureEntriesToPrune(names: string[], keep = FAILURE_KEEP_COUNT): string[] {
  const matching = names.filter((name) => FAILURE_NAME.test(name)).sort();
  if (matching.length <= keep) return [];
  return matching.slice(0, matching.length - keep);
}

function knownLogsTail(logs: FailureLogPaths): string {
  const parts: string[] = [];
  if (typeof logs.tests === 'string') parts.push(`tests ${logs.tests}`);
  if (typeof logs.demo === 'string') parts.push(`demo ${logs.demo}`);
  if (typeof logs.database === 'string') parts.push(`database ${logs.database}`);
  if (parts.length === 0) return '';
  return ` logs ${parts.join(' ')}`;
}

export function failureSummaryTail(result: {
  code: number;
  keptDirectory?: string | null;
  logs?: FailureLogPaths | null;
}): string {
  if (result.code === 0) return '';
  if (typeof result.keptDirectory === 'string' && result.keptDirectory !== '') return ` kept ${result.keptDirectory}`;
  if (result.logs == null) return '';
  return knownLogsTail(result.logs);
}

function decisionTail(input: FailureKeepInput, directory: string | null): string {
  const failed = input.code !== 0 || input.thrownError !== null;
  return failureSummaryTail({ code: failed ? 1 : 0, keptDirectory: directory, logs: input.logs });
}

export function failureOutputLine(file: string, path: string): string {
  return `${file} output kept at ${path}`;
}

function runnerLogText(input: FailureKeepInput, copied: number): string | null {
  if (input.runnerError !== null) return input.runnerError;
  if (input.thrownError !== null) return input.thrownError;
  if (copied === 0) return `test process exited with code ${input.code}`;
  return null;
}

function copyExistingLogs(directory: string, logs: FailureLogPaths, io: FailureIo): number {
  let copied = 0;
  for (const source of KEPT_LOGS) {
    const from = logs[source.key];
    if (from === null || !io.exists(from)) continue;
    io.copy(from, join(directory, source.name));
    copied += 1;
  }
  return copied;
}

function sessionFromTestName(name: string): string | null {
  if (!name.endsWith(BROWSER_TEST_SUFFIX) || name.endsWith(UNIT_TEST_SUFFIX)) return null;
  return `${SESSION_PREFIX}${name.slice(0, -BROWSER_TEST_SUFFIX.length)}`;
}

function declaredSessions(source: string): string[] {
  return [...source.matchAll(DECLARED_SESSION)].map((match) => match[1]);
}

function sessionsFor(name: string, source: string): string[] {
  const sessions = new Set<string>();
  const fromName = sessionFromTestName(name);
  if (fromName !== null) sessions.add(fromName);
  for (const session of declaredSessions(source)) sessions.add(session);
  return [...sessions];
}

function shotOwnedBy(name: string, own: string[], others: string[]): boolean {
  if (!name.endsWith('.png')) return false;
  let best = '';
  let owned = false;
  for (const session of [...own, ...others]) {
    if (!name.startsWith(`${session}-`)) continue;
    if (session.length > best.length) {
      best = session;
      owned = own.includes(session);
    } else if (session.length === best.length && own.includes(session)) {
      owned = true;
    }
  }
  return best !== '' && owned;
}

function siblingSessions(file: string, io: FailureIo): string[] {
  const folder = dirname(file);
  if (!io.exists(folder)) return [];
  const ownName = basename(file);
  const sessions: string[] = [];
  for (const name of io.readNames(folder)) {
    if (name === ownName || sessionFromTestName(name) === null) continue;
    const path = join(folder, name);
    if (!io.exists(path)) continue;
    sessions.push(...sessionsFor(name, io.read(path)));
  }
  return sessions;
}

function copyFailureScreenshots(file: string, directory: string, io: FailureIo): void {
  const shots = join(dirname(file), '..', 'test-results', 'browser');
  if (!io.exists(shots)) return;
  const pngs = io.readNames(shots).filter((name) => name.endsWith('.png'));
  if (pngs.length === 0) return;
  const source = io.exists(file) ? io.read(file) : '';
  const own = sessionsFor(basename(file), source);
  const others = siblingSessions(file, io);
  for (const name of pngs) {
    if (!shotOwnedBy(name, own, others)) continue;
    const from = join(shots, name);
    if (!io.exists(from)) continue;
    io.copy(from, join(directory, name));
  }
}

export function retainFailure(input: FailureKeepInput, io: FailureIo = realFailureIo): FailureKeep {
  if (input.code === 0 && input.thrownError === null) return { directory: null, warning: null, tail: '' };
  if (input.gitCommonDir === null) return { directory: null, warning: null, tail: decisionTail(input, null) };
  const root = join(input.gitCommonDir, FAILURES_DIRECTORY);
  let directory = '';
  try {
    directory = join(root, failureDirectoryName(input.at, input.branch, input.file));
    io.mkdir(directory);
    const copied = copyExistingLogs(directory, input.logs, io);
    copyFailureScreenshots(input.file, directory, io);
    const runnerText = runnerLogText(input, copied);
    if (runnerText !== null) io.write(join(directory, 'runner.log'), runnerText);
  } catch (error) {
    if (directory !== '') {
      try {
        io.remove(directory);
      } catch {
        return { directory: null, warning: failureKeepWarning(input.file, error), tail: decisionTail(input, null) };
      }
    }
    return { directory: null, warning: failureKeepWarning(input.file, error), tail: decisionTail(input, null) };
  }
  try {
    for (const stale of failureEntriesToPrune(io.readNames(root))) io.remove(join(root, stale));
  } catch (error) {
    return { directory, warning: failurePruneWarning(root, error), tail: decisionTail(input, directory) };
  }
  return { directory, warning: null, tail: decisionTail(input, directory) };
}
