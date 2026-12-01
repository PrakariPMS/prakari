import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect, PERMISSIONS_PROBE } from './browser.ts';
import { officeLocal } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence } from './keyboard.ts';
import { STUBBED_UTC_TIME, stubServerNow } from './server-clock.ts';

const page = new Browser('prakari-server-clock', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const MINUTE_MS = 60_000;
const TWO_DAYS_MS = 2 * 24 * 60 * MINUTE_MS;

async function openWithWorkstationBehind(behindMs: number, serverNow?: (real: string) => string): Promise<{ officeDay: string; token: string }> {
  const token = await page.signInAs(DEMO_USERS.manager);
  const officeDay = await stubServerNow(page, token, serverNow);
  await page.evalScript(`(() => { sessionStorage.setItem('__abClockOffsetMs', '${-behindMs}'); return true; })()`);
  await page.reload();
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
    'four operatory headers and loaded permissions',
  );
  await page.startKeyboardOnly();
  return { officeDay, token };
}

function longShort(day: string): string {
  const [year, month, date] = day.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, date)).toLocaleDateString('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric' });
}

function clockLabel(stamp: string): string {
  const [hours, minutes] = stamp.slice(11, 16).split(':').map(Number);
  return `${((hours + 11) % 12) + 1}:${String(minutes).padStart(2, '0')}`;
}

test('a workstation two days behind still opens the day book on the server day', async () => {
  const { officeDay } = await openWithWorkstationBehind(TWO_DAYS_MS);
  const workstationDay = await page.evaluate(() => new Date().toISOString().slice(0, 10));
  assert.notEqual(workstationDay, officeDay);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', officeDay);
});

test('a workstation two days behind is asked to close the books through the server day', async () => {
  const { officeDay } = await openWithWorkstationBehind(TWO_DAYS_MS);
  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(officeDay)}? Nothing can be posted on or before it.`);
  await page.press('Escape');
});

test('the now line sits at the server time when the workstation is two days behind', async () => {
  const stubbed = (day: string) => `${day}T${STUBBED_UTC_TIME}`;
  const { officeDay } = await openWithWorkstationBehind(TWO_DAYS_MS, stubbed);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', officeDay);
  const serverLocal = await officeLocal(page, stubbed(officeDay));
  await expect(page.getByTestId('now-pill')).toHaveText(clockLabel(serverLocal));
});

test('the clock notice names the minutes when the workstation is two days off', async () => {
  await openWithWorkstationBehind(TWO_DAYS_MS);
  await expect(page.getByTestId('clock-skew')).toHaveText("This computer's clock is off by 2880 minutes.");
});

test('the clock notice shows above five minutes of skew', async () => {
  await openWithWorkstationBehind(6 * MINUTE_MS);
  await expect(page.getByTestId('clock-skew')).toHaveText("This computer's clock is off by 6 minutes.");
});

test('the clock notice stays away below five minutes of skew', async () => {
  await openWithWorkstationBehind(4 * MINUTE_MS);
  await expect(page.getByTestId('clock-skew')).toHaveCount(0);
});
