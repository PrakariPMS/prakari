import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { CloseBlockedPayload, CloseBlockerPayload, DaySheetPayload } from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused, visitAllowing, visitCard } from './keyboard.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-day-end', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PRINT_PROBE = underPrintRules(`(() => {
  const shellRoot = document.querySelector('.app-shell');
  const card = document.querySelector('[data-testid="daysheet-card"]');
  const others = Array.from(shellRoot.children).filter((child) => child !== card);
  const cardDisplay = getComputedStyle(card).display;
  return {
    shell: others.map((child) => getComputedStyle(child).display),
    card: cardDisplay === 'none' ? 'hidden' : 'visible',
  };
})()`);

const BLOCKS = ['production', 'adjustments', 'collections', 'refunds', 'deposits', 'corrections'] as const;
type BlockName = (typeof BLOCKS)[number];
const CORRECTION_LABELS: Record<string, string> = { payment: 'Payment void', credit_return: 'Credit return' };
type Cells = string[];

function dollars(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const magnitude = Math.abs(cents);
  return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
}

function sentence(code: string): string {
  const words = code.replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function tenderName(tender: string): string {
  return tender === 'hsa' || tender === 'eft' ? tender.toUpperCase() : sentence(tender);
}

function expectedLines(sheet: DaySheetPayload, block: BlockName): Cells[] {
  switch (block) {
    case 'production':
      return sheet.production.lines.map((line) => [line.provider, String(line.count), '', dollars(line.cents)]);
    case 'adjustments':
      return sheet.adjustments.lines.map((line) => [sentence(line.account_role), String(line.count), '', dollars(line.cents)]);
    case 'collections':
      return sheet.collections.lines.map((line) => [tenderName(line.tender), String(line.count), '', dollars(line.cents)]);
    case 'refunds':
      return sheet.refunds.lines.map((line) => [tenderName(line.tender), String(line.count), '', dollars(line.cents)]);
    case 'deposits':
      return sheet.deposits.lines.map((line) => [
        'Deposit',
        '—',
        `Undeposited then ${dollars(line.undeposited_cents)}${line.reason === null ? '' : ` · ${line.reason}`}`,
        dollars(line.cents),
      ]);
    case 'corrections':
      return sheet.corrections.lines.map((line) => [CORRECTION_LABELS[line.kind] ?? 'Reversal', '—', '', dollars(line.cents)]);
  }
}

function expectedTotal(sheet: DaySheetPayload, block: BlockName): string {
  return dollars(sheet[block].total_cents);
}

async function linesShown(block: BlockName): Promise<Cells[]> {
  const fields = ['label', 'count', 'detail', 'amount'];
  const prefix = `[data-testid="daysheet-block"][data-block="${block}"] [data-testid="daysheet-line"]`;
  const columns = await Promise.all(fields.map((field) => page.locator(`${prefix} [data-field="${field}"]`).allTextContents()));
  return (columns[0] ?? []).map((_, index) => columns.map((column) => column[index] ?? ''));
}

async function totalShown(block: BlockName): Promise<string> {
  return page.locator(`[data-testid="daysheet-block"][data-block="${block}"] [data-testid="daysheet-total"]`).text();
}

async function assertShows(sheet: DaySheetPayload): Promise<void> {
  for (const block of BLOCKS) {
    assert.deepEqual(await linesShown(block), expectedLines(sheet, block), `${block} lines`);
    assert.equal(await totalShown(block), expectedTotal(sheet, block), `${block} total`);
  }
  await expect(page.getByTestId('daysheet-net')).toHaveText(dollars(sheet.net_production_cents));
  await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(sheet.undeposited_cents));
  await expect(page.getByTestId('daysheet-closed')).toHaveText(sheet.closed ? 'Books closed' : 'Books open');
}

async function signInManager(): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
}

async function officeId(): Promise<string> {
  return (await liveBook(page)).office_id;
}

async function liveSheet(day?: string): Promise<DaySheetPayload> {
  const query = new URLSearchParams({ office_id: await officeId() });
  if (day !== undefined) query.set('day', day);
  const response = await pageJson(page, `/api/day-sheet?${query.toString()}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as DaySheetPayload;
}

async function openSheet(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'd', 's']);
  await expect(page.getByTestId('daysheet-card')).toBeVisible();
}

async function shownDay(): Promise<string | null> {
  return page.getByTestId('daysheet-title').attribute('data-day');
}

async function chooseDay(day: string): Promise<void> {
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Day');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), day);
  await page.press('Enter');
}

async function daySheetReads(cursor: number): Promise<string[]> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/api/day-sheet')).map((entry) => entry.url);
}

test('Control+Space d s shows the day sheet card whose every block, line and total equals the day sheet read for the same day', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const expected = await liveSheet();
  assert.ok(expected.production.lines.length > 0);
  assert.ok(expected.collections.lines.length > 0);
  assert.ok(expected.deposits.lines.length > 0);
  await openSheet();
  await expect(page.getByTestId('daysheet-title')).toHaveAttribute('data-day', expected.day);
  await assertShows(expected);
  await expect(page.getByTestId('daysheet-card')).toContainText('Day sheet');
});

test('the day sheet card titles itself with the office day the server chose and the short date', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const expected = await liveSheet();
  await openSheet();
  const [year, month, day] = expected.day.split('-').map(Number);
  const short = new Date(Date.UTC(year, month - 1, day)).toLocaleDateString('en-US', {
    timeZone: 'UTC',
    month: 'short',
    day: 'numeric',
    year: 'numeric',
  });
  await expect(page.getByTestId('daysheet-title')).toContainText(short);
  const reads = await daySheetReads(0);
  assert.ok(reads.length >= 1);
  assert.ok(reads.every((url) => !url.includes('day=')));
});

test('d s is dimmed naming report.production for billing, who holds report.financial, and reads no day sheet', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'd']);
  const row = page.getByTestId('menu-row-dayend.sheet');
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs production report access');
  await page.press('s');
  await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
  assert.deepEqual(await daySheetReads(cursor), []);
});

test('the root menu lists Day end with the letter d', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-row-dayend')).toContainText('Day end');
  await page.press('d');
  await expect(page.getByTestId('menu-row-dayend.sheet')).toContainText('Day sheet');
});

test('t loads another typed day and the card shows that day exactly as the server reports it', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = await liveSheet();
  const earlier = shiftDate(today.day, -1);
  const expected = await liveSheet(earlier);
  assert.equal(expected.day, earlier);
  await openSheet();
  await chooseDay(earlier);
  await expect(page.getByTestId('daysheet-title')).toHaveAttribute('data-day', earlier);
  await assertShows(expected);
  assert.notEqual(expected.production.total_cents, today.production.total_cents);
});

test('a day sheet read that lands after Esc closed the card does not reopen it', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = await liveSheet();
  const earlier = shiftDate(today.day, -1);
  await openSheet();
  await page.setFetchRules([{ urlIncludes: `day=${earlier}`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await chooseDay(earlier);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await page.press('Escape');
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
    await page.releaseHold();
    await waitForFetch(page, cursor, `day=${earlier}`);
    await delay(500);
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a late day sheet read for an older day does not replace the day chosen after it', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = await liveSheet();
  const older = shiftDate(today.day, -2);
  const newer = shiftDate(today.day, -1);
  const expected = await liveSheet(newer);
  await openSheet();
  await page.setFetchRules([{ urlIncludes: `day=${older}`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await chooseDay(older);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await chooseDay(newer);
    await expect(page.getByTestId('daysheet-title')).toHaveAttribute('data-day', newer);
    await page.releaseHold();
    await waitForFetch(page, cursor, `day=${older}`);
    await delay(500);
    assert.equal(await shownDay(), newer);
    await assertShows(expected);
  } finally {
    await page.releaseHold();
  }
});

test('Esc closes the day sheet card and a later Control+Space opens the root menu again', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  await openSheet();
  await page.press('Escape');
  await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
});

test('the card holds Control+Space so no menu opens behind it', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  await openSheet();
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('daysheet-card')).toBeVisible();
});

test('Ctrl-Z behind the day sheet card undoes nothing and works again once the card is closed', async () => {
  await signInManager();
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'r']);
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  await openSheet();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await delay(500);
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'),
    [],
  );
  await page.press('Escape');
  await expect(visitCard(page, visit)).toContainText(/Waiting · \d+m/);
  await page.pressUndo();
  await expect(visitCard(page, visit)).not.toContainText(/Waiting/);
});

test('p calls window.print once and the print stylesheet hides the shell and keeps the card', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  await openSheet();
  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  await expect(page.getByTestId('daysheet-card')).toBeVisible();
  const printed = await page.evalScript('globalThis.__printed');
  assert.equal(printed.result, 1);
  const underPrint = (await page.evalScript(PRINT_PROBE)).result as { shell: string[]; card: string };
  assert.ok(underPrint.shell.length >= 1);
  assert.deepEqual(underPrint.shell, underPrint.shell.map(() => 'none'));
  assert.equal(underPrint.card, 'visible');
});

test('p does nothing when the card is not open', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  await page.evalScript(COUNT_PRINTS);
  await pressSequence(page, ['Control+Space', 'd']);
  await expect(page.getByTestId('menu-row-dayend.print')).toHaveCount(0);
  await page.press('p');
  const printed = await page.evalScript('globalThis.__printed');
  assert.equal(printed.result, 0);
});

const DEPOSIT_PROMPT = 'Deposit amount';
const REASON_PROMPT = 'Reason for the difference';

type Sent = { method: string; url: string };

function posts(entries: Sent[], path: string): Sent[] {
  return entries.filter((entry) => entry.method === 'POST' && entry.url.includes(path));
}

async function postsSince(cursor: number, path: string): Promise<Sent[]> {
  return posts((await page.fetchLog()).slice(cursor), path);
}

async function postReceipt(cents: number, tender: 'check' | 'cash' | 'card'): Promise<Response> {
  const patientId = (await liveBook(page)).appointments[0]?.patient_id;
  assert.ok(patientId);
  const session = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user_id: DEMO_USERS.frontDesk }),
  });
  const cookie = session.headers.getSetCookie()[0]?.split(';')[0];
  assert.ok(cookie);
  return page.request(`/api/patients/${patientId}/receipts`, {
    method: 'POST',
    headers: { cookie, 'content-type': 'application/json' },
    body: JSON.stringify({ idempotency_key: crypto.randomUUID(), tender, amount_cents: cents }),
  });
}

async function collect(cents: number, tender: 'check' | 'cash' | 'card'): Promise<void> {
  const response = await postReceipt(cents, tender);
  assert.equal(response.ok, true, await response.text());
}

function collectedPrompt(sheet: DaySheetPayload): string {
  const lines = sheet.collections.lines.map((line) => `${tenderName(line.tender)} ${dollars(line.cents)}`);
  return `Collected ${lines.join(', ')} · Undeposited ${dollars(sheet.undeposited_cents)}`;
}

function typedDollars(cents: number): string {
  return dollars(cents).slice(1);
}

async function requested(cursor: number, path: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await page.fetchLog()).slice(cursor).some((entry) => entry.url.includes(path))) return;
    await delay(50);
  }
  throw new Error(`${path} was never requested`);
}

async function startDeposit(sheet: DaySheetPayload): Promise<void> {
  await pressSequence(page, ['Control+Space', 'd', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText(collectedPrompt(sheet));
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText(DEPOSIT_PROMPT);
}

async function typeStep(text: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function stageUndeposited(): Promise<DaySheetPayload> {
  await collect(7_325, 'check');
  await collect(2_410, 'cash');
  const sheet = await liveSheet();
  assert.ok(sheet.undeposited_cents >= 9_735);
  assert.notEqual(sheet.undeposited_cents, sheet.collections.total_cents);
  return sheet;
}

async function newestDeposit(): Promise<DaySheetPayload['deposits']['lines'][number] | undefined> {
  return (await liveSheet()).deposits.lines.at(-1);
}

test('d d defaults the amount to undeposited funds, asks no reason and stores the deposit without one', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Deposited ${dollars(before.undeposited_cents)}`);
  const after = await liveSheet();
  assert.equal(after.undeposited_cents, 0);
  assert.equal(after.deposits.lines.length, before.deposits.lines.length + 1);
  const line = after.deposits.lines.at(-1);
  assert.equal(line?.cents, before.undeposited_cents);
  assert.equal(line?.undeposited_cents, before.undeposited_cents);
  assert.equal(line?.reason, null);
});

test('a short deposit asks for a reason, confirms the difference and stores the reason', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  const short = before.undeposited_cents - 1_500;
  await startDeposit(before);
  await typeStep(typedDollars(short));
  await expect(page.getByTestId('menu-title')).toHaveText(REASON_PROMPT);
  await typeStep('Cash left in the drawer');
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Deposit ${dollars(short)} · $15.00 less than undeposited funds · Cash left in the drawer`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Deposited ${dollars(short)}`);
  const line = await newestDeposit();
  assert.equal(line?.cents, short);
  assert.equal(line?.undeposited_cents, before.undeposited_cents);
  assert.equal(line?.reason, 'Cash left in the drawer');
  assert.equal((await liveSheet()).undeposited_cents, 1_500);
});

test('a short deposit with a blank reason is refused on screen and nothing is posted', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  const cursor = await page.fetchCursor();
  await startDeposit(before);
  await typeStep(typedDollars(before.undeposited_cents - 1_500));
  await expect(page.getByTestId('menu-title')).toHaveText(REASON_PROMPT);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('A reason is required when the deposit differs from undeposited funds.');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual(await postsSince(cursor, '/api/deposits'), []);
  assert.equal((await liveSheet()).deposits.lines.length, before.deposits.lines.length);
});

test('an over-deposit is refused with the server sentence and posts nothing', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  const over = before.undeposited_cents + 1_000;
  const cursor = await page.fetchCursor();
  await startDeposit(before);
  await typeStep(typedDollars(over));
  await expect(page.getByTestId('menu-title')).toHaveText(REASON_PROMPT);
  await typeStep('Counted extra');
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Deposit ${dollars(over)} · $10.00 more than undeposited funds · Counted extra`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Only ${dollars(before.undeposited_cents)} is waiting to be deposited, so ${dollars(over)} cannot be deposited.`,
  );
  assert.equal((await postsSince(cursor, '/api/deposits')).length, 1);
  const after = await liveSheet();
  assert.equal(after.undeposited_cents, before.undeposited_cents);
  assert.equal(after.deposits.lines.length, before.deposits.lines.length);
});

test('Esc at the confirm step of the deposit posts nothing', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  const cursor = await page.fetchCursor();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await delay(300);
  assert.deepEqual(await postsSince(cursor, '/api/deposits'), []);
  assert.equal((await liveSheet()).undeposited_cents, before.undeposited_cents);
});

test('d d c settles 6240.00 against 6255.00 posted, asks a reason and shows $15.00 less', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await liveSheet();
  assert.equal(before.card_undeposited_cents, 0);
  await collect(625_500, 'card');
  const posted = await liveSheet();
  assert.equal(posted.card_undeposited_cents, 625_500);
  assert.equal(posted.bank_undeposited_cents, before.bank_undeposited_cents);
  try {
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'd', 'd']);
    await expect(page.getByTestId('menu-title')).toHaveText(collectedPrompt(posted));
    await expect(page.getByTestId('menu-row-bank')).toContainText(`Bank deposit`);
    await expect(page.getByTestId('menu-row-bank')).toContainText(`Undeposited ${dollars(posted.bank_undeposited_cents)}`);
    await expect(page.getByTestId('menu-row-card')).toContainText('Card settlement');
    await expect(page.getByTestId('menu-row-card')).toContainText('Undeposited $6255.00');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Card settlement amount');
    await typeStep('6240.00');
    await expect(page.getByTestId('menu-title')).toHaveText(REASON_PROMPT);
    await typeStep('Terminal batch is 15.00 short');
    await expect(page.getByTestId('menu-title')).toHaveText(
      'Card settlement $6240.00 · $15.00 less than card receipts · Terminal batch is 15.00 short',
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Card settled $6240.00');
    const sent = await postsSince(cursor, '/api/deposits');
    assert.equal(sent.length, 1);
    const after = await liveSheet();
    const line = after.deposits.lines.at(-1);
    assert.equal(line?.cents, 624_000);
    assert.equal(line?.undeposited_cents, 625_500);
    assert.equal(line?.reason, 'Terminal batch is 15.00 short');
    assert.equal(after.card_undeposited_cents, 1_500);
    assert.equal(after.bank_undeposited_cents, before.bank_undeposited_cents);
    assert.deepEqual((await blockersThrough(after.day)).filter((blocker) => blocker.deposit_kind === 'card'), []);
    await openSheet();
    await expect(page.getByTestId('daysheet-undeposited-card')).toHaveText('$15.00');
    await expect(page.getByTestId('daysheet-undeposited-bank')).toHaveText(dollars(after.bank_undeposited_cents));
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(after.undeposited_cents));
    await page.press('Escape');
  } finally {
    await settleCardThroughApi();
  }
});

test('a deposit that lands after the card was opened and closed again confirms in a toast naming it', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.setFetchRules([{ urlIncludes: '/api/deposits', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/deposits');
    await openSheet();
    await page.press('Escape');
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Deposited ${dollars(before.undeposited_cents)}`);
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a deposit that lands while the day sheet card is open refreshes the card', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.setFetchRules([{ urlIncludes: '/api/deposits', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/deposits');
    await openSheet();
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(before.undeposited_cents));
    const posted = await page.fetchCursor();
    await page.releaseHold();
    await waitForFetch(page, cursor, '/api/deposits', 'POST');
    await waitForFetch(page, posted, `/api/day-sheet?office_id=${await officeId()}&day=`);
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText('$0.00');
    await assertShows(await liveSheet());
    await expect(page.getByTestId('registration-toast')).toHaveText(`Deposited ${dollars(before.undeposited_cents)}`);
  } finally {
    await page.releaseHold();
  }
});

test('a deposit whose sheet cannot be re-read says so (500)', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.setFetchRules([{ urlIncludes: '/api/deposits', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/deposits');
    await openSheet();
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(before.undeposited_cents));
    const posted = await page.fetchCursor();
    await page.setFetchRules([
      { urlIncludes: '/api/day-sheet', method: 'GET', respond: internalError() },
    ]);
    await page.releaseHold();
    await waitForFetch(page, cursor, '/api/deposits', 'POST');
    await waitForFetch(page, posted, `/api/day-sheet?office_id=${await officeId()}&day=`);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Deposited ${dollars(before.undeposited_cents)}. The card could not be refreshed.`,
    );
    await expect(page.getByTestId('daysheet-card')).toBeVisible();
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(before.undeposited_cents));
    assert.equal((await postsSince(cursor, '/api/deposits')).length, 1);
    await page.setFetchRules([]);
    assert.equal((await liveSheet()).undeposited_cents, 0);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a deposit whose sheet cannot be re-read says so (401)', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.setFetchRules([{ urlIncludes: '/api/deposits', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/deposits');
    await openSheet();
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(before.undeposited_cents));
    await page.evalScript('globalThis.__pkDaySheetBefore401 = true');
    const posted = await page.fetchCursor();
    const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
    await page.setFetchRules([
      { urlIncludes: '/api/day-sheet', method: 'GET', respond: unauthenticated },
      { urlIncludes: '/api/session', method: 'GET', respond: unauthenticated },
    ]);
    await page.releaseHold();
    await waitForFetch(page, cursor, '/api/deposits', 'POST');
    await waitForFetch(page, posted, `/api/day-sheet?office_id=${await officeId()}&day=`);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Deposited ${dollars(before.undeposited_cents)}. The card could not be refreshed.`,
    );
    await expect(page.getByTestId('daysheet-card')).toBeVisible();
    await expect(page.getByTestId('daysheet-undeposited')).toHaveText(dollars(before.undeposited_cents));
    await expect(demoRole(page, 'Office manager')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkDaySheetBefore401 === true')).result, true);
    assert.equal((await postsSince(cursor, '/api/deposits')).length, 1);
    await page.setFetchRules([]);
    assert.equal((await liveSheet()).undeposited_cents, 0);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('d d and d c are dimmed naming their permission for billing and send no post', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'd']);
  await expect(page.getByTestId('menu-row-dayend.deposit')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-dayend.deposit')).toContainText('Needs deposit recording access');
  await expect(page.getByTestId('menu-row-dayend.close')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-dayend.close')).toContainText('Needs period close access');
  await page.press('d');
  await expect(page.getByTestId('menu-title')).toHaveText('Day end');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Day end');
  await delay(300);
  const sent = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST');
  assert.deepEqual(sent, []);
  assert.deepEqual(await daySheetReads(cursor), []);
});

function longShort(day: string): string {
  const [year, month, date] = day.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, date)).toLocaleDateString('en-US', { timeZone: 'UTC', month: 'short', day: 'numeric', year: 'numeric' });
}

function monthDay(day: string): string {
  return longShort(day).replace(/, \d+$/, '');
}

type ListedOffice = { id: string; name: string };

async function officeList(): Promise<ListedOffice[]> {
  const response = await pageJson(page, '/api/offices');
  assert.equal(response.status, 200);
  return response.body as ListedOffice[];
}

async function undepositedAt(day: string, refused: string[] = []): Promise<string> {
  const entries: string[] = [];
  for (const office of await officeList()) {
    if (refused.includes(office.id)) {
      entries.push(`${office.name} not shown to you`);
      continue;
    }
    const sheet = await pageJson(page, `/api/day-sheet?office_id=${office.id}&day=${day}`);
    assert.equal(sheet.status, 200);
    entries.push(`${office.name} ${dollars((sheet.body as DaySheetPayload).undeposited_cents)}`);
  }
  return entries.join(', ');
}

async function startClose(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
}

async function startCloseAtDateStep(): Promise<void> {
  await startClose();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
}

const OVERRIDE_REASON = 'Closing with the demo fees still unbilled';
const REOPEN_REASON = 'Payment was keyed to the wrong patient';
const OVERRIDE_PROMPT = 'Reason for closing with these outstanding';
const ANCIENT_DAY = '2000-01-01';

function notClosedTitle(through: string): string {
  return `Not closed. Outstanding through ${longShort(through)}`;
}

async function blockersThrough(through: string): Promise<CloseBlockerPayload[]> {
  const response = await pageJson(page, '/api/close-period', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), through },
  });
  assert.equal(response.status, 409, JSON.stringify(response.body));
  const body = response.body as CloseBlockedPayload;
  assert.equal(body.error, 'close_blocked');
  assert.equal(body.override_allowed, true);
  return body.blockers;
}

function itemsIn(blockers: CloseBlockerPayload[]): number {
  return blockers.reduce((sum, blocker) => sum + blocker.count, 0);
}

async function reachBlockedSelect(through: string): Promise<void> {
  await startCloseAtDateStep();
  await typeStep(through);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(through)}?`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(notClosedTitle(through));
}

async function overrideAtCloseConfirm(through: string): Promise<void> {
  const items = itemsIn(await blockersThrough(through));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(notClosedTitle(through));
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText(OVERRIDE_PROMPT);
  await typeStep(OVERRIDE_REASON);
  await expect(page.getByTestId('command-menu')).toContainText(
    `Close the books through ${longShort(through)} with ${items} ${items === 1 ? 'item' : 'items'} outstanding? Your name and reason are recorded.`,
  );
}

async function settleCardThroughApi(): Promise<void> {
  const sheet = await liveSheet();
  if (sheet.card_undeposited_cents === 0) return;
  const response = await pageJson(page, '/api/deposits', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), office_id: sheet.office_id, kind: 'card', amount_cents: sheet.card_undeposited_cents },
  });
  assert.equal(response.status, 200, JSON.stringify(response.body));
}

test('d c shows the closed-through state, the office day and every office undeposited balance, then asks the date', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const balances = await undepositedAt(today);
  await startClose();
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Books not closed yet · Office day ${longShort(today)} · Undeposited ${balances}`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
});

test('Esc at the close confirm posts nothing and the books stay open', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await startCloseAtDateStep();
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toContainText('Nothing can be posted on or before it.');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await delay(300);
  assert.deepEqual(await postsSince(cursor, '/api/close-period'), []);
  assert.equal((await liveSheet()).closed_through, null);
});

async function refuseDaySheets(officeIds: string[]): Promise<void> {
  await page.setFetchRules(
    officeIds.map((id) => ({
      urlIncludes: `/api/day-sheet?office_id=${id}`,
      method: 'GET',
      respond: { status: 403, body: { error: 'forbidden', message: null } },
    })),
  );
}

test('d c marks only the office whose day sheet is refused as not shown and still shows the other balance and the closure state', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const [real] = await officeList();
  assert.ok(real);
  const elsewhere = { id: 'office-without-access', name: 'Elsewhere', timezone: 'America/Chicago' };
  const balance = await undepositedAt(today);
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { status: 200, body: [real, elsewhere] } },
    { urlIncludes: `/api/day-sheet?office_id=${elsewhere.id}`, method: 'GET', respond: { status: 403, body: { error: 'forbidden', message: null } } },
  ]);
  await startClose();
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Books not closed yet · Office day ${longShort(today)} · Undeposited ${balance}, Elsewhere not shown to you`,
  );
  await page.press('Escape');
});

test('d c states nothing about the books being closed or open when every office day sheet is refused', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const listed = await officeList();
  const balances = await undepositedAt(today, listed.map((office) => office.id));
  await refuseDaySheets(listed.map((office) => office.id));
  await startClose();
  await expect(page.getByTestId('menu-title')).toHaveText(`Office day ${longShort(today)} · Undeposited ${balances}`);
  await page.press('Escape');
});

test('d c closes through an early day without a reason although card money received today is unsettled', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  await collect(625_500, 'card');
  try {
    const cursor = await page.fetchCursor();
    await startCloseAtDateStep();
    await typeStep(ANCIENT_DAY);
    await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(ANCIENT_DAY)}?`);
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${longShort(ANCIENT_DAY)}`);
    assert.equal((await postsSince(cursor, '/api/close-period')).length, 1);
    assert.equal((await liveSheet()).closed_through, ANCIENT_DAY);
  } finally {
    await settleCardThroughApi();
  }
});

test('d c through today names the unbilled procedures and the unexplained card money, b opens the unbilled report and d settles the card so the refusal then lists only the procedures', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const officeIdNow = await officeId();
  const office = (await officeList()).find((entry) => entry.id === officeIdNow)?.name;
  assert.ok(office);
  await collect(625_500, 'card');
  try {
    assert.deepEqual(await blockersThrough(today), [
      { kind: 'deposit_difference', office_id: officeIdNow, deposit_kind: 'card', count: 1, cents: 625_500 },
      { kind: 'unbilled_procedure', office_id: officeIdNow, deposit_kind: null, count: 11, cents: 818_250 },
    ]);
    const cursor = await page.fetchCursor();
    await startCloseAtDateStep();
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(today)}?`);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(notClosedTitle(today));
    await expect(page.getByTestId('menu-row-unbilled_procedure')).toContainText('11 completed procedures never billed');
    await expect(page.getByTestId('menu-row-unbilled_procedure')).toContainText('$8182.50');
    await expect(page.getByTestId('menu-row-deposit_difference')).toContainText(`${office} card $6255.00 not explained`);
    await expect(page.getByTestId('menu-row-override')).toContainText('Close anyway…');
    await expect(page.getByTestId('menu-row-unapplied_payer_money')).toHaveCount(0);
    assert.equal((await postsSince(cursor, '/api/close-period')).length, 1);

    await page.press('b');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'aged_unbilled');
    await page.press('Escape');

    await reachBlockedSelect(today);
    await page.press('d');
    await expect(page.getByTestId('menu-title')).toHaveText(collectedPrompt(await liveSheet()));
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText('Card settlement amount');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Card settlement $6255.00');
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Card settled $6255.00');

    await reachBlockedSelect(today);
    await expect(page.getByTestId('menu-row-deposit_difference')).toHaveCount(0);
    await expect(page.getByTestId('menu-row-unbilled_procedure')).toContainText('11 completed procedures never billed');
    await page.press('Escape');
    assert.notEqual((await liveSheet()).closed_through, today);
  } finally {
    await settleCardThroughApi();
  }
});

test('d c lists the outstanding procedures, o with a reason closes and the card money received today does not block an earlier day', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const through = shiftDate(today, -5);
  await collect(625_500, 'card');
  try {
    await reachBlockedSelect(through);
    await expect(page.getByTestId('menu-row-unbilled_procedure')).toContainText('1 completed procedure never billed');
    await expect(page.getByTestId('menu-row-unbilled_procedure')).toContainText('$350.00');
    await expect(page.getByTestId('menu-row-deposit_difference')).toHaveCount(0);
    await expect(page.getByTestId('menu-row-unapplied_payer_money')).toHaveCount(0);
    const cursor = await page.fetchCursor();
    await page.press('o');
    await expect(page.getByTestId('menu-title')).toHaveText(OVERRIDE_PROMPT);
    await typeStep(OVERRIDE_REASON);
    await expect(page.getByTestId('command-menu')).toContainText(
      `Close the books through ${longShort(through)} with 1 item outstanding? Your name and reason are recorded.`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${longShort(through)}`);
    assert.equal((await liveSheet()).closed_through, through);
    const sent = await postsSince(cursor, '/api/close-period');
    assert.equal(sent.length, 1);
  } finally {
    await settleCardThroughApi();
  }
});

test('a close whose sheet cannot be re-read says so (500)', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const through = shiftDate(today, -4);
  await startCloseAtDateStep();
  await typeStep(through);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(through)}?`);
  await overrideAtCloseConfirm(through);
  await page.setFetchRules([{ urlIncludes: '/api/close-period', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/close-period');
    await openSheet();
    await chooseDay(through);
    await expect(page.getByTestId('daysheet-title')).toHaveAttribute('data-day', through);
    await expect(page.getByTestId('daysheet-closed')).toHaveText('Books open');
    const posted = await page.fetchCursor();
    await page.setFetchRules([
      { urlIncludes: '/api/day-sheet', method: 'GET', respond: internalError() },
    ]);
    await page.releaseHold();
    await waitForFetch(page, cursor, '/api/close-period', 'POST');
    await waitForFetch(page, posted, `/api/day-sheet?office_id=${await officeId()}&day=${through}`);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Closed the books through ${longShort(through)}. The card could not be refreshed.`,
    );
    await expect(page.getByTestId('daysheet-card')).toBeVisible();
    await expect(page.getByTestId('daysheet-closed')).toHaveText('Books open');
    assert.equal((await postsSince(cursor, '/api/close-period')).length, 1);
    await page.setFetchRules([]);
    assert.equal((await liveSheet()).closed_through, through);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a close whose sheet cannot be re-read says so (401)', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const through = shiftDate(today, -3);
  await startCloseAtDateStep();
  await typeStep(through);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(through)}?`);
  await overrideAtCloseConfirm(through);
  await page.setFetchRules([{ urlIncludes: '/api/close-period', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/close-period');
    await openSheet();
    await chooseDay(through);
    await expect(page.getByTestId('daysheet-title')).toHaveAttribute('data-day', through);
    await expect(page.getByTestId('daysheet-closed')).toHaveText('Books open');
    await page.evalScript('globalThis.__pkCloseBefore401 = true');
    const posted = await page.fetchCursor();
    const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
    await page.setFetchRules([
      { urlIncludes: '/api/day-sheet', method: 'GET', respond: unauthenticated },
      { urlIncludes: '/api/session', method: 'GET', respond: unauthenticated },
    ]);
    await page.releaseHold();
    await waitForFetch(page, cursor, '/api/close-period', 'POST');
    await waitForFetch(page, posted, `/api/day-sheet?office_id=${await officeId()}&day=${through}`);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Closed the books through ${longShort(through)}. The card could not be refreshed.`,
    );
    await expect(page.getByTestId('daysheet-card')).toBeVisible();
    await expect(page.getByTestId('daysheet-closed')).toHaveText('Books open');
    await expect(demoRole(page, 'Office manager')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkCloseBefore401 === true')).result, true);
    assert.equal((await postsSince(cursor, '/api/close-period')).length, 1);
    await page.setFetchRules([]);
    assert.equal((await liveSheet()).closed_through, through);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a second Close key is ignored while a close is in flight', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const through = shiftDate(today, -2);
  await startCloseAtDateStep();
  await typeStep(through);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(through)}?`);
  await overrideAtCloseConfirm(through);
  await page.setFetchRules([{ urlIncludes: '/api/close-period', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/close-period');
    const afterPost = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'd', 'c']);
    await delay(400);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    assert.deepEqual(await daySheetReads(afterPost), []);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${longShort(through)}`);
    assert.equal((await postsSince(cursor, '/api/close-period')).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a close that lands while the day sheet card is open on a day it closes changes the card from open to closed', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const yesterday = shiftDate(today, -1);
  assert.equal((await liveSheet(yesterday)).closed, false);
  await startCloseAtDateStep();
  await typeStep(yesterday);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(yesterday)}?`);
  await overrideAtCloseConfirm(yesterday);
  await page.setFetchRules([{ urlIncludes: '/api/close-period', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/close-period');
    await openSheet();
    await chooseDay(yesterday);
    await expect(page.getByTestId('daysheet-title')).toHaveAttribute('data-day', yesterday);
    await expect(page.getByTestId('daysheet-closed')).toHaveText('Books open');
    await page.releaseHold();
    await expect(page.getByTestId('daysheet-closed')).toHaveText('Books closed');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${longShort(yesterday)}`);
    assert.equal((await liveSheet()).closed_through, yesterday);
  } finally {
    await page.releaseHold();
  }
});

test('a second Deposit key is ignored while a deposit is in flight', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const before = await stageUndeposited();
  await startDeposit(before);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Deposit ${dollars(before.undeposited_cents)}`);
  await page.setFetchRules([{ urlIncludes: '/api/deposits', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/api/deposits');
    const afterPost = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'd', 'd']);
    await delay(400);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    assert.deepEqual(await daySheetReads(afterPost), []);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Deposited ${dollars(before.undeposited_cents)}`);
    assert.equal((await postsSince(cursor, '/api/deposits')).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('after closing through today the front desk takes a payment on the ledger card and sees the period closed sentence', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const patientId = (await liveBook(page)).appointments[0]?.patient_id;
  assert.ok(patientId);
  await startCloseAtDateStep();
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(today)}? Nothing can be posted on or before it.`);
  await overrideAtCloseConfirm(today);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${longShort(today)}`);
  assert.equal((await liveSheet()).closed_through, today);
  await startClose();
  await expect(page.getByTestId('menu-title')).toContainText(`Books closed through ${longShort(today)} · Office day ${longShort(today)}`);
  await page.press('Escape');

  await openDayBook(page, DEMO_USERS.frontDesk);
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  await page.startKeyboardOnly();
  const paymentRows = async (): Promise<number> => {
    const response = await pageJson(page, `/api/patients/${patientId}/ledger`);
    assert.equal(response.status, 200);
    return (response.body as { rows: Array<{ kind: string }> }).rows.filter((row) => row.kind === 'payment').length;
  };
  const rowsBefore = await paymentRows();
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  const shownBefore = await page.getByTestId('ledger-row').count();
  const cursor = await page.fetchCursor();
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Amount');
  await typeStep('40.00');
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Take $40.00 by Card');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `The books are closed through ${monthDay(today)}, so nothing can be posted on or before that day.`,
  );
  assert.equal((await postsSince(cursor, '/receipts')).length, 1);
  assert.equal(await page.getByTestId('ledger-row').count(), shownBefore);
  assert.equal(await paymentRows(), rowsBefore);
});

test('d r reopens the books with a reason, the next close is gated again and a post in the closed period is refused again', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = (await liveSheet()).day;
  const yesterday = shiftDate(today, -1);
  assert.equal((await liveSheet()).closed_through, today);
  const reopenAfter = async (day: string): Promise<void> => {
    await pressSequence(page, ['Control+Space', 'd', 'r']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reopen back to');
    await typeStep(day);
    await expect(page.getByTestId('menu-title')).toHaveText('Reason for reopening');
    await typeStep(REOPEN_REASON);
    await expect(page.getByTestId('command-menu')).toContainText(
      `Reopen the books after ${longShort(day)}? ${monthDay(shiftDate(day, 1))} opens for posting. A correction to an earlier day is still posted today.`,
    );
    await page.press('Enter');
  };
  assert.equal((await postReceipt(100, 'cash')).status, 409);

  await reopenAfter(yesterday);
  await expect(page.getByTestId('registration-toast')).toHaveText(`Reopened the books. Closed through ${longShort(yesterday)}`);
  assert.equal((await liveSheet()).closed_through, yesterday);
  await collect(100, 'cash');
  const bank = (await liveSheet()).bank_undeposited_cents;
  const banked = await pageJson(page, '/api/deposits', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), office_id: await officeId(), kind: 'bank', amount_cents: bank },
  });
  assert.equal(banked.status, 200, JSON.stringify(banked.body));

  assert.deepEqual(
    (await blockersThrough(today)).map((blocker) => [blocker.kind, blocker.count, blocker.cents]),
    [['unbilled_procedure', 11, 818_250]],
  );
  await startCloseAtDateStep();
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${longShort(today)}?`);
  await overrideAtCloseConfirm(today);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${longShort(today)}`);
  assert.equal((await liveSheet()).closed_through, today);

  const refused = await postReceipt(100, 'cash');
  assert.equal(refused.status, 409);
  assert.equal(((await refused.json()) as { error: string }).error, 'period_closed');
});

test('a failed day sheet read that lands after Esc closed the card shows no toast and leaves the card closed', async () => {
  await signInManager();
  await page.startKeyboardOnly();
  const today = await liveSheet();
  const earlier = shiftDate(today.day, -1);
  await openSheet();
  await page.setFetchRules([
    { urlIncludes: `day=${earlier}`, method: 'GET', holdFirst: true, holdUntilReleased: true, respond: internalError('Day sheet unavailable.') },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await chooseDay(earlier);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await page.press('Escape');
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
    await page.releaseHold();
    await waitForFetch(page, cursor, `day=${earlier}`);
    await delay(300);
    await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});
