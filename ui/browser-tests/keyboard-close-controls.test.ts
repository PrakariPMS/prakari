import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { CloseBlockedPayload, DaySheetPayload, ReportPayload, SessionPayload } from '../src/lib/api/types.ts';
import { NO_VALUE } from '../src/lib/menu/ledger.ts';
import { reportTable } from '../src/lib/menu/reports.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, PERMISSIONS_PROBE } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { dollars, ledgerKit } from './ledger.ts';

const page = new Browser('prakari-keyboard-close-controls', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser } = ledgerKit(page);

const ENTRY_COLUMNS = ['entered_at', 'entered_by', 'tender', 'amount', 'entry_id'];
const ITEM_COLUMNS = ['item', 'office', 'amount', 'record'];
const LOCAL_DATETIME = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/;
const ENTRY_ID = /^[0-9A-Z]{26}$/;
const CARD_RECEIPTS = [250_000, 310_525, 64_975];
const CARD_SETTLED = '6240.00';
const CARD_REASON = 'Terminal batch is 15.00 short';
const OVERRIDE_REASON = 'Closing with the demo fees still unbilled';
const SECOND_OVERRIDE_REASON = 'Owner closes again after the correction';
const REOPEN_REASON = 'Payment was keyed to the wrong patient';
const OVERRIDE_PROMPT = 'Reason for closing with these outstanding';

async function read<T>(expression: string): Promise<T> {
  return (await page.evalScript(expression)).result as T;
}

async function signedInName(): Promise<string> {
  const response = await pageJson(page, '/api/session');
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return (response.body as SessionPayload).user_name;
}

async function sessionName(cookie: string): Promise<string> {
  const session = await asUser<SessionPayload>(cookie, '/api/session');
  assert.equal(session.status, 200);
  return session.body.user_name;
}

async function liveSheet(): Promise<DaySheetPayload> {
  const query = new URLSearchParams({ office_id: (await liveBook(page)).office_id });
  const response = await pageJson(page, `/api/day-sheet?${query.toString()}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as DaySheetPayload;
}

async function postReceipt(cookie: string, patientId: string, cents: number): Promise<void> {
  const reply = await asUser<unknown>(cookie, `/api/patients/${patientId}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: cents },
  });
  assert.equal(reply.status, 200, JSON.stringify(reply.body));
}

async function outstandingThrough(through: string): Promise<CloseBlockedPayload> {
  const response = await pageJson(page, '/api/close-period', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), through },
  });
  assert.equal(response.status, 409, JSON.stringify(response.body));
  return response.body as CloseBlockedPayload;
}

async function typeStep(text: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function closeAnywayByKeys(through: string, reason: string): Promise<number> {
  const blocked = await outstandingThrough(through);
  const items = blocked.blockers.reduce((sum, blocker) => sum + blocker.count, 0);
  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
  await typeStep(through);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${shortDate(through)}?`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Not closed. Outstanding through ${shortDate(through)}`);
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText(OVERRIDE_PROMPT);
  await typeStep(reason);
  await expect(page.getByTestId('command-menu')).toContainText(
    `Close the books through ${shortDate(through)} with ${items} items outstanding? Your name and reason are recorded.`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${shortDate(through)}`);
  return items;
}

async function reopenByKeys(after: string, reason: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'd', 'r']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reopen back to');
  await typeStep(after);
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for reopening');
  await typeStep(reason);
  await expect(page.getByTestId('command-menu')).toContainText(`Reopen the books after ${shortDate(after)}?`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Reopened the books. Closed through ${shortDate(after)}`);
}

async function openReport(key: string, title: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press(key);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText(title);
}

async function shownRows(): Promise<string[][]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
}

async function columnKeys(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`);
}

async function drillRow(position: number): Promise<void> {
  for (let step = 0; step < position; step += 1) await page.press('j');
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
}

async function liveReport(name: string): Promise<ReportPayload> {
  const response = await pageJson(page, `/api/reports/${name}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as ReportPayload;
}

async function historyRowShown(day: string): Promise<{ shown: string[]; live: ReportPayload['rows'][number]['cells'] }> {
  const live = await liveReport('close_history');
  const cells = live.rows.find((row) => row.key === day)?.cells;
  assert.ok(cells, `no close history row for ${day}`);
  await pressSequence(page, ['Control+Space', 'd', 'h']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Close history');
  const shown = await read<string[]>(
    `Array.from(document.querySelectorAll('[data-testid="report-row"][data-key="${day}"] td')).map((cell) => cell.textContent)`,
  );
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  return { shown, live: cells };
}

test('d d c settles 6240.00 against three card receipts entered by two people and t t lists the 15.00 difference whose drill shows who entered each', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const managerName = await signedInName();
  const book = await liveBook(page);
  const patientId = book.appointments[0]?.patient_id;
  assert.ok(patientId);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const billing = await sessionFor(DEMO_USERS.billing);
  assert.equal((await liveSheet()).card_undeposited_cents, 0);
  const takers = [frontDesk, billing, frontDesk];
  for (const [index, cents] of CARD_RECEIPTS.entries()) await postReceipt(takers[index] ?? frontDesk, patientId, cents);
  const today = (await liveSheet()).day;
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'd', 'd']);
  await expect(page.getByTestId('menu-row-card')).toContainText('Undeposited $6255.00');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Card settlement amount');
  await typeStep(CARD_SETTLED);
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for the difference');
  await typeStep(CARD_REASON);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Card settled $6240.00');

  await openReport('t', 'Close exceptions');
  const shown = await shownRows();
  const cardRows = shown.filter((cells) => cells[1] === 'Card settlement difference');
  assert.equal(cardRows.length, 1);
  assert.deepEqual(cardRows[0]?.slice(1), ['Card settlement difference', shortDate(today), book.office_name, '$15.00', CARD_REASON, managerName]);
  await drillRow(shown.findIndex((cells) => cells[1] === 'Card settlement difference'));
  await expect(page.getByTestId('report-title')).toHaveText('Close exceptions · Undeposited entries');
  assert.deepEqual(await columnKeys(), ENTRY_COLUMNS);
  const entries = await shownRows();
  assert.deepEqual(
    entries.map((cells) => [cells[1], cells[2], cells[3]]),
    [
      [await sessionName(frontDesk), 'card', '$2500.00'],
      [await sessionName(billing), 'card', '$3105.25'],
      [await sessionName(frontDesk), 'card', '$649.75'],
    ],
  );
  for (const cells of entries) {
    assert.match(cells[0] ?? '', LOCAL_DATETIME);
    assert.match(cells[4] ?? '', ENTRY_ID);
  }
  assert.equal(new Set(entries.map((cells) => cells[4])).size, 3);
  assert.deepEqual(await page.locator('[data-testid="report-totals"] td').allTextContents(), ['Total', '—', '—', '$6255.00', '—']);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('d c o with a reason closes through today and t t lists Closed with override under the manager with the reason and Enter lists its items with no patient name', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const managerName = await signedInName();
  const book = await liveBook(page);
  const today = (await liveSheet()).day;
  assert.equal((await liveSheet()).closed_through, null);
  await page.startKeyboardOnly();

  const outstanding = await outstandingThrough(today);
  assert.deepEqual(outstanding.blockers.map((blocker) => blocker.kind), ['unbilled_procedure']);
  const items = await closeAnywayByKeys(today, OVERRIDE_REASON);
  assert.equal(items, outstanding.blockers[0]?.count);

  await openReport('t', 'Close exceptions');
  const shown = await shownRows();
  assert.deepEqual(shown[0]?.slice(1), ['Closed with override', shortDate(today), NO_VALUE, NO_VALUE, OVERRIDE_REASON, managerName]);
  assert.match(shown[0]?.[0] ?? '', LOCAL_DATETIME);
  await drillRow(0);
  await expect(page.getByTestId('report-title')).toHaveText('Close exceptions · Outstanding items');
  assert.deepEqual(await columnKeys(), ITEM_COLUMNS);
  const listed = await shownRows();
  const aged = (await liveReport('aged_unbilled')).rows;
  assert.equal(listed.length, items);
  assert.deepEqual(
    listed.map((cells) => [cells[0], cells[1], cells[3]]).sort(),
    aged.map((row) => ['Procedure never billed', book.office_name, row.key]).sort(),
  );
  assert.deepEqual(
    listed.map((cells) => cells[2]).sort(),
    aged.map((row) => dollars(row.cells[3] as number)).sort(),
  );
  const everything = await read<string>('document.querySelector(\'[data-testid="report-card"]\').textContent');
  for (const row of aged) assert.ok(!everything.includes(String(row.cells[0])), 'a patient name is on the drill');
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('d r reopens the closed day with a reason, t t lists Reopened under the manager and Close history reads today as not closed until the owner closes again', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const managerName = await signedInName();
  const today = (await liveSheet()).day;
  const yesterday = shiftDate(today, -1);
  assert.equal((await liveSheet()).closed_through, today);
  await page.startKeyboardOnly();

  const closed = await historyRowShown(today);
  assert.equal(closed.live[1], managerName);

  await reopenByKeys(yesterday, REOPEN_REASON);
  assert.equal((await liveSheet()).closed_through, yesterday);

  await openReport('t', 'Close exceptions');
  const shown = await shownRows();
  assert.deepEqual(shown[0]?.slice(1), ['Reopened', shortDate(yesterday), NO_VALUE, NO_VALUE, REOPEN_REASON, managerName]);
  assert.match(shown[0]?.[0] ?? '', LOCAL_DATETIME);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  const reopened = await historyRowShown(today);
  assert.equal(reopened.live[1], 'Not closed');
  assert.equal(reopened.shown[1], 'Not closed');

  await page.endKeyboardOnly();
  await page.signInAs(DEMO_USERS.owner);
  await page.open('/');
  await page.waitUntilAll([PERMISSIONS_PROBE], 'loaded permissions without schedule.view');
  const ownerName = await signedInName();
  assert.notEqual(ownerName, managerName);
  await page.startKeyboardOnly();
  await closeAnywayByKeys(today, SECOND_OVERRIDE_REASON);
  const closedAgain = await historyRowShown(today);
  assert.equal(closedAgain.live[1], ownerName);
  assert.equal(closedAgain.shown[1], ownerName);
  assert.equal(closedAgain.live[3], today);
});
