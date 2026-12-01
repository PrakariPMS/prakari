import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { RegisteredPatientPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { NO_PROCEDURES, ROOT_CANAL, bodyOf, dollars, ledgerKit, typedDollars } from './ledger.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-ledger-refund', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, api, shownDate, liveLedger, patientWithCompleted, paidPatient, makeCurrent, openLedger, postsTo, requested } = ledgerKit(page);

const REFUND_REASON = 'Patient paid twice';
const UNAPPLY_REASON = 'Insurance pays this charge';
const STALE_NOTICE =
  'This card could not be read again after the last post, so what it shows is out of date. The next posting key reads it again and posts nothing.';
const CARD_REREAD_TOAST = 'The card was read again. Nothing was posted.';

async function creditedPatient(): Promise<{ patient: RegisteredPatientPayload; fee: number }> {
  const paid = await paidPatient();
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const allocation = (await liveLedger(paid.patient.patient_id)).rows.find((row) => row.kind === 'credit_applied');
  assert.ok(allocation?.allocation_id);
  const freed = await asUser<unknown>(frontDesk, `/api/allocations/${allocation.allocation_id}/unapply`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), reason: UNAPPLY_REASON },
  });
  assert.equal(freed.status, 200, JSON.stringify(freed.body));
  return paid;
}

async function managerLedger(patientId: string): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await makeCurrent(patientId);
  await page.startKeyboardOnly();
  await openLedger();
}

async function refundByKeys(amount: string, tenderKey: string, reason: string): Promise<void> {
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Refund which payment');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Amount');
  if (amount !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), amount);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press(tenderKey);
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for the refund');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), reason);
  await page.press('Enter');
}

test('a credit is refunded with a tender and a reason and the ledger returns to zero', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  const before = await liveLedger(patient.patient_id);
  assert.equal(before.credit_cents, fee);
  const receiptId = before.rows.find((row) => row.kind === 'payment')?.receipt_id;
  assert.ok(receiptId);
  await managerLedger(patient.patient_id);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit ${dollars(fee)}`,
  );
  const cursor = await page.fetchCursor();

  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
  await page.press('Enter');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
  );
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  const posts = await postsTo(cursor, /\/api\/receipts\/[^/]+\/refund$/);
  assert.equal(posts.length, 1);
  assert.ok(posts[0].url.endsWith(`/api/receipts/${receiptId}/refund`));
  const request = bodyOf<{ idempotency_key: string; amount_cents: number; tender: string; reason: string }>(posts[0]);
  assert.deepEqual([request.amount_cents, request.tender, request.reason], [fee, 'check', REFUND_REASON]);
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.credit_cents, 0);
  assert.deepEqual(
    stored.rows.filter((row) => row.kind === 'refund').map((row) => [row.tender, row.amount_cents]),
    [['check', fee]],
  );
  assert.equal(stored.rows.find((row) => row.kind === 'payment')?.refundable_cents ?? null, null);
});

test('a refund above the credit is refused with the server sentence and posts nothing', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await managerLedger(patient.patient_id);
  const cursor = await page.fetchCursor();

  await refundByKeys(typedDollars(fee + 1), 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee + 1)} by Check`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Only ${dollars(fee)} can be refunded, not ${dollars(fee + 1)}.`,
  );
  const posts = await postsTo(cursor, /\/refund$/);
  assert.deepEqual(posts.map((entry) => entry.status), [409]);
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.credit_cents, fee);
  assert.deepEqual(stored.rows.filter((row) => row.kind === 'refund'), []);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit ${dollars(fee)}`,
  );
});

test('an un-apply with a reason moves the amount back to credit', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient();
  const allocation = (await liveLedger(patient.patient_id)).rows.find((row) => row.kind === 'credit_applied');
  assert.ok(allocation?.allocation_id);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  const cursor = await page.fetchCursor();

  await page.press('u');
  await expect(page.getByTestId('menu-title')).toHaveText('Un-apply which payment');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for taking the payment off the charge');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), UNAPPLY_REASON);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Un-apply ${dollars(fee)} from ${ROOT_CANAL} 30`);
  await page.press('Enter');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit ${dollars(fee)}`,
  );
  const posts = await postsTo(cursor, /\/api\/allocations\/[^/]+\/unapply$/);
  assert.equal(posts.length, 1);
  assert.ok(posts[0].url.endsWith(`/api/allocations/${allocation.allocation_id}/unapply`));
  assert.equal(bodyOf<{ reason: string }>(posts[0]).reason, UNAPPLY_REASON);
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.credit_cents, fee);
  assert.equal(stored.balance_cents, fee);
  assert.deepEqual(
    stored.rows.filter((row) => row.kind === 'unapplied').map((row) => row.amount_cents),
    [fee],
  );
});

test('an un-apply without a reason shows the server sentence and leaves the payment applied', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await page.press('u');
  await expect(page.getByTestId('menu-title')).toHaveText('Un-apply which payment');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for taking the payment off the charge');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Un-apply ${dollars(fee)} from ${ROOT_CANAL} 30`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Enter a reason.');
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, 0);
});

test('r is dimmed naming money.refund for the front desk and no refund is sent', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('r');
  const refund = page.getByTestId('menu-row-ledger.refund');
  await expect(refund).toHaveClass(/dimmed/);
  await expect(refund).toContainText('Needs money.refund');
  await expect(page.getByTestId('menu-row-ledger.unapply')).not.toHaveClass(/dimmed/);
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Ledger');
  assert.deepEqual(await postsTo(cursor, /\/refund$/), []);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, fee);
});

test('u is dimmed naming money.receive for the office manager and no un-apply is sent', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await managerLedger(patient.patient_id);
  const cursor = await page.fetchCursor();
  await page.press('u');
  const unapply = page.getByTestId('menu-row-ledger.unapply');
  await expect(unapply).toHaveClass(/dimmed/);
  await expect(unapply).toContainText('Needs money.receive');
  await page.press('u');
  await expect(page.getByTestId('menu-title')).toHaveText('Ledger');
  assert.deepEqual(await postsTo(cursor, /\/unapply$/), []);
});

test('r with no refundable payment says so and posts nothing', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await managerLedger(patient.patient_id);
  const cursor = await page.fetchCursor();
  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toHaveText('Nothing to refund.');
  assert.deepEqual(await postsTo(cursor, /\/refund$/), []);
});

test('a refund that lands after Esc closed the card says what was refunded and to whom, once', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await managerLedger(patient.patient_id);
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
  await page.setFetchRules([{ urlIncludes: '/refund', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await requested(cursor, '/refund');
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.releaseHold();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Refunded ${dollars(fee)} by Check to ${shownName}`);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.equal((await postsTo(cursor, /\/refund$/)).length, 1);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, 0);
});

test('an un-apply that lands after Esc closed the card says what was taken off and for whom, once', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.press('u');
  await expect(page.getByTestId('menu-title')).toHaveText('Un-apply which payment');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for taking the payment off the charge');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), UNAPPLY_REASON);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Un-apply ${dollars(fee)} from ${ROOT_CANAL} 30`);
  await page.setFetchRules([{ urlIncludes: '/unapply', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await requested(cursor, '/unapply');
  await page.press('Escape');
  await page.releaseHold();
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Took ${dollars(fee)} off the charge for ${shownName}, back to credit`,
  );
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.equal((await postsTo(cursor, /\/unapply$/)).length, 1);
});

test('typing in the refund steps and the keys of the card behind it change nothing until the refund is confirmed', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await managerLedger(patient.patient_id);
  const date = await shownDate();
  const cursor = await page.fetchCursor();
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Refund which payment');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Amount');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '1');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press('k');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for the refund');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'rpucj');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for the refund');
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patient.patient_id);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', date);
  assert.deepEqual(await postsTo(cursor, /\/refund$|\/unapply$|\/receipts$|\/charges$/), []);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, fee);
});

const OVERPAYMENT_CENTS = 5_000;

async function partAppliedPatient(): Promise<{ patient: RegisteredPatientPayload; fee: number }> {
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
  const fee = uncharged.fee_cents;
  assert.ok(fee !== null);
  const charged = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  const paid = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: fee + OVERPAYMENT_CENTS },
  });
  assert.equal(paid.status, 200, JSON.stringify(paid.body));
  return { patient, fee };
}

test('Enter on the refund amount takes the credit of a part-applied payment, not the payment amount', async () => {
  await signIn(page);
  const { patient, fee } = await partAppliedPatient();
  const payment = (await liveLedger(patient.patient_id)).rows.find((row) => row.kind === 'payment');
  assert.equal(payment?.amount_cents, fee + OVERPAYMENT_CENTS);
  assert.equal(payment?.refundable_cents, OVERPAYMENT_CENTS);
  await managerLedger(patient.patient_id);
  const cursor = await page.fetchCursor();
  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(OVERPAYMENT_CENTS)} by Check`);
  await page.press('Enter');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  const posts = await postsTo(cursor, /\/refund$/);
  assert.equal(posts.length, 1);
  assert.equal(bodyOf<{ amount_cents: number }>(posts[0]).amount_cents, OVERPAYMENT_CENTS);
});

test('a refund whose ledger refresh lands after Esc confirms the refunded patient once without reopening the card', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await managerLedger(patient.patient_id);
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, `/api/patients/${patient.patient_id}/ledger`);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Refunded ${dollars(fee)} by Check to ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/refund$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a refund that lands after Esc and a patient change names the refunded patient, not the current one', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  const other = await patientWithCompleted(NO_PROCEDURES);
  await managerLedger(patient.patient_id);
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
  await page.setFetchRules([{ urlIncludes: '/refund', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/refund');
    await page.press('Escape');
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${other.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', other.patient_id);
    await openLedger();
    const [otherName] = await page.getByTestId('ledger-name').allTextContents();
    assert.notEqual(otherName, shownName);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Refunded ${dollars(fee)} by Check to ${shownName}`);
    await expect(page.getByTestId('ledger-name')).toHaveText(otherName);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, 0);
  } finally {
    await page.releaseHold();
  }
});

test('an Esc during the ledger read behind r opens no refund menu once the read lands', async () => {
  await signIn(page);
  const { patient } = await creditedPatient();
  await managerLedger(patient.patient_id);
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('r');
    await requested(cursor, `/api/patients/${patient.patient_id}/ledger`);
    await page.press('Escape');
    await expect(page.locator('[data-testid="command-bar"][data-working="true"]')).toHaveCount(0);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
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

test('a refund that is posted keeps its confirmation when the ledger cannot be read again', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await managerLedger(patient.patient_id);
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
  await page.setFetchRules([{ urlIncludes: '/refund', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/refund');
    await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Refunded ${dollars(fee)} by Check to ${shownName}. The card could not be refreshed.`,
    );
    assert.equal((await postsTo(cursor, /\/api\/receipts\/[^/]+\/refund$/)).length, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit ${dollars(fee)}`,
    );
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.locator('[role="alert"]:not([data-testid="card-stale"])')).toHaveCount(0);
    await page.setFetchRules([]);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, 0);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('an un-apply that is posted keeps its confirmation when the ledger cannot be read again', async () => {
  await signIn(page);
  const { patient, fee } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.press('u');
  await expect(page.getByTestId('menu-title')).toHaveText('Un-apply which payment');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for taking the payment off the charge');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), UNAPPLY_REASON);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Un-apply ${dollars(fee)} from ${ROOT_CANAL} 30`);
  await page.setFetchRules([{ urlIncludes: '/unapply', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/unapply');
    await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Took ${dollars(fee)} off the charge for ${shownName}, back to credit. The card could not be refreshed.`,
    );
    assert.equal((await postsTo(cursor, /\/api\/allocations\/[^/]+\/unapply$/)).length, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
    );
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.locator('[role="alert"]:not([data-testid="card-stale"])')).toHaveCount(0);
    await page.setFetchRules([]);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, fee);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a second r on a stale ledger card after a refund reads it again and sends no second refund', async () => {
  await signIn(page);
  const { patient, fee } = await creditedPatient();
  await managerLedger(patient.patient_id);
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await refundByKeys('', 'k', REFUND_REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
  await page.setFetchRules([{ urlIncludes: '/refund', method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, '/refund');
    await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await page.setFetchRules([]);
    const reread = await page.fetchCursor();
    await page.press('r');
    await untilReadsDone(reread, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
    );
    assert.equal((await postsTo(cursor, /\/api\/receipts\/[^/]+\/refund$/)).length, 1);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});
