import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ApplyCreditRequest,
  ChartCommandResult,
  ClaimPayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  LedgerPayload,
  OfficePayload,
  PatientClaimsPayload,
  PostChargesRequest,
  PostEobRequest,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  TakePaymentRequest,
} from '../src/lib/api/types.ts';
import { localDateOf } from '../src/lib/menu/notes.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, PROCEDURE_PROVIDER, delay, openDayBook, signIn } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused, untilRequestsSettle, visitAllowing } from './keyboard.ts';
import { NO_PROCEDURES, ROOT_CANAL, SEEDED_MONEY_CHART, bodyOf, dollars, ledgerKit, shortDay, typedDollars } from './ledger.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-ledger-payment', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, api, shownDate, liveLedger, patientWithCompleted, paidPatient, makeCurrent, openLedger, fieldsOf, postsTo, settledPostsTo, requested } = ledgerKit(page);

const CARD_PAYMENT_CENTS = 40_000;
const STALE_NOTICE =
  'This view could not refresh after your last change, so what it shows may be out of date. The next action refreshes it first without saving.';
const CARD_REREAD_TOAST = 'Refreshed. No changes were saved.';
const CARD_STILL_UNREAD_TOAST = 'Still could not refresh. No changes were saved.';
const NO_ANSWER_TOAST = 'Could not reach Prakari. If you were saving something, check it before trying again.';
const SERVER_ERROR_TOAST = 'Prakari ran into a problem. If you were saving something, check it before trying again.';

async function typeAmount(cents: number): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText('Amount');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), typedDollars(cents));
  await page.press('Enter');
}

async function takePaymentByKeys(cents: number, tenderKey: string, tenderName: string): Promise<void> {
  await page.press('p');
  await typeAmount(cents);
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press(tenderKey);
  await expect(page.getByTestId('menu-title')).toHaveText(`Take ${dollars(cents)} by ${tenderName}`);
  await page.press('Enter');
}

async function dropPermission(permission: string): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: permission }]);
}

async function officeZone(): Promise<string> {
  const response = await api<OfficePayload[]>('/api/offices');
  assert.equal(response.status, 200);
  return response.body[0].timezone;
}

function localDay(zone: string, instant: string): string {
  return new Date(`${instant.replace(' ', 'T')}Z`).toLocaleDateString('sv-SE', { timeZone: zone });
}

test('the front desk posts charges and takes a card and an HSA payment by keys and the ledger shows the remaining balance', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const fee = (await liveLedger(patient.patient_id)).uncharged[0].fee_cents;
  assert.ok(fee !== null && fee > CARD_PAYMENT_CENTS);
  const hsaCents = fee - CARD_PAYMENT_CENTS;
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  const [chargedName] = await page.getByTestId('ledger-name').allTextContents();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${chargedName}`);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
  );

  await takePaymentByKeys(CARD_PAYMENT_CENTS, 'c', 'Card');
  await expect(page.getByTestId('ledger-receipt')).toHaveText(
    `Collected today: ${dollars(CARD_PAYMENT_CENTS)} card · Total ${dollars(CARD_PAYMENT_CENTS)} · Remaining ${dollars(hsaCents)}`,
  );
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(hsaCents)} · Awaiting insurance $0.00 · Credit $0.00`,
  );

  await takePaymentByKeys(hsaCents, 'h', 'HSA');
  await expect(page.getByTestId('ledger-receipt')).toHaveText(
    `Collected today: ${dollars(CARD_PAYMENT_CENTS)} card, ${dollars(hsaCents)} HSA · Total ${dollars(fee)} · Remaining $0.00`,
  );
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );

  const receipts = (await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).map((entry) =>
    bodyOf<TakePaymentRequest>(entry),
  );
  assert.deepEqual(
    receipts.map((receipt) => [receipt.tender, receipt.amount_cents]),
    [
      ['card', CARD_PAYMENT_CENTS],
      ['hsa', hsaCents],
    ],
  );
  assert.notEqual(receipts[0].idempotency_key, receipts[1].idempotency_key);
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.balance_cents, 0);
  assert.deepEqual(
    stored.rows.filter((row) => row.kind === 'payment').map((row) => [row.tender, row.amount_cents]),
    [
      ['card', CARD_PAYMENT_CENTS],
      ['hsa', hsaCents],
    ],
  );
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
});

test('a completed procedure appears in the ledger with code, tooth, surfaces, provider and fee without re-entry', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '14', surfaces: 'MO' }]);
  const stored = (await liveLedger(patient.patient_id)).uncharged;
  assert.equal(stored.length, 1);
  const [procedure] = stored;
  assert.ok(procedure.fee_cents !== null);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await openLedger();
  await expect(page.getByText('Not yet charged')).toBeVisible();
  assert.deepEqual(await fieldsOf('ledger-uncharged-row', ['code', 'tooth', 'surfaces', 'provider', 'fee']), [
    [ROOT_CANAL, '14', 'MO', PROCEDURE_PROVIDER, dollars(procedure.fee_cents)],
  ]);
  assert.equal(procedure.code, ROOT_CANAL);
  assert.equal(procedure.tooth, '14');
  assert.equal(procedure.surfaces, 'MO');
  assert.equal(procedure.provider, PROCEDURE_PROVIDER);

  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  const [chargedName] = await page.getByTestId('ledger-name').allTextContents();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${chargedName}`);
  await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(0);
  assert.deepEqual(await fieldsOf('ledger-row', ['kind', 'code', 'tooth', 'surfaces', 'provider', 'amount']), [
    ['Charge', ROOT_CANAL, '14', 'MO', PROCEDURE_PROVIDER, dollars(procedure.fee_cents)],
  ]);
  const posts = await postsTo(cursor, /\/api\/patients\/[^/]+\/charges$/);
  assert.equal(posts.length, 1);
  const request = bodyOf<PostChargesRequest>(posts[0]);
  assert.deepEqual(request.procedure_ids, [procedure.procedure_id]);
  assert.deepEqual(Object.keys(request).sort(), ['idempotency_key', 'procedure_ids']);
});

test('a charge on a submitted claim shows the portion the patient owes as owed and the insurer share as awaiting insurance, with the office-local submitted date and the newest day first', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  const zone = await officeZone();
  const submittedAt = '2026-11-04 03:30:00';
  const row = (kind: string, occurredOn: string, amount: number, entry: string) => ({
    kind,
    occurred_on: occurredOn,
    code: kind === 'charge' ? ROOT_CANAL : null,
    tooth: kind === 'charge' ? '30' : null,
    surfaces: null,
    provider: kind === 'charge' ? PROCEDURE_PROVIDER : null,
    tender: null,
    amount_cents: amount,
    procedure_id: null,
    receipt_id: null,
    allocation_id: null,
    entry_id: entry,
    refundable_cents: null,
    reason: null,
    allowed_actions: [],
  });
  const stub: LedgerPayload = {
    responsible_person_id: 'person-stub',
    balance_cents: 73_250,
    patient_due_cents: 36_625,
    insurance_pending_cents: 36_625,
    write_off_pending_cents: 0,
    insurance_estimate_cents: 0,
    write_off_estimate_cents: 0,
    insurance_estimate_basis: { kind: 'estimate', note: 'Figured from the plan.' },
    pending_claims: [{ claim_id: 'claim-stub', submitted_at: submittedAt }],
    credit_cents: 0,
    uncharged: [],
    rows: [
      row('charge', '2026-11-02', 73_250, 'entry-1'),
      row('write_off', '2026-11-05', 1_000, 'entry-2'),
      row('reversal', '2026-11-04', 500, 'entry-3'),
    ],
    payment_plan: null,
  };
  await page.setFetchRules([{ urlIncludes: '/ledger', method: 'GET', respond: { status: 200, body: stub } }]);
  await page.reload();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();

  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes $366.25 · Awaiting insurance $366.25 (claim submitted ${shortDay(localDay(zone, submittedAt))}) · Credit $0.00`,
  );
  assert.notEqual(localDay(zone, submittedAt), submittedAt.slice(0, 10));
  assert.deepEqual(await page.getByTestId('ledger-day').allTextContents(), ['Nov 5, 2026', 'Nov 4, 2026', 'Nov 2, 2026']);
});

test('the seeded patient who was paid by the carrier shows no balance, their credit and the rows in order', async () => {
  await signIn(page);
  const people = await api<Array<{ patient_id: string; chart_number: string | null }>>(
    `/api/people?q=${encodeURIComponent(SEEDED_MONEY_CHART)}`,
  );
  const seeded = people.body.find((person) => person.chart_number === SEEDED_MONEY_CHART);
  assert.ok(seeded);
  const stored = await liveLedger(seeded.patient_id);
  assert.equal(stored.pending_claims.length, 0);
  await makeCurrent(seeded.patient_id);
  await page.startKeyboardOnly();

  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(stored.patient_due_cents)} · Awaiting insurance ${dollars(stored.insurance_pending_cents)} · Credit ${dollars(stored.credit_cents)}`,
  );
  assert.deepEqual(
    (await fieldsOf('ledger-row', ['kind', 'tender', 'amount'])).map(([kind]) => kind),
    ['Charge', 'Payment', 'Un-applied', 'Insurance payment'],
  );
  await page.press('Escape');
});

test('p l is disabled with the reason until a patient is current', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-reason-patient.ledger')).toHaveText('Find a patient first');
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/ledger')),
    [],
  );
});

test('p l is dimmed naming money.view_ledger without the permission and reads nothing', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await dropPermission('money.view_ledger');
  await signIn(page);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p']);
  const listed = page.getByTestId('menu-row-patient.ledger');
  await expect(listed).toHaveClass(/dimmed/);
  await expect(listed).toContainText('Needs ledger viewing access');
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/ledger')),
    [],
  );
});

test('c is dimmed naming money.charge without the permission and posts nothing while p stays available', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '19', surfaces: null }]);
  await dropPermission('money.charge');
  await signIn(page);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('c');
  const charge = page.getByTestId('menu-row-ledger.charge');
  await expect(charge).toHaveClass(/dimmed/);
  await expect(charge).toContainText('Needs charge posting access');
  await expect(page.getByTestId('menu-row-ledger.payment')).not.toHaveClass(/dimmed/);
  await page.press('c');
  assert.deepEqual(await postsTo(cursor, /\/charges$/), []);
  assert.equal((await liveLedger(patient.patient_id)).uncharged.length, 1);
});

test('p is dimmed naming money.receive without the permission and takes no payment while c stays available', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await dropPermission('money.receive');
  await signIn(page);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('p');
  const payment = page.getByTestId('menu-row-ledger.payment');
  await expect(payment).toHaveClass(/dimmed/);
  await expect(payment).toContainText('Needs payment collection access');
  await expect(page.getByTestId('menu-row-ledger.charge')).not.toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-title')).toHaveText('Ledger');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Ledger');
  assert.deepEqual(await postsTo(cursor, /\/receipts$/), []);
});

test('the clinician, who holds money.view_ledger alone, reads the ledger and has both money rows dimmed', async () => {
  await page.signInAs(DEMO_USERS.clinician);
  await page.open('/');
  await expect(page.getByTestId('date-label')).toBeVisible();
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await page.press('c');
  await expect(page.getByTestId('menu-row-ledger.charge')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-ledger.payment')).toHaveClass(/dimmed/);
});

test('keys pressed while the ledger card is open change nothing behind it, and Escape closes it', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  const date = await shownDate();
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  for (const key of ['j', 'k', 'ArrowDown', 'ArrowUp', ']', '[', 'Control+Space', '/', 'g', 'x', 'Enter', 'q']) {
    await page.press(key);
  }
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patient.patient_id);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', date);
  const after = (await page.fetchLog()).slice(cursor);
  assert.deepEqual(
    after.filter((entry) => entry.method !== 'GET' || entry.url.includes('/ledger')),
    [],
  );
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.press('j');
  assert.notEqual(await page.getByTestId('current-patient').attribute('data-patient-id'), patient.patient_id);
});

test('? lists the ledger card rows and Enter on Take payment starts the amount step that Escape cancels without posting', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), 'take payment');
  await expect(page.getByTestId('key-binding')).toHaveCount(1);
  await expect(page.getByTestId('key-binding')).toHaveAttribute('data-path', 'm p');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Amount');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  assert.deepEqual(await postsTo(cursor, /\/receipts$/), []);
});

test('c with nothing uncharged says so and posts nothing', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('c');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Nothing to charge.');
  assert.deepEqual(await postsTo(cursor, /\/charges$/), []);
});

test('a refused charge shows the message the server sent and the ledger stays as it was', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '2', surfaces: null }]);
  const message = 'That procedure has no fee in the schedule.';
  await page.setFetchRules([
    { urlIncludes: '/charges', method: 'POST', respond: { status: 409, body: { error: 'no_fee', message } } },
  ]);
  await page.reload();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(message);
  await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
});

test('a zero amount is refused before the tender is asked and nothing is posted', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('p');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '0');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Enter an amount above $0.00.');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual(await postsTo(cursor, /\/receipts$/), []);
});

test('Control+Space a o then l opens the ledger of the checked-out patient and p takes the payment', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'check_out', 'any');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
  await pressSequence(page, ['Control+Space', 'a', 'o']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Checked out: ${visit.patient_name}`);
  await expect(page.getByTestId('appointment-toast-ledger')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-name')).toHaveText(visit.patient_name);

  await takePaymentByKeys(100, 'a', 'Cash');
  const stored = await liveLedger(visit.patient_id);
  await expect(page.getByTestId('ledger-receipt')).toHaveText(
    `Collected today: $1.00 cash · Total $1.00 · Remaining ${dollars(stored.balance_cents)}`,
  );
  const receipts = await postsTo(cursor, /\/api\/patients\/([^/]+)\/receipts$/);
  assert.equal(receipts.length, 1);
  assert.ok(receipts[0].url.includes(visit.patient_id));
  const sent = bodyOf<TakePaymentRequest>(receipts[0]);
  assert.deepEqual([sent.tender, sent.amount_cents], ['cash', 100]);
});

test('l on a toast that is not a check-out opens nothing', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'r']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
  await expect(page.getByTestId('appointment-toast-ledger')).toHaveCount(0);
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
});

test('a ledger read that lands after another patient became current opens no card', async () => {
  await signIn(page);
  const first = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${first.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
  await page.releaseHold();
  await waitForFetch(page, cursor, `/api/patients/${first.patient_id}/ledger`);
  await delay(500);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
});

test('a ledger read that lands after the card was closed does not reopen it', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: '/api/offices', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await requested(cursor, '/api/offices');
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/receipts$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('l on the check-out toast opens the ledger of the patient who was checked out after another visit was selected', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'check_out', 'any');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'o']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Checked out: ${visit.patient_name}`);
  await page.press('j');
  await expect(page.getByTestId('current-patient')).not.toContainText(visit.patient_name);
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-name')).toHaveText(visit.patient_name);
});

test('a payment posts to the patient whose ledger the card shows', async () => {
  await signIn(page);
  const first = await patientWithCompleted(NO_PROCEDURES);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
  const cursor = await page.fetchCursor();
  await takePaymentByKeys(100, 'a', 'Cash');
  const receipts = await settledPostsTo(cursor, /\/api\/patients\/([^/]+)\/receipts$/, 1);
  assert.equal(receipts.length, 1);
  assert.ok(receipts[0].url.includes(first.patient_id));
  await expect(page.getByTestId('ledger-name')).toHaveText(shownName);
});

test('a payment that lands after Esc closed the card says what was taken, once', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.press('p');
  await typeAmount(4_000);
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Take $40.00 by Card');
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/receipts`, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await requested(cursor, '/receipts');
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.releaseHold();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.equal((await postsTo(cursor, /\/receipts$/)).length, 1);
});

test('a payment refused after Esc closed the card shows the refusal as a toast', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await page.press('p');
  await typeAmount(4_000);
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Take $40.00 by Card');
  await page.setFetchRules([
    {
      urlIncludes: `/api/patients/${patient.patient_id}/receipts`,
      method: 'POST',
      holdFirst: true,
      holdUntilReleased: true,
      respond: { status: 409, body: { error: 'allocation_exceeds_open_balance', message: 'Nothing is owed.' } },
    },
  ]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await requested(cursor, '/receipts');
  await page.press('Escape');
  await page.releaseHold();
  await expect(page.getByTestId('registration-toast')).toHaveText('Nothing is owed.');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
});

test('the check-out toast offers no Ledger and l reads nothing without money.view_ledger', async () => {
  await signIn(page);
  await dropPermission('money.view_ledger');
  await signIn(page);
  const visit = await visitAllowing(page, 'check_out', 'any');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'o']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Checked out: ${visit.patient_name}`);
  await expect(page.getByTestId('appointment-toast-ledger')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await page.press('l');
  await delay(500);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/ledger')), []);
});

test('Ctrl-Z with the ledger card open undoes nothing behind it and undoes the check-out once Esc closed the card', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'check_out', 'any');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'o']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Checked out: ${visit.patient_name}`);
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await delay(500);
  assert.deepEqual(await undoPostsSince(cursor), []);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await page.press('Escape');
  await page.pressUndo();
  await waitForFetch(page, cursor, '/undo', 'POST');
  assert.equal((await undoPostsSince(cursor)).length, 1);
});

async function undoPostsSince(cursor: number): Promise<string[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((item) => item.method === 'POST' && (item.url.endsWith('/undo') || item.requestBody.includes('"undo"')))
    .map((item) => item.url);
}


test('a charge that lands after Esc and a patient change names the charged patient once', async () => {
  await signIn(page);
  const first = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${first.patient_id}/charges`, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, '/charges');
    await page.press('Escape');
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await openLedger();
    const [secondName] = await page.getByTestId('ledger-name').allTextContents();
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${shownName}`);
    await expect(page.getByTestId('ledger-name')).toHaveText(secondName);
    const charges = await postsTo(cursor, /\/charges$/);
    assert.equal(charges.length, 1);
    assert.equal(charges[0].url.endsWith(`/api/patients/${first.patient_id}/charges`), true);
    assert.equal((await liveLedger(first.patient_id)).rows.filter((row) => row.kind === 'charge').length, 1);
    assert.equal((await liveLedger(second.patient_id)).rows.length, 0);
  } finally {
    await page.releaseHold();
  }
});

test('a payment refresh confirms the bound patient after the current patient changes during the read', async () => {
  await signIn(page);
  const first = await patientWithCompleted(NO_PROCEDURES);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${first.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await requested(cursor, `/api/patients/${first.patient_id}/ledger`);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await page.releaseHold();
    await expect(page.getByTestId('ledger-name')).toHaveText(shownName);
    await expect(page.getByTestId('ledger-receipt')).toHaveText('Collected today: $40.00 card · Total $40.00 · Remaining $0.00');
    await expect(page.getByTestId('ledger-header')).toHaveText('Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00');
    const receipts = await postsTo(cursor, /\/receipts$/);
    assert.equal(receipts.length, 1);
    assert.equal(receipts[0].url.endsWith(`/api/patients/${first.patient_id}/receipts`), true);
    const sent = bodyOf<TakePaymentRequest>(receipts[0]);
    assert.deepEqual([sent.amount_cents, sent.tender], [4_000, 'card']);
    assert.equal((await liveLedger(first.patient_id)).rows.filter((row) => row.kind === 'payment').length, 1);
    assert.equal((await liveLedger(second.patient_id)).rows.length, 0);
  } finally {
    await page.releaseHold();
  }
});

test('a payment whose ledger refresh lands after Esc confirms once without reopening the card', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await requested(cursor, `/api/patients/${patient.patient_id}/ledger`);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/receipts$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a charge refresh updates the bound patient after the current patient changes during the read', async () => {
  await signIn(page);
  const first = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const second = await patientWithCompleted(NO_PROCEDURES);
  const fee = (await liveLedger(first.patient_id)).uncharged[0].fee_cents;
  assert.ok(fee !== null);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${first.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, `/api/patients/${first.patient_id}/ledger`);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${shownName}`);
    await expect(page.getByTestId('ledger-name')).toHaveText(shownName);
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(0);
    await expect(page.getByText('Not yet charged')).toHaveCount(0);
    assert.deepEqual(await fieldsOf('ledger-row', ['kind', 'code', 'tooth', 'amount']), [
      ['Charge', ROOT_CANAL, '30', dollars(fee)],
    ]);
    await expect(page.getByTestId('ledger-header')).toHaveText(`Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`);
    const charges = await postsTo(cursor, /\/charges$/);
    assert.equal(charges.length, 1);
    assert.equal(charges[0].url.endsWith(`/api/patients/${first.patient_id}/charges`), true);
    const stored = await liveLedger(first.patient_id);
    assert.equal(stored.uncharged.length, 0);
    assert.equal(stored.rows.filter((row) => row.kind === 'charge').length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a charge that lands after Esc confirms the charged patient once', async () => {
  await signIn(page);
  const first = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${first.patient_id}/charges`, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, `/api/patients/${first.patient_id}/charges`);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    const charges = await postsTo(cursor, /\/charges$/);
    assert.equal(charges.length, 1);
    assert.equal(charges[0].url.endsWith(`/api/patients/${first.patient_id}/charges`), true);
    const stored = await liveLedger(first.patient_id);
    assert.equal(stored.uncharged.length, 0);
    assert.equal(stored.rows.filter((row) => row.kind === 'charge').length, 1);
  } finally {
    await page.releaseHold();
  }
});

async function holdReceiptsOf(patientId: string): Promise<number> {
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patientId}/receipts`, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  return page.fetchCursor();
}

async function closeWhilePaymentIsHeld(cursor: number): Promise<void> {
  await takePaymentByKeys(4_000, 'c', 'Card');
  await requested(cursor, '/receipts');
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
}

test('a reopened ledger card for another patient takes p at once while the payment started on the closed card is unanswered, and that payment still says what was taken once it lands', async () => {
  await signIn(page);
  const first = await patientWithCompleted(NO_PROCEDURES);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const cursor = await holdReceiptsOf(first.patient_id);
  try {
    await closeWhilePaymentIsHeld(cursor);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await openLedger();
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

test('a payment taken on another patients ledger card shows in the card and the earlier payment that lands afterwards says what was taken without refreshing it', async () => {
  await signIn(page);
  const first = await patientWithCompleted(NO_PROCEDURES);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const cursor = await holdReceiptsOf(first.patient_id);
  try {
    await closeWhilePaymentIsHeld(cursor);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await openLedger();
    await takePaymentByKeys(100, 'a', 'Cash');
    await expect(page.locator('[data-testid="ledger-row"][data-kind="Payment"]')).toHaveCount(1);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    const released = await page.fetchCursor();
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    assert.deepEqual((await page.fetchLog()).slice(released).filter((entry) => entry.url.includes('/ledger')), []);
    assert.equal((await liveLedger(first.patient_id)).rows.filter((row) => row.kind === 'payment').length, 1);
    assert.equal((await liveLedger(second.patient_id)).rows.filter((row) => row.kind === 'payment').length, 1);
    assert.deepEqual(await fieldsOf('ledger-row', ['kind', 'amount']), [['Payment', dollars(100)]]);
  } finally {
    await page.releaseHold();
  }
});

const LEDGER_UNAVAILABLE = 'The ledger could not be read.';
const LEDGER_READ_FAILS = (patientId: string) => ({
  urlIncludes: `/api/patients/${patientId}/ledger`,
  method: 'GET',
  respond: { status: 500, body: { error: 'ledger_unavailable', message: LEDGER_UNAVAILABLE } },
});

async function openFromKeyList(name: string, path: string): Promise<void> {
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), name);
  await expect(page.getByTestId('key-binding').first()).toHaveAttribute('data-path', path);
  await page.press('Enter');
}

async function untilReadsDone(cursor: number, path: string, count: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const done = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes(path) && entry.done);
    if (done.length >= count) break;
    await delay(50);
  }
  await untilRequestsSettle(page);
  await page.evalScript('new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
}

const HIGHLIGHTED_ROW = '[data-testid="ledger-row"][data-highlighted="true"]';

test('a ledger read that fails says why, opens no card and gives the keys back to the screen', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('registration-toast')).toHaveText(LEDGER_UNAVAILABLE);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.press('j');
  assert.notEqual(await page.getByTestId('current-patient').attribute('data-patient-id'), patient.patient_id);
});

test('opening the ledger again from the key list re-reads it and keeps the highlighted row', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await page.press('j');
  const entry = await page.locator(HIGHLIGHTED_ROW).attribute('data-entry-id');
  assert.ok(entry);
  assert.notEqual(entry, await page.getByTestId('ledger-row').first().attribute('data-entry-id'));
  const cursor = await page.fetchCursor();
  await openFromKeyList('ledger', 'p l');
  await requested(cursor, `/api/patients/${patient.patient_id}/ledger`);
  await untilRequestsSettle(page);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.locator(HIGHLIGHTED_ROW)).toHaveAttribute('data-entry-id', entry);
});

test('a re-read of the open ledger that fails says why and keeps the card, its rows and its keys', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const rows = await page.getByTestId('ledger-row').count();
  assert.equal(rows, 3);
  await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
  await openFromKeyList('ledger', 'p l');
  await expect(page.getByTestId('registration-toast')).toHaveText(LEDGER_UNAVAILABLE);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-row')).toHaveCount(rows);
  await page.press('j');
  await expect(page.getByTestId('ledger-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
});

test('keys other than Escape do nothing while a payment waits for the ledger to refresh, and the card takes them again once it has', async () => {
  await signIn(page);
  const { patient } = await paidPatient();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/ledger`, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(100, 'a', 'Cash');
    await requested(cursor, `/api/patients/${patient.patient_id}/ledger`);
    const during = await page.fetchCursor();
    for (const key of ['j', 'ArrowDown', 'c', 'p', 'r', 'u', 'x', '?']) await page.press(key);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('key-list')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByTestId('ledger-row').first()).toHaveAttribute('data-highlighted', 'true');
    assert.deepEqual((await page.fetchLog()).slice(during), []);
    await page.releaseHold();
    await untilReadsDone(cursor, '/ledger', 1);
    await page.press('j');
    await expect(page.getByTestId('ledger-row').nth(1)).toHaveAttribute('data-highlighted', 'true');
  } finally {
    await page.releaseHold();
  }
});

test('a ledger read still unanswered when a second open has answered changes nothing when it lands', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await requested(cursor, ledgerPath);
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
    const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
    const charged = await api<unknown>(`/api/patients/${patient.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
    });
    assert.equal(charged.status, 200);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 3);
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
    await expect(page.getByTestId('ledger-row')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a charge posted whose card refresh fails keeps its confirmation and leaves the rows as they were', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: '/api/offices', method: 'GET', respond: { status: 500, body: { error: 'offices_unavailable', message: 'Offices are unavailable.' } } }]);
  const cursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${shownName}. The card could not be refreshed.`);
  assert.equal((await postsTo(cursor, /\/charges$/)).length, 1);
  await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
  await expect(page.getByTestId('ledger-row')).toHaveCount(0);
});

test('a payment taken whose card refresh fails keeps its confirmation and leaves the rows as they were', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.setFetchRules([{ urlIncludes: '/api/offices', method: 'GET', respond: { status: 500, body: { error: 'offices_unavailable', message: 'Offices are unavailable.' } } }]);
  const cursor = await page.fetchCursor();
  await takePaymentByKeys(100, 'a', 'Cash');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Took $1.00 by Cash for ${shownName}. The card could not be refreshed.`);
  assert.equal((await postsTo(cursor, /\/receipts$/)).length, 1);
  await expect(page.getByTestId('ledger-row')).toHaveCount(0);
  await expect(page.getByTestId('ledger-receipt')).toHaveCount(0);
});

test('keys that post do nothing while the open ledger re-reads, and post again once the read has answered', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await openFromKeyList('ledger', 'p l');
    await requested(cursor, ledgerPath);
    const during = await page.fetchCursor();
    for (const key of ['c', 'p', 'r', 'u', 'x']) {
      await page.press(key);
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
    }
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    assert.deepEqual((await page.fetchLog()).slice(during), []);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Escape');
  } finally {
    await page.releaseHold();
  }
});

test('a failed ledger read that lands after Esc closed the card leaves it closed and shows no toast', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([
    {
      urlIncludes: ledgerPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(LEDGER_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await openFromKeyList('ledger', 'p l');
    await requested(cursor, ledgerPath);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a failed ledger read that lands after another patient became current opens no card and shows no toast', async () => {
  await signIn(page);
  const first = await patientWithCompleted(NO_PROCEDURES);
  const second = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  const ledgerPath = `/api/patients/${first.patient_id}/ledger`;
  await page.setFetchRules([
    {
      urlIncludes: ledgerPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(LEDGER_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await requested(cursor, ledgerPath);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a held ledger read that fails while the card stays open shows the error toast and keeps the card open', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([
    {
      urlIncludes: ledgerPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(LEDGER_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await openFromKeyList('ledger', 'p l');
    await requested(cursor, ledgerPath);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(LEDGER_UNAVAILABLE);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

test('a payment whose ledger refresh fails after Esc closed the card drops the refresh error and still says what was taken', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([
    {
      urlIncludes: ledgerPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(LEDGER_UNAVAILABLE),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await requested(cursor, ledgerPath);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a charge whose pre-post ledger read lands after the close button closed the card still posts and confirms', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, ledgerPath);
    await page.locator('[data-testid="ledger-card"] .close').click();
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    const charges = await postsTo(cursor, /\/charges$/);
    assert.equal(charges.length, 1);
    assert.equal(charges[0].url.endsWith(`/api/patients/${patient.patient_id}/charges`), true);
    const stored = await liveLedger(patient.patient_id);
    assert.equal(stored.uncharged.length, 0);
    assert.equal(stored.rows.filter((row) => row.kind === 'charge').length, 1);
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a charge whose pre-post ledger read fails after the close button closed the card shows the error toast and posts nothing', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([
    {
      urlIncludes: ledgerPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, ledgerPath);
    await page.locator('[data-testid="ledger-card"] .close').click();
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      'Prakari ran into a problem. If you were saving something, check it before trying again.',
    );
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.deepEqual(await postsTo(cursor, /\/charges$/), []);
    await page.setFetchRules([]);
    const stored = await liveLedger(patient.patient_id);
    assert.equal(stored.uncharged.length, 1);
    assert.equal(stored.rows.filter((row) => row.kind === 'charge').length, 0);
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a charge whose pre-post ledger read finds nothing to charge after the close button closed the card shows Nothing to charge and posts nothing', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, ledgerPath);
    await page.locator('[data-testid="ledger-card"] .close').click();
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText('Nothing to charge.');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.deepEqual(await postsTo(cursor, /\/charges$/), []);
  } finally {
    await page.releaseHold();
  }
});

test('a payment whose held ledger refresh fails while the card stays open keeps its confirmation and keeps the card open', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([
    {
      urlIncludes: ledgerPath,
      method: 'GET',
      holdFirst: true,
      holdUntilReleased: true,
      respond: internalError(),
    },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await requested(cursor, ledgerPath);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}. The card could not be refreshed.`);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-row')).toHaveCount(0);
    await expect(page.getByTestId('ledger-receipt')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/receipts$/)).length, 1);
    await page.setFetchRules([]);
    assert.equal((await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'payment').length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a payment that is taken keeps its confirmation when the ledger cannot be read again', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(CARD_PAYMENT_CENTS, 'c', 'Card');
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Took $400.00 by Card for ${shownName}. The card could not be refreshed.`,
    );
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-row')).toHaveCount(0);
    await expect(page.getByTestId('ledger-receipt')).toHaveCount(0);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.locator('[role="alert"]:not([data-testid="card-stale"])')).toHaveCount(0);
    await page.setFetchRules([]);
    assert.equal((await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'payment').length, 1);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a charge that is posted keeps its confirmation when the ledger cannot be read again', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const chargesPath = `/api/patients/${patient.patient_id}/charges`;
  await page.setFetchRules([{ urlIncludes: chargesPath, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await requested(cursor, chargesPath);
    await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 2);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Posted 1 charge for ${shownName}. The card could not be refreshed.`,
    );
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/charges$/)).length, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-uncharged-row')).toHaveCount(1);
    await expect(page.getByTestId('ledger-row')).toHaveCount(0);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.locator('[role="alert"]:not([data-testid="card-stale"])')).toHaveCount(0);
    await page.setFetchRules([]);
    const stored = await liveLedger(patient.patient_id);
    assert.equal(stored.uncharged.length, 0);
    assert.equal(stored.rows.filter((row) => row.kind === 'charge').length, 1);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a 401 on the ledger re-read keeps the payment confirmation, and the next posting key signs out', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.evalScript('globalThis.__pkBeforeReload = true');
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { urlIncludes: ledgerPath, method: 'GET', respond: unauthenticated },
    { urlIncludes: '/api/session', method: 'GET', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Took $40.00 by Card for ${shownName}. The card could not be refreshed.`,
    );
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.getByTestId('card-stale')).toHaveAttribute('role', 'alert');
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(demoRole(page, 'Front desk')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkBeforeReload === true')).result, true);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    await page.press('p');
    await expect(demoRole(page, 'Front desk')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkBeforeReload === true')).result, false);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.setFetchRules([]);
    const cookie = await sessionFor(DEMO_USERS.frontDesk);
    const stored = await asUser<LedgerPayload>(cookie, ledgerPath);
    assert.equal(stored.status, 200);
    assert.equal(stored.body.rows.filter((row) => row.kind === 'payment').length, 1);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a 500 with no message on a ledger read shows a sentence and never internal', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([
    { urlIncludes: ledgerPath, method: 'GET', respond: internalError() },
  ]);
  try {
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      'Prakari ran into a problem. If you were saving something, check it before trying again.',
    );
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    const pageText = String((await page.evalScript('document.body.innerText')).result ?? '');
    assert.equal(/request_failed|internal/.test(pageText), false);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a second p on a card that could not be re-read reads it again and takes no payment', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Took $40.00 by Card for ${shownName}. The card could not be refreshed.`,
    );
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.getByTestId('card-stale')).toHaveAttribute('role', 'alert');
    await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
    const reread = await page.fetchCursor();
    await page.press('p');
    await requested(reread, ledgerPath);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    const duringReread = await page.fetchCursor();
    await page.press('p');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    assert.deepEqual((await page.fetchLog()).slice(duringReread), []);
    await page.releaseHold();
    await untilReadsDone(reread, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    await expect(page.getByTestId('ledger-row')).toHaveCount(1);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await page.press('Escape');
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, 4_000);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test('a second p on a stale card whose re-read fails again keeps the notice and posts nothing', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    const reread = await page.fetchCursor();
    await page.press('p');
    await untilReadsDone(reread, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_STILL_UNREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a payment the server never answered leaves the card stale', async () => {
  await signIn(page);
  const droppedPatient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(droppedPatient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const droppedLedger = `/api/patients/${droppedPatient.patient_id}/ledger`;
  const droppedReceipts = `/api/patients/${droppedPatient.patient_id}/receipts`;
  await page.setFetchRules([{ urlIncludes: droppedReceipts, method: 'POST', dropFirstResponse: true }]);
  const droppedCursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await expect(page.getByTestId('registration-toast')).toHaveText(NO_ANSWER_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await page.setFetchRules([]);
    const reread = await page.fetchCursor();
    await page.press('p');
    await untilReadsDone(reread, droppedLedger, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    assert.equal((await postsTo(droppedCursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);

    const errorPatient = await patientWithCompleted(NO_PROCEDURES);
    await makeCurrent(errorPatient.patient_id);
    await openLedger();
    const errorLedger = `/api/patients/${errorPatient.patient_id}/ledger`;
    const errorReceipts = `/api/patients/${errorPatient.patient_id}/receipts`;
    await page.setFetchRules([
      { urlIncludes: errorReceipts, method: 'POST', respond: internalError() },
    ]);
    const errorCursor = await page.fetchCursor();
    await takePaymentByKeys(4_000, 'c', 'Card');
    await expect(page.getByTestId('registration-toast')).toHaveText(SERVER_ERROR_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await page.setFetchRules([]);
    const errorReread = await page.fetchCursor();
    await page.press('p');
    await untilReadsDone(errorReread, errorLedger, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal((await postsTo(errorCursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a 4xx refusal on a payment post does not make the card stale', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const receiptsPath = `/api/patients/${patient.patient_id}/receipts`;
  const refusal = 'The books are closed for today.';
  await page.setFetchRules([
    { urlIncludes: receiptsPath, method: 'POST', respond: { status: 409, body: { error: 'period_closed', message: refusal } } },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await expect(page.getByTestId('registration-toast')).toHaveText(refusal);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await page.setFetchRules([]);
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await page.press('Escape');
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
  } finally {
    await page.setFetchRules([]);
  }
});

test('Esc on a stale ledger card closes it and reopening reads fresh without the notice', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([LEDGER_READ_FAILS(patient.patient_id)]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await untilReadsDone(cursor, ledgerPath, 1);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await page.setFetchRules([]);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await openLedger();
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await page.press('Escape');
  } finally {
    await page.setFetchRules([]);
  }
});

test('another patient made current while a ledger card is stale opens without the stale notice', async () => {
  await signIn(page);
  const firstPatient = await patientWithCompleted(NO_PROCEDURES);
  const secondPatient = await patientWithCompleted(NO_PROCEDURES);
  const secondRead = await api<{ display_name: string }>(`/api/patients/${secondPatient.patient_id}`);
  assert.equal(secondRead.status, 200);
  await makeCurrent(firstPatient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const firstLedger = `/api/patients/${firstPatient.patient_id}/ledger`;
  const secondLedger = `/api/patients/${secondPatient.patient_id}/ledger`;
  await page.setFetchRules([LEDGER_READ_FAILS(firstPatient.patient_id)]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await untilReadsDone(cursor, firstLedger, 1);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await page.setFetchRules([]);
    await makeCurrent(secondPatient.patient_id);
    const opened = await page.fetchCursor();
    await openFromKeyList('ledger', 'p l');
    await untilReadsDone(opened, secondLedger, 1);
    await expect(page.getByTestId('ledger-name')).toHaveText(secondRead.body.display_name);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
    );
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await page.press('Escape');
  } finally {
    await page.setFetchRules([]);
  }
});

test('a payment answered 200 with a body that is not JSON leaves the card stale and says to check it', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const receiptsPath = `/api/patients/${patient.patient_id}/receipts`;
  await page.evalScript(`(() => {
    const target = ${JSON.stringify(receiptsPath)};
    const inner = window.fetch.bind(window);
    globalThis.__pkRestoreFetch = () => {
      window.fetch = inner;
    };
    window.fetch = async (...args) => {
      const response = await inner(...args);
      const url = typeof args[0] === 'string' ? args[0] : args[0] instanceof Request ? args[0].url : String(args[0]);
      const method = (args[1]?.method ?? (args[0] instanceof Request ? args[0].method : 'GET')).toUpperCase();
      if (method === 'POST' && url.includes(target) && response.ok) {
        window.fetch = inner;
        return new Response('<html>proxy ok</html>', { status: 200, headers: { 'content-type': 'text/html' } });
      }
      return response;
    };
  })()`);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await expect(page.getByTestId('registration-toast')).toHaveText(NO_ANSWER_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
    await expect(page.getByTestId('card-stale')).toHaveAttribute('role', 'alert');
    const reread = await page.fetchCursor();
    await page.press('p');
    await untilReadsDone(reread, ledgerPath, 1);
    await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, 4_000);
  } finally {
    await page.evalScript('if (typeof globalThis.__pkRestoreFetch === "function") globalThis.__pkRestoreFetch()');
  }
});

test('a ledger reopened while its payment is unanswered is read only after the payment is answered', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const cursor = await holdReceiptsOf(patient.patient_id);
  try {
    await closeWhilePaymentIsHeld(cursor);
    const reopenCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('command-bar')).toHaveAttribute('data-working', 'true');
    await expect(page.getByTestId('menu-working')).toHaveText('Loading…');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog()).slice(reopenCursor).filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath)),
      [],
    );
    await page.releaseHold();
    await untilReadsDone(reopenCursor, ledgerPath, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    const log = (await page.fetchLog()).slice(cursor);
    const postIndex = log.findIndex((entry) => entry.method === 'POST' && entry.url.includes('/receipts'));
    const getIndex = log.findIndex((entry, index) => index >= reopenCursor - cursor && entry.method === 'GET' && entry.url.includes(ledgerPath));
    assert.ok(postIndex >= 0 && getIndex > postIndex);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a ledger reopened while its payment is unanswered opens after the payment fails with no answer', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const receiptsPath = `/api/patients/${patient.patient_id}/receipts`;
  await page.setFetchRules([
    { urlIncludes: receiptsPath, method: 'POST', holdFirst: true, holdUntilReleased: true, dropFirstResponse: true },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await closeWhilePaymentIsHeld(cursor);
    const reopenCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('command-bar')).toHaveAttribute('data-working', 'true');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog()).slice(reopenCursor).filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath)),
      [],
    );
    await page.releaseHold();
    await untilReadsDone(reopenCursor, ledgerPath, 1);
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('registration-toast')).toHaveText(NO_ANSWER_TOAST);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, 4_000);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

test("another patient's ledger opens at once while a payment is unanswered", async () => {
  await signIn(page);
  const first = await patientWithCompleted(NO_PROCEDURES);
  const second = await patientWithCompleted(NO_PROCEDURES);
  const secondRead = await api<{ display_name: string }>(`/api/patients/${second.patient_id}`);
  assert.equal(secondRead.status, 200);
  await makeCurrent(first.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [firstName] = await page.getByTestId('ledger-name').allTextContents();
  const cursor = await holdReceiptsOf(first.patient_id);
  try {
    await closeWhilePaymentIsHeld(cursor);
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#patient=${second.patient_id}`)}`);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', second.patient_id);
    await openLedger();
    await expect(page.getByTestId('ledger-name')).toHaveText(secondRead.body.display_name);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
    );
    const held = (await page.fetchLog()).slice(cursor).find((entry) => entry.method === 'POST' && entry.url.includes('/receipts'));
    assert.equal(held?.done, false);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${firstName}`);
    await expect(page.getByTestId('ledger-name')).toHaveText(secondRead.body.display_name);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('Esc during the wait for an unanswered payment closes the card with no failure toast, and a later reopen reads fresh', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  const cursor = await holdReceiptsOf(patient.patient_id);
  try {
    await closeWhilePaymentIsHeld(cursor);
    const reopenCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'l']);
    await expect(page.getByTestId('command-bar')).toHaveAttribute('data-working', 'true');
    await expect(page.getByTestId('menu-working')).toHaveText('Loading…');
    assert.deepEqual(
      (await page.fetchLog()).slice(reopenCursor).filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath)),
      [],
    );
    await page.press('Escape');
    await expect(page.getByTestId('menu-working')).toHaveCount(0);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    assert.deepEqual(
      (await page.fetchLog()).slice(reopenCursor).filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath)),
      [],
    );
    await openLedger();
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    assert.equal((await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('a reopened ledger card for the same patient reads at once after the payment answers and its late refresh does not change the card', async () => {
  await signIn(page);
  const patient = await patientWithCompleted(NO_PROCEDURES);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  const ledgerPath = `/api/patients/${patient.patient_id}/ledger`;
  await page.setFetchRules([{ urlIncludes: ledgerPath, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await takePaymentByKeys(4_000, 'c', 'Card');
    await requested(cursor, ledgerPath);
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    const heldBeforeReopen = (await page.fetchLog())
      .slice(cursor)
      .find((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath));
    assert.equal(heldBeforeReopen?.done, false);
    const reopenCursor = await page.fetchCursor();
    await openLedger();
    await expect(page.getByTestId('ledger-name')).toHaveText(shownName);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    const reopenReads = (await page.fetchLog())
      .slice(reopenCursor)
      .filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath) && entry.done);
    assert.equal(reopenReads.length, 1);
    assert.deepEqual(await fieldsOf('ledger-row', ['kind', 'amount']), [['Payment', dollars(4_000)]]);
    await expect(page.getByTestId('ledger-receipt')).toHaveCount(0);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    const heldAfterReopen = (await page.fetchLog())
      .slice(cursor)
      .find((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath));
    assert.equal(heldAfterReopen?.done, false);
    const secondPayment = await api<unknown>(`/api/patients/${patient.patient_id}/receipts`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), tender: 'cash', amount_cents: 1_500 },
    });
    assert.equal(secondPayment.status, 200);
    await page.releaseHold();
    await untilReadsDone(cursor, ledgerPath, 2);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Took $40.00 by Card for ${shownName}`);
    await expect(page.getByTestId('ledger-name')).toHaveText(shownName);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $40.00',
    );
    assert.deepEqual(await fieldsOf('ledger-row', ['kind', 'amount']), [['Payment', dollars(4_000)]]);
    await expect(page.getByTestId('ledger-receipt')).toHaveCount(0);
    await expect(page.getByTestId('card-stale')).toHaveCount(0);
    assert.equal((await liveLedger(patient.patient_id)).credit_cents, 5_500);
  } finally {
    await page.releaseHold();
    await page.setFetchRules([]);
  }
});

const CROWN = 'DEMO-CRN';
const BUILDUP = 'DEMO-BLD';
const CARD_PORTION_CENTS = 40_000;
const HSA_PORTION_CENTS = 33_250;
const PATIENT_PORTION_CENTS = CARD_PORTION_CENTS + HSA_PORTION_CENTS;

const WILLA = { first_name: 'Willa', last_name: 'Portion', birth_date: '1984-03-09', mobile_phone: '5550100190' };

async function patientWithCrownAndBuildup(person = WILLA): Promise<RegisteredPatientPayload> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const officeId = (await liveBook(page)).office_id;
  const today = await shownDate();
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person,
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
  const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO 50');
  assert.ok(plan);
  const coverage: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plan.insurance_plan_id,
    subscriber_person_id: registered.body.person_id,
    subscriber_relationship: 'self',
    member_id: 'MB-5521907',
    group_number: 'GRP-4471',
    ordinal: 'primary',
    effective_from: shiftDate(today, -30),
  };
  const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverage,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
  const commands = [
    { code: CROWN, surfaces: null },
    { code: BUILDUP, surfaces: 'MO' },
  ].map((seed) => {
    const code = catalog.body.codes.find((entry) => entry.code === seed.code);
    assert.ok(code, `no ${seed.code} in the demo`);
    return {
      command: 'record_completed_procedure',
      input: {
        chart_id: registered.body.chart_id,
        procedure_code_id: code.id,
        service_date: today,
        provider_id: DENTIST_ID,
        office_id: officeId,
        target: { numbering_system: 'universal', tooth: '14', surfaces: seed.surfaces, region_kind: null, region: null },
        plan_item_id: null,
        material: null,
        alloy: null,
      },
    };
  });
  const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  const uncharged = (await asUser<LedgerPayload>(billing, `/api/patients/${registered.body.patient_id}/ledger`)).body.uncharged;
  for (const code of [CROWN, BUILDUP]) {
    const procedure = uncharged.find((entry) => entry.code === code);
    assert.ok(procedure);
    const charged = await asUser<unknown>(billing, `/api/patients/${registered.body.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: [procedure.procedure_id] },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
  }
  return registered.body;
}

type StatementLines = {
  due: string;
  estimate: string | null;
  insurance: string | null;
  writeOff: string | null;
  writeOffEstimate: string | null;
  balance: string;
};

const STATEMENT_LINE_TEST_IDS: Record<keyof StatementLines, string> = {
  due: 'statement-due',
  estimate: 'statement-estimate',
  insurance: 'statement-insurance',
  writeOff: 'statement-write-off',
  writeOffEstimate: 'statement-write-off-estimate',
  balance: 'statement-balance',
};

async function expectStatementLines(lines: StatementLines): Promise<void> {
  for (const key of Object.keys(STATEMENT_LINE_TEST_IDS) as Array<keyof StatementLines>) {
    const expected = lines[key];
    const line = page.getByTestId(STATEMENT_LINE_TEST_IDS[key]);
    if (expected === null) await expect(line).toHaveCount(0);
    else await expect(line).toHaveText(expected);
  }
}

async function typeClaimStep(title: string, text: string | null): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== null) await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

function claimLineTitle(claim: ClaimPayload, index: number): string {
  const line = claim.lines[index];
  return [line.code, line.tooth, line.surfaces].filter((part) => part !== null).join(' ');
}

test('the patient pays the crown and buildup portion by card and HSA and the ledger is zero after the expected insurance payment', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithCrownAndBuildup();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await openLedger();
  await takePaymentByKeys(CARD_PORTION_CENTS, 'c', 'Card');
  await expect(page.getByTestId('ledger-receipt')).toHaveText(
    'Collected today: $400.00 card · Total $400.00 · Remaining $1400.00',
  );
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $332.50 · Insurance estimate $732.50 · Write-off estimate $335.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  await expectStatementLines({
    due: 'Amount due now: $332.50',
    estimate: 'Insurance estimate: $732.50. Not yet billed; not due now.',
    insurance: null,
    writeOff: null,
    writeOffEstimate: 'Insurance adjustment expected: $335.00. Not due now.',
    balance: 'Account balance: $1400.00',
  });
  assert.equal(33_250 + 73_250 + 33_500, 140_000);
  await takePaymentByKeys(HSA_PORTION_CENTS, 'h', 'HSA');
  await expect(page.getByTestId('ledger-receipt')).toHaveText(
    'Collected today: $400.00 card, $332.50 HSA · Total $732.50 · Remaining $1067.50',
  );
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Insurance estimate $732.50 · Write-off estimate $335.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  const receipts = (await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).map((entry) => bodyOf<TakePaymentRequest>(entry));
  assert.deepEqual(
    receipts.map((receipt) => [receipt.tender, receipt.amount_cents]),
    [
      ['card', CARD_PORTION_CENTS],
      ['hsa', HSA_PORTION_CENTS],
    ],
  );
  assert.notEqual(receipts[0].idempotency_key, receipts[1].idempotency_key);
  const paid = await liveLedger(patient.patient_id);
  assert.equal(paid.balance_cents, 106_750);
  assert.equal(paid.patient_due_cents, 0);
  assert.equal(paid.insurance_estimate_cents, 73_250);
  assert.equal(paid.write_off_estimate_cents, 33_500);
  assert.equal(paid.insurance_estimate_basis?.kind, 'estimate');
  assert.equal(paid.credit_cents, 0);
  assert.deepEqual(
    paid.rows.filter((row) => row.kind === 'payment').map((row) => [row.tender, row.amount_cents]),
    [
      ['card', CARD_PORTION_CENTS],
      ['hsa', HSA_PORTION_CENTS],
    ],
  );

  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO 50 on paper?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');

  const claims = await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`);
  assert.equal(claims.status, 200);
  const [claim] = claims.body.claims;
  assert.deepEqual(
    claim.lines.map((line) => [line.code, line.fee_cents, line.allowed_cents, line.expected_cents]),
    [
      [CROWN, 145_000, 118_000, 59_000],
      [BUILDUP, 35_000, 28_500, 14_250],
    ],
  );
  const patientByLine = claim.lines.map((line) => line.allowed_cents - (line.expected_cents ?? 0));
  assert.deepEqual(patientByLine, [59_000, 14_250]);
  assert.equal(patientByLine[0] + patientByLine[1], PATIENT_PORTION_CENTS);
  const paidByLine = claim.lines.map((line) => line.expected_cents ?? 0);
  const eobCursor = await page.fetchCursor();
  await page.press('e');
  for (let index = 0; index < claim.lines.length; index += 1) {
    const title = claimLineTitle(claim, index);
    await typeClaimStep(`${title} · Allowed`, null);
    await typeClaimStep(`${title} · Write-off`, null);
    await typeClaimStep(`${title} · Paid`, typedDollars(paidByLine[index]));
    await typeClaimStep(`${title} · Patient`, null);
  }
  await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
  await page.press('k');
  await expect(page.getByTestId('menu-title')).toHaveText(
    'Post EOB · Write-off $335.00 · Insurance $732.50 · Patient $732.50 · Check',
  );
  const [shownName] = await page.getByTestId('claims-name').allTextContents();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Posted EOB for ${shownName}: write-off $335.00, insurance $732.50, patient $732.50.`,
  );
  const eobPosts = await postsTo(eobCursor, /\/api\/claims\/[^/]+\/eob$/);
  assert.equal(eobPosts.length, 1);
  const sent = bodyOf<PostEobRequest>(eobPosts[0]);
  assert.equal(sent.method, 'check');
  assert.deepEqual(
    sent.lines.map((line) => [line.allowed_cents, line.write_off_cents, line.paid_cents, line.patient_cents, line.open_cents]),
    [
      [118_000, 27_000, 59_000, 59_000, 0],
      [28_500, 6_500, 14_250, 14_250, 0],
    ],
  );

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  const settled = await liveLedger(patient.patient_id);
  assert.equal(settled.balance_cents, 0);
  assert.equal(settled.patient_due_cents, 0);
  assert.equal(settled.insurance_pending_cents, 0);
  assert.equal(settled.write_off_pending_cents, 0);
  assert.equal(settled.credit_cents, 0);
});


test('after the claim is submitted the ledger keeps what the patient still owes, shows the insurer share as awaiting insurance and the write-off as an estimate, and a payment of that portion leaves the claim figures as they were', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const patient = await patientWithCrownAndBuildup({
    first_name: 'Nell',
    last_name: 'Shared',
    birth_date: '1985-04-12',
    mobile_phone: '5550100191',
  });
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await takePaymentByKeys(CARD_PORTION_CENTS, 'c', 'Card');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $332.50 · Insurance estimate $732.50 · Write-off estimate $335.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Create a claim for');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO 50 on paper?');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim submitted.');
  const [claim] = (await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`)).body.claims;
  assert.ok(claim.submitted_at);
  const claimDay = shortDay(localDateOf(await officeZone(), claim.submitted_at));
  const awaiting = `Awaiting insurance $732.50 (claim submitted ${claimDay})`;

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes $332.50 · Write-off estimate $335.00 · ${awaiting} · Credit $0.00`,
  );
  const submitted = await liveLedger(patient.patient_id);
  assert.equal(submitted.balance_cents, 140_000);
  assert.equal(submitted.patient_due_cents, 33_250);
  assert.equal(submitted.insurance_estimate_cents, 0);
  assert.equal(submitted.write_off_estimate_cents, 33_500);
  assert.equal(submitted.insurance_pending_cents, 73_250);
  assert.equal(submitted.write_off_pending_cents, 0);
  assert.equal(submitted.insurance_estimate_basis?.kind, 'estimate');
  assert.equal(33_250 + 33_500 + 73_250, submitted.balance_cents);
  await expectStatementLines({
    due: 'Amount due now: $332.50',
    estimate: null,
    insurance: 'Awaiting insurance: $732.50. This amount is with your insurance and is not due now.',
    writeOff: null,
    writeOffEstimate: 'Insurance adjustment expected: $335.00. Not due now.',
    balance: 'Account balance: $1400.00',
  });
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const chartSummary = await asUser<{ money: unknown }>(clinician, `/api/charts/${patient.chart_id}/summary`);
  assert.equal(chartSummary.status, 200);
  assert.deepEqual(chartSummary.body.money, {
    balance_cents: 140_000,
    patient_due_cents: 33_250,
    insurance_estimate_cents: 0,
    write_off_estimate_cents: 33_500,
    insurance_pending_cents: 73_250,
    write_off_pending_cents: 0,
  });

  await takePaymentByKeys(HSA_PORTION_CENTS, 'h', 'HSA');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes $0.00 · Write-off estimate $335.00 · ${awaiting} · Credit $0.00`,
  );
  await expectStatementLines({
    due: 'Amount due now: $0.00',
    estimate: null,
    insurance: 'Awaiting insurance: $732.50. This amount is with your insurance and is not due now.',
    writeOff: null,
    writeOffEstimate: 'Insurance adjustment expected: $335.00. Not due now.',
    balance: 'Account balance: $1067.50',
  });
  const paid = await liveLedger(patient.patient_id);
  assert.equal(paid.balance_cents, 106_750);
  assert.equal(paid.patient_due_cents, 0);
  assert.equal(paid.write_off_estimate_cents, 33_500);
  assert.equal(paid.insurance_pending_cents, 73_250);
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
});


const CREDIT_ON_FILE_CENTS = 20_000;
const APPLY_QUESTION = `Apply ${dollars(CREDIT_ON_FILE_CENTS)} of credit to the oldest charges?`;
const NO_CREDIT_TO_APPLY_TOAST = 'No credit can be applied to what this patient owes.';

async function patientWithCreditAndAnOpenCharge(): Promise<{ patient: RegisteredPatientPayload; fee: number }> {
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
  const fee = uncharged.fee_cents;
  assert.ok(fee !== null && fee > CREDIT_ON_FILE_CENTS);
  const credit = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: CREDIT_ON_FILE_CENTS },
  });
  assert.equal(credit.status, 200, JSON.stringify(credit.body));
  const charged = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  return { patient, fee };
}

const CARD_KEY_HINT = '[data-testid="ledger-card"] .keys';

async function listedApplyCreditBindings(count: number): Promise<void> {
  const hint = page.locator(CARD_KEY_HINT);
  if (count > 0) await expect(hint).toContainText('a Apply credit');
  else await expect(hint).not.toContainText('Apply credit');
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), 'apply credit');
  await expect(page.getByTestId('key-binding')).toHaveCount(count);
  if (count > 0) await expect(page.getByTestId('key-binding')).toHaveAttribute('data-path', 'm a');
  await page.press('Escape');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
}

test('a applies the credit on file to the oldest charge after a confirmation on the card, and at zero says so and posts nothing', async () => {
  await signIn(page);
  const { patient, fee } = await patientWithCreditAndAnOpenCharge();
  const offered = await liveLedger(patient.patient_id);
  assert.equal(offered.credit_cents, CREDIT_ON_FILE_CENTS);
  assert.equal(offered.applicable_credit_cents, CREDIT_ON_FILE_CENTS);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit ${dollars(CREDIT_ON_FILE_CENTS)}`,
  );
  const cursor = await page.fetchCursor();
  await listedApplyCreditBindings(1);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText(APPLY_QUESTION);
  await page.press('Enter');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    `Patient owes ${dollars(fee - CREDIT_ON_FILE_CENTS)} · Awaiting insurance $0.00 · Credit $0.00`,
  );
  assert.deepEqual(
    (await fieldsOf('ledger-row', ['kind', 'amount'])).filter(([kind]) => kind === 'Credit applied'),
    [['Credit applied', dollars(CREDIT_ON_FILE_CENTS)]],
  );
  await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  const posts = await postsTo(cursor, /\/api\/patients\/[^/]+\/credit\/apply$/);
  assert.equal(posts.length, 1);
  assert.ok(posts[0].url.endsWith(`/api/patients/${patient.patient_id}/credit/apply`));
  assert.deepEqual(Object.keys(bodyOf<ApplyCreditRequest>(posts[0])), ['idempotency_key']);
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.credit_cents, 0);
  assert.equal(stored.applicable_credit_cents, 0);
  assert.equal(stored.patient_due_cents, fee - CREDIT_ON_FILE_CENTS);

  await page.press('a');
  await expect(page.getByTestId('registration-toast')).toHaveText(NO_CREDIT_TO_APPLY_TOAST);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await postsTo(cursor, /\/credit\/apply$/)).length, 1);
  await listedApplyCreditBindings(0);
});

test('a is dimmed naming money.receive without the permission and applies nothing', async () => {
  await signIn(page);
  const { patient } = await patientWithCreditAndAnOpenCharge();
  await dropPermission('money.receive');
  await signIn(page);
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const cursor = await page.fetchCursor();
  await page.press('a');
  const applying = page.getByTestId('menu-row-ledger.apply_credit');
  await expect(applying).toHaveClass(/dimmed/);
  await expect(applying).toContainText('Needs payment collection access');
  await expect(page.getByTestId('menu-title')).toHaveText('Ledger');
  assert.deepEqual(await postsTo(cursor, /\/credit\/apply$/), []);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, CREDIT_ON_FILE_CENTS);
});

test('credit applied after Esc closed the card says what was applied and to whom, once', async () => {
  await signIn(page);
  const { patient } = await patientWithCreditAndAnOpenCharge();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText(APPLY_QUESTION);
  await page.setFetchRules([{ urlIncludes: `/api/patients/${patient.patient_id}/credit/apply`, method: 'POST', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await requested(cursor, '/credit/apply');
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.releaseHold();
  await expect(page.getByTestId('registration-toast')).toHaveText(`Applied ${dollars(CREDIT_ON_FILE_CENTS)} of credit to the oldest charges for ${shownName}`);
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  assert.equal((await postsTo(cursor, /\/credit\/apply$/)).length, 1);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, 0);
});

test('credit applied whose card refresh fails keeps its confirmation and leaves the rows as they were', async () => {
  await signIn(page);
  const { patient } = await patientWithCreditAndAnOpenCharge();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  await openLedger();
  const [shownName] = await page.getByTestId('ledger-name').allTextContents();
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText(APPLY_QUESTION);
  await page.setFetchRules([{ urlIncludes: '/api/offices', method: 'GET', respond: { status: 500, body: { error: 'offices_unavailable', message: 'Offices are unavailable.' } } }]);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Applied ${dollars(CREDIT_ON_FILE_CENTS)} of credit to the oldest charges for ${shownName}. The card could not be refreshed.`,
  );
  assert.equal((await postsTo(cursor, /\/credit\/apply$/)).length, 1);
  await expect(page.getByTestId('ledger-header')).toContainText(`Credit ${dollars(CREDIT_ON_FILE_CENTS)}`);
  assert.equal((await liveLedger(patient.patient_id)).credit_cents, 0);
});
