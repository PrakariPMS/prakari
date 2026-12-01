import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { SEEDED_MONEY_CHART, dollars, ledgerKit, shortDay } from './ledger.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-ledger-reverse', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, api, shownDate, liveLedger, patientWithCompleted, paidPatient, makeCurrent, openLedger, fieldsOf, postsTo, settledPostsTo, requested } = ledgerKit(page);

const NOT_REVERSIBLE_SENTENCE = 'This row cannot be reversed.';
const STALE_NOTICE =
  'This card could not be read again after the last post, so what it shows is out of date. The next posting key reads it again and posts nothing.';
const CARD_REREAD_TOAST = 'The card was read again. Nothing was posted.';

async function highlightedKinds(): Promise<string[]> {
  return page.locator('[data-testid="ledger-row"][data-highlighted="true"] [data-field="kind"]').allTextContents();
}

async function stateOf(kind: string): Promise<string[]> {
  return page.locator(`[data-testid="ledger-row"][data-kind="${kind}"] [data-field="state"]`).allTextContents();
}

async function moveTo(kind: string): Promise<void> {
  const kinds = (await fieldsOf('ledger-row', ['kind'])).map(([shown]) => shown);
  const wanted = kinds.indexOf(kind);
  assert.notEqual(wanted, -1, `no ${kind} row among ${kinds.join(', ')}`);
  const [current] = await highlightedKinds();
  const from = kinds.indexOf(current);
  for (let step = from; step < wanted; step += 1) await page.press('j');
  for (let step = from; step > wanted; step -= 1) await page.press('k');
  assert.deepEqual(await highlightedKinds(), [kind]);
}

async function paymentEntry(patientId: string): Promise<{ entryId: string; day: string }> {
  const payment = (await liveLedger(patientId)).rows.find((row) => row.kind === 'payment');
  assert.ok(payment);
  return { entryId: payment.entry_id, day: payment.occurred_on };
}

async function reverseAs(cookie: string, entryId: string): Promise<void> {
  const reversed = await asUser<unknown>(cookie, `/api/journal-entries/${entryId}/reverse`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(reversed.status, 200, JSON.stringify(reversed.body));
}

test('j and k move the highlight down and up the Activity rows and stop at both ends without posting', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  assert.deepEqual((await fieldsOf('ledger-row', ['kind'])).map(([kind]) => kind), ['Charge', 'Payment', 'Credit applied']);
  assert.deepEqual(await highlightedKinds(), ['Charge']);
  const seen: string[][] = [];
  for (const key of ['j', 'j', 'j', 'k', 'k', 'k']) {
    await page.press(key);
    seen.push(await highlightedKinds());
  }
  assert.deepEqual(seen, [['Payment'], ['Credit applied'], ['Credit applied'], ['Payment'], ['Charge'], ['Charge']]);
  assert.deepEqual(await postsTo(cursor, /.*/), []);
});

const OVERPAID_CENTS = 2_675;

test('x reverses the highlighted payment dated today, the confirm names the whole payment, the card shows the reversal and the reversed original, and the balance returns', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient(OVERPAID_CENTS);
  const original = await paymentEntry(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText(`Patient owes $0.00 · Awaiting insurance $0.00 · Credit ${dollars(OVERPAID_CENTS)}`);
  assert.deepEqual(await stateOf('Payment'), ['']);
  await moveTo('Payment');
  const cursor = await page.fetchCursor();

  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText(`Reverse the ${shortDay(original.day)} payment of ${dollars(fee + OVERPAID_CENTS)}`);
  await page.press('Enter');
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.balance_cents, fee);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(stored.patient_due_cents)} · Awaiting insurance $0.00 · Credit ${dollars(stored.credit_cents)}`,
  );
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  const kinds = (await fieldsOf('ledger-row', ['kind'])).map(([kind]) => kind);
  assert.ok(kinds.includes(`Reversal of ${shortDay(original.day)} payment`), kinds.join(' | '));
  assert.deepEqual(await stateOf('Payment'), ['reversed']);
  assert.deepEqual(await stateOf(`Reversal of ${shortDay(original.day)} payment`), ['']);
  assert.deepEqual(await highlightedKinds(), ['Payment']);
  const posts = await postsTo(cursor, /\/api\/journal-entries\/[^/]+\/reverse$/);
  assert.equal(posts.length, 1);
  assert.ok(posts[0].url.endsWith(`/api/journal-entries/${original.entryId}/reverse`));
  const reversal = stored.rows.find((row) => row.kind === 'reversal');
  assert.equal(reversal?.reverses_id, original.entryId);
  assert.equal(reversal?.occurred_on, await shownDate());
});

test('x on a credit applied row, which shares the payment entry, says it cannot be reversed and posts nothing', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient(OVERPAID_CENTS);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const stored = await liveLedger(patient.patient_id);
  assert.deepEqual(
    stored.rows.map((row) => [row.kind, row.amount_cents, row.allowed_actions]),
    [['charge', fee, ['reverse']], ['payment', fee + OVERPAID_CENTS, ['reverse', 'refund']], ['credit_applied', fee, ['unapply']]],
  );
  await moveTo('Credit applied');
  const cursor = await page.fetchCursor();
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText(NOT_REVERSIBLE_SENTENCE);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/reverse$/), []);
  assert.equal((await liveLedger(patient.patient_id)).rows.length, 3);
});

test('x on an insurance payment row says it cannot be reversed and posts nothing', async () => {
  await signIn(page);
  const people = await api<Array<{ patient_id: string; chart_number: string | null }>>(
    `/api/people?q=${encodeURIComponent(SEEDED_MONEY_CHART)}`,
  );
  const seeded = people.body.find((person) => person.chart_number === SEEDED_MONEY_CHART);
  assert.ok(seeded);
  const stored = await liveLedger(seeded.patient_id);
  assert.deepEqual(stored.rows.find((row) => row.kind === 'insurance_payment')?.allowed_actions, []);
  await makeCurrent(seeded.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await moveTo('Insurance payment');
  const cursor = await page.fetchCursor();
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText(NOT_REVERSIBLE_SENTENCE);
  assert.deepEqual(await postsTo(cursor, /\/reverse$/), []);
});

test('x on a row the server does not allow reversing says so and sends nothing', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  const original = await paymentEntry(patient.patient_id);
  await reverseAs(await sessionFor(DEMO_USERS.frontDesk), original.entryId);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const stored = await liveLedger(patient.patient_id);
  assert.deepEqual(
    stored.rows.map((row) => [row.kind, row.allowed_actions]),
    [['charge', ['reverse']], ['payment', []], ['credit_applied', []], ['reversal', []]],
  );
  await moveTo('Payment');
  const cursor = await page.fetchCursor();
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText(NOT_REVERSIBLE_SENTENCE);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/reverse$/), []);
});

test('reversing a payment that was already reversed since the card was read shows the server sentence', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  const original = await paymentEntry(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await moveTo('Payment');
  assert.deepEqual(await stateOf('Payment'), ['']);
  await reverseAs(await sessionFor(DEMO_USERS.frontDesk), original.entryId);
  const cursor = await page.fetchCursor();

  await page.press('x');
  await expect(page.getByTestId('menu-title')).toContainText('Reverse the');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('That entry was already reversed.');
  assert.deepEqual((await postsTo(cursor, /\/reverse$/)).map((entry) => entry.status), [409]);
  const reversals = (await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'reversal');
  assert.equal(reversals.length, 1);
});

test('a front desk user reversing a payment entered by billing sees the server permission sentence and nothing is reversed', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const billing = await sessionFor(DEMO_USERS.billing);
  const taken = await asUser<unknown>(billing, `/api/patients/${patient.patient_id}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'check', amount_cents: 2_500 },
  });
  assert.equal(taken.status, 200, JSON.stringify(taken.body));
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await moveTo('Payment');
  const cursor = await page.fetchCursor();

  await page.press('x');
  await expect(page.getByTestId('menu-title')).toContainText('Reverse the');
  await page.press('Enter');
  const posts = await settledPostsTo(cursor, /\/reverse$/, 1);
  assert.deepEqual(posts.map((entry) => entry.status), [403]);
  await expect(page.getByTestId('registration-toast')).toHaveText('You are not allowed to reverse this entry.');
  assert.deepEqual((await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'reversal'), []);
});

test('x is dimmed naming money.reverse_own for the clinician and no reverse is sent', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await page.signInAs(DEMO_USERS.clinician);
  await page.open('/');
  await expect(page.getByTestId('date-label')).toBeVisible();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await moveTo('Payment');
  const cursor = await page.fetchCursor();
  await page.press('x');
  const reverse = page.getByTestId('menu-row-ledger.reverse');
  await expect(reverse).toHaveClass(/dimmed/);
  await expect(reverse).toContainText('Needs money.reverse_own');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Ledger');
  assert.deepEqual(await postsTo(cursor, /\/reverse$/), []);
  assert.deepEqual((await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'reversal'), []);
});

test('a reverse that lands after Esc closed the card says what was reversed and for whom, once', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient(OVERPAID_CENTS);
  const original = await paymentEntry(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await moveTo('Payment');
  await page.setFetchRules([{ urlIncludes: '/reverse', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('x');
    await expect(page.getByTestId('menu-title')).toContainText('Reverse the');
    await page.press('Enter');
    await requested(cursor, '/reverse');
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Reversed the ${shortDay(original.day)} payment of ${dollars(fee + OVERPAID_CENTS)} for ${shownName}`,
    );
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/reverse$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

const YESTERDAY_PAYER_CHART = 'C-1021';
const YESTERDAY_PAYMENT_CENTS = 6_000;

function dayBefore(day: string): string {
  const moment = new Date(`${day}T00:00:00Z`);
  moment.setUTCDate(moment.getUTCDate() - 1);
  return moment.toISOString().slice(0, 10);
}

async function typeStep(text: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

type SheetRead = {
  day: string;
  closed: boolean;
  corrections: { lines: Array<{ reverses_id: string; cents: number }> };
};

test('after the books close through yesterday a payment dated yesterday is reversed from the card with a correction dated today and the closed day is unchanged', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const office = (await liveBook(page)).office_id;
  const sheetOf = async (day: string): Promise<SheetRead> => {
    const sheet = await api<SheetRead>(`/api/day-sheet?office_id=${office}&day=${day}`);
    assert.equal(sheet.status, 200);
    return sheet.body;
  };
  const today = (await sheetOf(await shownDate())).day;
  const yesterday = dayBefore(today);
  const people = await api<Array<{ patient_id: string; chart_number: string | null }>>(
    `/api/people?q=${encodeURIComponent(YESTERDAY_PAYER_CHART)}`,
  );
  const payer = people.body.find((person) => person.chart_number === YESTERDAY_PAYER_CHART);
  assert.ok(payer);
  const before = await liveLedger(payer.patient_id);
  assert.deepEqual(
    before.rows.map((row) => [row.kind, row.occurred_on, row.amount_cents, row.entry_state]),
    [['payment', yesterday, YESTERDAY_PAYMENT_CENTS, 'standing']],
  );
  const entryId = before.rows[0].entry_id;
  assert.equal((await sheetOf(yesterday)).closed, false);

  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
  await typeStep(yesterday);
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${shortDay(yesterday)}?`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Not closed. Outstanding through ${shortDay(yesterday)}`);
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for closing with these outstanding');
  await typeStep('Closing with the demo fees still unbilled');
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${shortDay(yesterday)} with 1 item outstanding? Your name and reason are recorded.`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Closed the books through ${shortDay(yesterday)}`);
  const closedSheet = await sheetOf(yesterday);
  assert.equal(closedSheet.closed, true);
  assert.equal(closedSheet.corrections.lines.length, 0);

  await makeCurrent(payer.patient_id);
  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $0.00 · Awaiting insurance $0.00 · Credit $60.00');
  assert.deepEqual(await highlightedKinds(), ['Payment']);
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText(`Reverse the ${shortDay(yesterday)} payment of ${dollars(YESTERDAY_PAYMENT_CENTS)}`);
  await page.press('Enter');
  await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00');
  assert.deepEqual(await stateOf('Payment'), ['reversed']);
  const kinds = (await fieldsOf('ledger-row', ['kind'])).map(([kind]) => kind);
  assert.deepEqual(kinds, [`Reversal of ${shortDay(yesterday)} payment`, 'Payment']);

  const after = await liveLedger(payer.patient_id);
  const reversal = after.rows.find((row) => row.kind === 'reversal');
  assert.equal(reversal?.occurred_on, today);
  assert.equal(reversal?.reverses_id, entryId);
  assert.deepEqual(await sheetOf(yesterday), closedSheet);
  const corrections = (await sheetOf(today)).corrections.lines.filter((line) => line.reverses_id === entryId);
  assert.deepEqual(corrections.map((line) => line.cents), [YESTERDAY_PAYMENT_CENTS]);
});

const LEDGER_READ_FAILS = (patientId: string) => ({
  urlIncludes: `/api/patients/${patientId}/ledger`,
  method: 'GET',
  respond: { status: 500, body: { error: 'ledger_unavailable', message: 'The ledger could not be read.' } },
});

async function untilReadsDone(cursor: number, path: string, count: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const done = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes(path) && entry.done);
    if (done.length >= count) break;
    await delay(50);
  }
  await untilRequestsSettle(page);
}

test('a reversal that is posted keeps its confirmation when the ledger cannot be read again', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient(OVERPAID_CENTS);
  const original = await paymentEntry(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await moveTo('Payment');
  await page.setFetchRules([{ urlIncludes: '/reverse', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('x');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Reverse the ${shortDay(original.day)} payment of ${dollars(fee + OVERPAID_CENTS)}`,
    );
    await page.press('Enter');
    await requested(cursor, '/reverse');
    await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 2);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Reversed the ${shortDay(original.day)} payment of ${dollars(fee + OVERPAID_CENTS)} for ${shownName}. The card could not be refreshed.`,
    );
    assert.equal((await postsTo(cursor, /\/api\/journal-entries\/[^/]+\/reverse$/)).length, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes $0.00 · Awaiting insurance $0.00 · Credit ${dollars(OVERPAID_CENTS)}`,
    );
    assert.deepEqual(await stateOf('Payment'), ['']);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.locator('[role="alert"]:not([data-testid="card-stale"])')).toHaveCount(0);
    await page.setFetchRules([]);
    assert.equal((await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'reversal').length, 1);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a second x on a stale ledger card after a reversal reads it again and sends no second reversal', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient(OVERPAID_CENTS);
  const original = await paymentEntry(patient.patient_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await moveTo('Payment');
  await page.setFetchRules([{ urlIncludes: '/reverse', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('x');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Reverse the ${shortDay(original.day)} payment of ${dollars(fee + OVERPAID_CENTS)}`,
    );
    await page.press('Enter');
    await requested(cursor, '/reverse');
    await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 2);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await page.setFetchRules([]);
    const reread = await page.fetchCursor();
    await page.press('x');
    await untilReadsDone(reread, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.deepEqual(await stateOf('Payment'), ['reversed']);
    assert.equal((await postsTo(cursor, /\/api\/journal-entries\/[^/]+\/reverse$/)).length, 1);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});
