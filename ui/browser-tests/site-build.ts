import { mkdirSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';

import { acquireSlot } from './slots.ts';

const SOURCE_FILES = ['index.html', 'package.json', 'package-lock.json', 'vite.config.ts', 'svelte.config.js', 'tsconfig.json'];
const SOURCE_DIRECTORIES = ['src', 'public'];
const SOURCE_PATTERN = /^(\.env(\..+)?|postcss\.config\..+)$/;
const BUILT_MARKER = join('dist', 'index.html');

function newestModification(path: string): number {
  const stats = statSync(path, { throwIfNoEntry: false });
  if (stats === undefined) return 0;
  if (!stats.isDirectory()) return stats.mtimeMs;
  return Math.max(0, ...readdirSync(path).map((name) => newestModification(join(path, name))));
}

export function siteIsCurrent(uiDirectory: string): boolean {
  const built = statSync(join(uiDirectory, BUILT_MARKER), { throwIfNoEntry: false });
  if (built === undefined) return false;
  const patterned = readdirSync(uiDirectory).filter((name) => SOURCE_PATTERN.test(name));
  const sources = [...SOURCE_DIRECTORIES, ...SOURCE_FILES, ...patterned].map((name) => join(uiDirectory, name));
  return Math.max(...sources.map(newestModification)) <= built.mtimeMs;
}

export async function ensureSite(
  uiDirectory: string,
  lockDirectory: string,
  branch: string,
  build: () => Promise<number>,
  log: (line: string) => void = (line) => console.error(line),
): Promise<number> {
  mkdirSync(lockDirectory, { recursive: true });
  const release = await acquireSlot({
    directory: lockDirectory,
    slots: 1,
    branch,
    log: () => log('waiting for another run in this worktree to finish building ui/dist'),
  });
  try {
    if (siteIsCurrent(uiDirectory)) return 0;
    return await build();
  } finally {
    release();
  }
}
