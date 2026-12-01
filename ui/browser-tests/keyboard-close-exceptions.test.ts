import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { DaySheetPayload, LedgerPayload, ReportPayload, SessionPayload } from '../src/lib/api/types.ts';
import { NO_VALUE } from '../src/lib/menu/ledger.ts';
import { reportTable } from '../src/lib/menu/reports.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';

const page = new Browser('prakari-keyboard-close-exceptions', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser } = ledgerKit(page);

const REPORT_PATH = '/api/reports/close_exceptions';
const COLUMNS = ['when', 'event', 'day', 'office', 'difference', 'reason', 'by'];
const ENTRY_COLUMNS = ['entered_at', 'entered_by', 'tender', 'amount', 'entry_id'];
const ITEM_COLUMNS = ['item', 'office', 'amount', 'record'];
const LOCAL_DATETIME = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/;
const ENTRY_ID = /^[0-9A-Z]{26}$/;
const CARD_REASON = 'Processor settled less than the receipts posted';
const OVERRIDE_REASON = 'Owner approved closing with the card shortfall open';
const REOPEN_REASON = 'A payment was posted to the wrong patient';
const DEMO_BANK_REASON = 'Insurer check held for the next bank run';
const DEMO_BANK_SHORTFALL = '$165.00';
const CARD_RECEIPTS = [250_000, 310_525, 64_975];
const CARD_SETTLED = 624_000;
const LATE_CARD_RECEIPT = 5_000;

type Seed = {
  today: string;
  yesterday: string;
  officeName: string;
  managerName: string;
  frontDeskName: string;
  billingName: string;
};

let seeded: Seed | null = null;

async function read<T>(expression: string): Promise<T> {
  return (await page.evalScript(expression)).result as T;
}

async function userName(cookie: string): Promise<string> {
  const session = await asUser<SessionPayload>(cookie, '/api/session');
  assert.equal(session.status, 200);
  return session.body.user_name;
}

async function postOk(cookie: string, path: string, body: Record<string, unknown>): Promise<void> {
  const reply = await asUser<unknown>(cookie, path, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), ...body },
  });
  assert.ok(reply.status === 200 || reply.status === 201, `${path} answered ${reply.status}: ${JSON.stringify(reply.body)}`);
}

async function seedExceptions(): Promise<Seed> {
  if (seeded !== null) return seeded;
  const book = await liveBook(page);
  const patientId = book.appointments[0]?.patient_id;
  assert.ok(patientId);
  const today = book.date;
  const manager = await sessionFor(DEMO_USERS.manager);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const billing = await sessionFor(DEMO_USERS.billing);
  const takers = [frontDesk, billing, frontDesk];
  for (const [index, cents] of CARD_RECEIPTS.entries()) {
    await postOk(takers[index] ?? frontDesk, `/api/patients/${patientId}/receipts`, { tender: 'card', amount_cents: cents });
  }
  await postOk(manager, '/api/deposits', { office_id: book.office_id, kind: 'card', amount_cents: CARD_SETTLED, reason: CARD_REASON });
  await postOk(frontDesk, `/api/patients/${patientId}/receipts`, { tender: 'card', amount_cents: LATE_CARD_RECEIPT });
  await postOk(manager, '/api/close-period', { through: today, override_reason: OVERRIDE_REASON });
  const yesterday = shiftDate(today, -1);
  await postOk(manager, '/api/reopen-period', { through: yesterday, reason: REOPEN_REASON });
  seeded = {
    today,
    yesterday,
    officeName: book.office_name,
    managerName: await userName(manager),
    frontDeskName: await userName(frontDesk),
    billingName: await userName(billing),
  };
  return seeded;
}

async function reverseCardReceipt(patientId: string, takerCookie: string, managerCookie: string, cents: number): Promise<void> {
  await postOk(takerCookie, `/api/patients/${patientId}/receipts`, { tender: 'card', amount_cents: cents });
  const ledger = await asUser<LedgerPayload>(managerCookie, `/api/patients/${patientId}/ledger`);
  const receipt = ledger.body.rows.find((row) => row.tender === 'card' && row.amount_cents === cents);
  assert.ok(receipt);
  await postOk(managerCookie, `/api/journal-entries/${receipt.entry_id}/reverse`, {});
}

async function openCloseExceptions(): Promise<ReportPayload> {
  const live = await pageJson(page, REPORT_PATH);
  assert.equal(live.status, 200, JSON.stringify(live.body));
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  const row = page.getByTestId('menu-row-close_exceptions');
  await expect(row).toContainText('Close exceptions');
  await expect(row).toContainText('t');
  await page.press('t');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Close exceptions');
  return live.body as ReportPayload;
}

async function shownRows(): Promise<string[][]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
}

async function columnKeys(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`);
}

async function totalsShown(): Promise<string[]> {
  return page.locator('[data-testid="report-totals"] td').allTextContents();
}

async function openRow(position: number): Promise<void> {
  for (let step = 0; step < position; step += 1) await page.press('j');
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
}

test('Control+Space t t lists the reopen, the override close, the card shortfall and the bank shortfall newest first, each with its day, office, difference, reason and the person', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seed = await seedExceptions();
  await page.startKeyboardOnly();
  const live = await openCloseExceptions();

  assert.deepEqual(await columnKeys(), COLUMNS);
  assert.deepEqual(live.columns.map((column) => column.key), COLUMNS);
  const shown = await shownRows();
  assert.deepEqual(shown, reportTable(live).rows.map((row) => row.cells));
  assert.deepEqual(
    shown.map((cells) => cells.slice(1)),
    [
      ['Reopened', shortDate(seed.yesterday), NO_VALUE, NO_VALUE, REOPEN_REASON, seed.managerName],
      ['Closed with override', shortDate(seed.today), NO_VALUE, NO_VALUE, OVERRIDE_REASON, seed.managerName],
      ['Card settlement difference', shortDate(seed.today), seed.officeName, '$15.00', CARD_REASON, seed.managerName],
      ['Deposit difference', shortDate(seed.today), seed.officeName, DEMO_BANK_SHORTFALL, DEMO_BANK_REASON, seed.managerName],
    ],
  );
  for (const cells of shown) assert.match(cells[0] ?? '', LOCAL_DATETIME);
  assert.deepEqual(
    live.rows.map((row) => row.drill?.split(':')[0] ?? null),
    [null, 'close', 'deposit', 'deposit'],
  );
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('Close history names no one for a reopened day until the second close, while the days before the reopen stay with the first closer', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seed = await seedExceptions();
  await page.startKeyboardOnly();
  const history = await pageJson(page, '/api/reports/close_history');
  assert.equal(history.status, 200, JSON.stringify(history.body));
  const rows = (history.body as ReportPayload).rows;
  const cellsOf = (day: string) => rows.find((row) => row.key === day)?.cells;
  assert.deepEqual(cellsOf(seed.today)?.slice(1), ['Not closed', null, null]);
  assert.equal(cellsOf(seed.yesterday)?.[1], seed.managerName);
  assert.equal(cellsOf(seed.yesterday)?.[3], seed.today);
});

test('Enter on the card shortfall opens the card receipts since the previous card deposit, summing 6255.00, each with who entered it', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seed = await seedExceptions();
  await page.startKeyboardOnly();
  await openCloseExceptions();

  await openRow(2);
  await expect(page.getByTestId('report-title')).toHaveText('Close exceptions · Undeposited entries');
  assert.deepEqual(await columnKeys(), ENTRY_COLUMNS);
  const shown = await shownRows();
  assert.deepEqual(
    shown.map((cells) => [cells[1], cells[2], cells[3]]),
    [
      [seed.frontDeskName, 'card', '$2500.00'],
      [seed.billingName, 'card', '$3105.25'],
      [seed.frontDeskName, 'card', '$649.75'],
    ],
  );
  for (const cells of shown) {
    assert.match(cells[0] ?? '', LOCAL_DATETIME);
    assert.match(cells[4] ?? '', ENTRY_ID);
  }
  assert.equal(new Set(shown.map((cells) => cells[4])).size, 3);
  assert.deepEqual(await totalsShown(), ['Total', '—', '—', '$6255.00', '—']);

  await page.press('Backspace');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('Enter on the override close lists the outstanding items by kind and office with no patient name', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seed = await seedExceptions();
  await page.startKeyboardOnly();
  await openCloseExceptions();

  await openRow(1);
  await expect(page.getByTestId('report-title')).toHaveText('Close exceptions · Outstanding items');
  assert.deepEqual(await columnKeys(), ITEM_COLUMNS);
  const shown = await shownRows();
  const cardItem = shown.filter((cells) => cells[0] === 'Card settlement difference');
  assert.deepEqual(cardItem, [['Card settlement difference', seed.officeName, '$65.00', '']]);
  const unbilled = shown.filter((cells) => cells[0] === 'Procedure never billed');
  assert.ok(unbilled.length > 0);
  for (const cells of unbilled) {
    assert.equal(cells[1], seed.officeName);
    assert.match(cells[3] ?? '', ENTRY_ID);
  }
  assert.equal(shown.length, cardItem.length + unbilled.length + shown.filter((cells) => cells[0] === 'Payer payment unapplied').length);
  const everything = await read<string>('document.querySelector(\'[data-testid="report-card"]\').textContent');
  const aged = await pageJson(page, '/api/reports/aged_unbilled');
  const agedRows = (aged.body as ReportPayload).rows;
  assert.deepEqual(unbilled.map((cells) => cells[3]).sort(), agedRows.map((row) => row.key).sort());
  for (const row of agedRows) assert.ok(!everything.includes(String(row.cells[0])), 'a patient name is on the drill');
  await page.press('Escape');
});

const BANK_RECEIPTS = [
  { tender: 'cash', cents: 7_325, shown: '$73.25' },
  { tender: 'check', cents: 2_410, shown: '$24.10' },
];
const BANK_WINDOW_REVERSED_CARD_CENTS = 4_001;
const BANK_BALANCE_LEFT_BY_DEMO_DEPOSIT = 16_500;
const BANK_SHORT_BY = 100;
const BANK_SHORT_REASON = 'Teller counted one dollar less than the slip';

test('Enter on the bank shortfall opens the cash and check receipts of that deposit with who entered each and no card receipt', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seed = await seedExceptions();
  const book = await liveBook(page);
  const patientId = book.appointments[0]?.patient_id;
  assert.ok(patientId);
  const manager = await sessionFor(DEMO_USERS.manager);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const billing = await sessionFor(DEMO_USERS.billing);
  const takers = [frontDesk, billing];
  for (const [index, receipt] of BANK_RECEIPTS.entries()) {
    await postOk(takers[index] ?? frontDesk, `/api/patients/${patientId}/receipts`, { tender: receipt.tender, amount_cents: receipt.cents });
  }
  await postOk(frontDesk, `/api/patients/${patientId}/receipts`, { tender: 'card', amount_cents: LATE_CARD_RECEIPT });
  await reverseCardReceipt(patientId, frontDesk, manager, BANK_WINDOW_REVERSED_CARD_CENTS);
  const covered = BANK_RECEIPTS.reduce((total, receipt) => total + receipt.cents, 0);
  await postOk(manager, '/api/deposits', {
    office_id: book.office_id,
    kind: 'bank',
    amount_cents: BANK_BALANCE_LEFT_BY_DEMO_DEPOSIT + covered - BANK_SHORT_BY,
    reason: BANK_SHORT_REASON,
  });
  await page.startKeyboardOnly();
  const live = await openCloseExceptions();

  const shortfall = live.rows.findIndex((row) => row.cells[1] === 'Deposit difference' && row.cells[4] === BANK_SHORT_BY);
  assert.notEqual(shortfall, -1);
  assert.equal(live.rows[shortfall]?.cells[5], BANK_SHORT_REASON);
  await openRow(shortfall);
  await expect(page.getByTestId('report-title')).toHaveText('Close exceptions · Undeposited entries');
  assert.deepEqual(await columnKeys(), ENTRY_COLUMNS);
  const shown = await shownRows();
  assert.deepEqual(
    shown.map((cells) => [cells[1], cells[2], cells[3]]),
    [
      [seed.frontDeskName, 'cash', BANK_RECEIPTS[0]?.shown],
      [seed.billingName, 'check', BANK_RECEIPTS[1]?.shown],
    ],
  );
  for (const cells of shown) {
    assert.match(cells[0] ?? '', LOCAL_DATETIME);
    assert.match(cells[4] ?? '', ENTRY_ID);
  }
  assert.deepEqual(await totalsShown(), ['Total', '—', '—', '$97.35', '—']);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

const REVERSED_CARD_CENTS = 2_013;
const KEPT_CARD_CENTS = 3_017;
const CARD_SHORT_BY = 100;

async function cardUndeposited(cookie: string, officeId: string): Promise<number> {
  const sheet = await asUser<DaySheetPayload>(cookie, `/api/day-sheet?office_id=${officeId}`);
  assert.equal(sheet.status, 200, JSON.stringify(sheet.body));
  return sheet.body.card_undeposited_cents;
}

test('Enter on a card shortfall lists a reversed card receipt and its reversal as card entries with the person who entered each', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const seed = await seedExceptions();
  const book = await liveBook(page);
  const patientId = book.appointments[0]?.patient_id;
  assert.ok(patientId);
  const manager = await sessionFor(DEMO_USERS.manager);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const billing = await sessionFor(DEMO_USERS.billing);
  await postOk(manager, '/api/deposits', {
    office_id: book.office_id,
    kind: 'card',
    amount_cents: await cardUndeposited(manager, book.office_id),
  });
  await postOk(billing, `/api/patients/${patientId}/receipts`, { tender: 'card', amount_cents: KEPT_CARD_CENTS });
  await reverseCardReceipt(patientId, frontDesk, manager, REVERSED_CARD_CENTS);
  await postOk(manager, '/api/deposits', {
    office_id: book.office_id,
    kind: 'card',
    amount_cents: KEPT_CARD_CENTS - CARD_SHORT_BY,
    reason: CARD_REASON,
  });
  await page.startKeyboardOnly();
  const live = await openCloseExceptions();

  const shortfall = live.rows.findIndex((row) => row.cells[1] === 'Card settlement difference' && row.cells[4] === CARD_SHORT_BY);
  assert.notEqual(shortfall, -1);
  await openRow(shortfall);
  const shown = await shownRows();
  assert.deepEqual(
    shown.map((cells) => [cells[1], cells[2], cells[3]]),
    [
      [seed.billingName, 'card', '$30.17'],
      [seed.frontDeskName, 'card', '$20.13'],
      [seed.managerName, 'card', '-$20.13'],
    ],
  );
  assert.deepEqual(await totalsShown(), ['Total', '—', '—', '$30.17', '—']);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});
