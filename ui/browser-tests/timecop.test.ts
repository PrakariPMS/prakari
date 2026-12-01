import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { SessionPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, PERMISSIONS_PROBE } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests } from './keyboard.ts';

const page = new Browser('prakari-timecop', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const MINUTE_MS = 60_000;

test('browser timecop advances virtual timers and Date without sleeping in real time', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  await page.startKeyboardOnly();
  await page.timecop.installBrowser({ freeze: true, now: '2031-05-01T12:00:00Z' });
  const installed = await page.evaluate(() => {
    const events: Array<{ label: string; at: number }> = [];
    (globalThis as unknown as { __tcEvents: Array<{ label: string; at: number }> }).__tcEvents = events;
    setTimeout(() => events.push({ label: 'ten-sec', at: Date.now() }), 10_000);
    const intervalId = setInterval(() => {
      events.push({ label: 'tick', at: Date.now() });
      if (events.filter((entry) => entry.label === 'tick').length === 2) clearInterval(intervalId);
    }, 3_000);
    return Date.now();
  });
  assert.equal(installed, Date.parse('2031-05-01T12:00:00Z'));

  const startedReal = Date.now();
  const advanced = await page.timecop.advanceBrowser(12_000);
  assert.ok(Date.now() - startedReal < 3_000, 'advancing 12s of virtual time should finish immediately');
  assert.equal(advanced.now, Date.parse('2031-05-01T12:00:12Z'));
  assert.equal(advanced.fired, 3);

  const recorded = await page.evaluate(
    () => (globalThis as unknown as { __tcEvents: Array<{ label: string; at: number }> }).__tcEvents,
  );
  assert.deepEqual(recorded, [
    { label: 'tick', at: Date.parse('2031-05-01T12:00:03Z') },
    { label: 'tick', at: Date.parse('2031-05-01T12:00:06Z') },
    { label: 'ten-sec', at: Date.parse('2031-05-01T12:00:10Z') },
  ]);
});

test('full-stack timecop freezes server time for the day book and expires an idle session on advance', async () => {
  const frozen = await page.timecop.freeze('2031-07-16T15:00:00Z');
  assert.equal(frozen.mode, 'freeze');
  assert.equal(frozen.server_now, '2031-07-16T15:00:00.000Z');

  await page.signInAs(DEMO_USERS.manager);
  await page.open('/');
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
    'four operatory headers and loaded permissions',
  );
  await page.startKeyboardOnly();

  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', '2031-07-16');
  const sessionBefore = await pageJson(page, '/api/session');
  assert.equal(sessionBefore.status, 200);
  assert.equal((sessionBefore.body as SessionPayload).server_now, '2031-07-16T15:00:00.000Z');

  const advanced = await page.timecop.advance(31 * MINUTE_MS);
  assert.equal(advanced.server_now, '2031-07-16T15:31:00.000Z');

  const sessionAfter = await pageJson(page, '/api/session');
  assert.equal(sessionAfter.status, 401);
});

test('page.reset automatically returns the server clock to system time after a time-traveled test', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  await page.startKeyboardOnly();
  const status = await page.timecop.status();
  assert.equal(status.mode, 'system');
  assert.ok(Math.abs(status.offset_ms) < 5_000, `expected system clock offset near 0, got ${status.offset_ms}`);
});
