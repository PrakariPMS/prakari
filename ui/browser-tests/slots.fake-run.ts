import { existsSync } from 'node:fs';
import { setTimeout as delay } from 'node:timers/promises';

import { acquireSlot } from './slots.ts';

const [directory, slots, mode, finishFile] = process.argv.slice(2);
process.on('SIGTERM', () => process.exit(143));
process.on('SIGINT', () => process.exit(130));

async function work(): Promise<number> {
  console.log('HELD');
  if (mode === 'throw') throw new Error('fake run failed');
  if (mode === 'fail') return 1;
  while (mode === 'wait' && !existsSync(finishFile)) await delay(20);
  return 0;
}

const release = await acquireSlot({ directory, slots: Number(slots), branch: `branch-${process.pid}`, pollMs: 20 });
try {
  process.exitCode = await work();
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
} finally {
  release();
}
