import { randomUUID } from 'node:crypto';
import { readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';

import { failureSummaryTail, type FailureLogPaths } from './failures.ts';

const BROWSER_TEST_SUFFIX = '.test.ts';
const UNIT_TEST_SUFFIX = '.unit.test.ts';
const DEFAULT_SHARDS = 10;

export const DURATIONS_FILE = 'prakari-browser-durations.json';

export type FileResult = {
  file: string;
  code: number;
  milliseconds: number;
  keptDirectory?: string | null;
  logs?: FailureLogPaths | null;
  tail?: string;
};
export type DurationRecord = Record<string, number>;
export type Weighting = { weight: (file: string) => number; measured: number; total: number; summary: string };
export type DurationIo = {
  read(path: string): string | null;
  write(path: string, text: string): void;
  rename(from: string, to: string): void;
};

export function durationsPath(gitCommonDir: string): string {
  return join(gitCommonDir, DURATIONS_FILE);
}

function isValidDuration(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value > 0;
}

function sanitizeDurations(raw: unknown): DurationRecord {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return {};
  const clean: DurationRecord = {};
  for (const [key, value] of Object.entries(raw)) {
    if (isValidDuration(value)) clean[key] = value;
  }
  return clean;
}

export function parseDurations(text: string): DurationRecord {
  try {
    return sanitizeDurations(JSON.parse(text));
  } catch {
    return {};
  }
}

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

export function buildWeighting(
  files: string[],
  record: unknown,
  size: (file: string) => number,
): Weighting {
  const durations = sanitizeDurations(record);
  const measuredFiles = files.filter((file) => Object.hasOwn(durations, basename(file)));
  if (measuredFiles.length === 0) {
    const sizes = new Map(files.map((file) => [file, size(file)]));
    return {
      weight: (file) => sizes.get(file) ?? size(file),
      measured: 0,
      total: files.length,
      summary: 'weights: file size',
    };
  }
  const weights = new Map<string, number>();
  for (const file of measuredFiles) {
    weights.set(file, durations[basename(file)]);
  }
  const unmeasuredFiles = files.filter((file) => !weights.has(file));
  if (unmeasuredFiles.length > 0) {
    const ratios = measuredFiles
      .map((file) => ({ seconds: durations[basename(file)], bytes: size(file) }))
      .filter((entry) => Number.isFinite(entry.bytes) && entry.bytes > 0)
      .map((entry) => entry.seconds / entry.bytes);
    const rate = ratios.length > 0 ? median(ratios) : null;
    const fallbackSeconds = median(measuredFiles.map((file) => durations[basename(file)]));
    for (const file of unmeasuredFiles) {
      const bytes = size(file);
      weights.set(file, rate !== null ? bytes * rate : fallbackSeconds);
    }
  }
  return {
    weight: (file) => weights.get(file) ?? size(file),
    measured: measuredFiles.length,
    total: files.length,
    summary: `weights: measured for ${measuredFiles.length} of ${files.length} files`,
  };
}

export function mergeDurations(
  existing: unknown,
  results: FileResult[],
): DurationRecord {
  const merged = sanitizeDurations(existing);
  for (const result of results) {
    const seconds = result.milliseconds / 1000;
    if (result.code === 0 && isValidDuration(seconds)) {
      merged[basename(result.file)] = seconds;
    }
  }
  const kept: DurationRecord = {};
  for (const key of Object.keys(merged).sort()) {
    kept[key] = merged[key];
  }
  return kept;
}

const defaultDurationIo: DurationIo = {
  read(path: string): string | null {
    try {
      return readFileSync(path, 'utf8');
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') return null;
      throw error;
    }
  },
  write(path: string, text: string): void {
    writeFileSync(path, text);
  },
  rename(from: string, to: string): void {
    renameSync(from, to);
  },
};

function cleanupTemporary(path: string): void {
  try {
    rmSync(path, { force: true });
  } catch {
    return;
  }
}

function formatRecordWarning(path: string, error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  const singleLine = message.replace(/\r?\n/g, ' ').trim();
  return `could not write duration record ${path}: ${singleLine || 'unknown error'}`;
}

export function recordDurations(
  path: string,
  results: FileResult[],
  io: DurationIo = defaultDurationIo,
): string | null {
  const temporary = `${path}.${process.pid}.${randomUUID()}.tmp`;
  try {
    const raw = io.read(path);
    const existing = raw === null ? {} : parseDurations(raw);
    const updated = mergeDurations(existing, results);
    io.write(temporary, `${JSON.stringify(updated, null, 2)}\n`);
    io.rename(temporary, path);
    return null;
  } catch (error) {
    cleanupTemporary(temporary);
    return formatRecordWarning(path, error);
  }
}

export function discoverTestFiles(directory: string): string[] {
  return readdirSync(directory)
    .filter((name) => name.endsWith(BROWSER_TEST_SUFFIX) && !name.endsWith(UNIT_TEST_SUFFIX))
    .sort()
    .map((name) => join(directory, name));
}

export function chooseFiles(named: string[], directory: string): string[] {
  return named.length > 0 ? named.map((file) => resolve(file)) : discoverTestFiles(directory);
}

export function exitCode(results: FileResult[]): number {
  return results.some((result) => result.code !== 0) ? 1 : 0;
}

export function fileSize(file: string): number {
  return statSync(file).size;
}

export function splitShards(files: string[], count: number, weight: (file: string) => number): string[][] {
  const shards: string[][] = Array.from({ length: Math.max(1, Math.min(count, files.length)) }, () => []);
  const loads = shards.map(() => 0);
  const heaviestFirst = files.map((file) => ({ file, weight: weight(file) })).sort((a, b) => b.weight - a.weight || a.file.localeCompare(b.file));
  for (const { file, weight: size } of heaviestFirst) {
    const lightest = loads.indexOf(Math.min(...loads));
    shards[lightest].push(file);
    loads[lightest] += size;
  }
  return shards;
}

export function shardCount(env: NodeJS.ProcessEnv): number {
  const raw = env.PRAKARI_TEST_SHARDS;
  if (raw === undefined || raw === '') return DEFAULT_SHARDS;
  const count = Number(raw);
  if (!Number.isInteger(count) || count < 1) throw new Error('PRAKARI_TEST_SHARDS must be a positive integer');
  return count;
}

export function sessionName(file: string): string {
  return `prakari-${basename(file).slice(0, -BROWSER_TEST_SUFFIX.length)}`;
}

export function formatSummary(results: FileResult[], wallMilliseconds: number): string {
  const seconds = (milliseconds: number) => `${(milliseconds / 1000).toFixed(1)}s`;
  const ordered = [...results].sort((a, b) => a.file.localeCompare(b.file));
  const lines = ordered.map((result) => {
    const tail = typeof result.tail === 'string' ? result.tail : failureSummaryTail(result);
    return `${result.code === 0 ? 'PASS' : 'FAIL'} ${basename(result.file)} ${seconds(result.milliseconds)}${tail}`;
  });
  const failed = ordered.filter((result) => result.code !== 0);
  lines.push(`${results.length - failed.length} passed, ${failed.length} failed of ${results.length} files in ${seconds(wallMilliseconds)}`);
  if (failed.length > 0) lines.push(`failing files: ${failed.map((result) => basename(result.file)).join(', ')}`);
  return lines.join('\n');
}
