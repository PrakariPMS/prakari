import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';

import { OFFICE_TIMEZONE, pinnedEnv } from './environment.ts';

const BEFORE_MIDNIGHT_IN_HONOLULU = '2026-11-10T09:30:00Z';
const SCRIPT = `
const instant = new Date(process.argv[1]);
const pad = (n) => String(n).padStart(2, '0');
console.log(instant.getFullYear() + '-' + pad(instant.getMonth() + 1) + '-' + pad(instant.getDate()));
`;

function machineDate(env: NodeJS.ProcessEnv): string {
  return execFileSync('node', ['-e', SCRIPT, BEFORE_MIDNIGHT_IN_HONOLULU], { env, encoding: 'utf8' }).trim();
}

test('a machine at 23:30 in Honolulu runs the suite on the office date, not its own', () => {
  const machine = { ...process.env, TZ: 'Pacific/Honolulu' };
  assert.equal(machineDate(machine), '2026-11-09');
  assert.equal(machineDate(pinnedEnv(machine)), '2026-11-10');
});

test('the pinned timezone is the one the demo seeds its office in', () => {
  const demo = readFileSync(join(import.meta.dirname, '..', '..', 'src', 'demo.rs'), 'utf8');
  assert.match(demo, new RegExp(`const TIMEZONE: &str = "${OFFICE_TIMEZONE}";`));
});
