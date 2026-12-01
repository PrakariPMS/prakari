import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { LedgerPayload, RegisteredPatientPayload, ReportPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { dollars, ledgerKit, typedDollars } from './ledger.ts';

const page = new Browser('prakari-keyboard-ledger-payment-plan', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, api, liveLedger, makeCurrent, openLedger, fieldsOf } = ledgerKit(page);

const FROZEN_AT = '2026-06-15T17:00:00Z';
const OFFICE_DAY = '2026-06-15';
const DAY_AFTER_TRAVEL = '2026-06-17';
const TWO_DAYS_MS = 48 * 60 * 60 * 1000;
const TOTAL_CENTS = 580_000;
const DOWN_CENTS = 100_000;
const MONTHLY_CENTS = 20_000;
const MONTHLY_COUNT = 24;
const PATIENT_FIRST = 'Quill';
const PATIENT_LAST = 'Pemberley';
const PATIENT_NAME = `${PATIENT_FIRST} ${PATIENT_LAST}`;
const WORKLIST_NAME = `${PATIENT_LAST}, ${PATIENT_FIRST}`;
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const MONTHLY_DUES = [
  '2026-06-15',
  '2026-07-15',
  '2026-08-15',
  '2026-09-15',
  '2026-10-15',
  '2026-11-15',
  '2026-12-15',
  '2027-01-15',
  '2027-02-15',
  '2027-03-15',
  '2027-04-15',
  '2027-05-15',
  '2027-06-15',
  '2027-07-15',
  '2027-08-15',
  '2027-09-15',
  '2027-10-15',
  '2027-11-15',
  '2027-12-15',
  '2028-01-15',
  '2028-02-15',
  '2028-03-15',
  '2028-04-15',
  '2028-05-15',
];

function shownDay(iso: string): string {
  const [year, month, day] = iso.split('-').map(Number);
  return `${MONTHS[month - 1]} ${day}, ${year}`;
}

function scheduleRows(downStanding: string, firstMonthlyStanding: string): string[][] {
  const down = ['Down payment', shownDay(OFFICE_DAY), dollars(DOWN_CENTS), downStanding === 'Paid' ? dollars(DOWN_CENTS) : dollars(0), downStanding];
  const monthlies = MONTHLY_DUES.map((due, index) => [
    `Monthly #${index + 1}`,
    shownDay(due),
    dollars(MONTHLY_CENTS),
    dollars(0),
    index === 0 ? firstMonthlyStanding : 'Due',
  ]);
  return [down, ...monthlies];
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function endOpenPlan(patientId: string): Promise<void> {
  const ledger = await asUser<LedgerPayload>(await sessionFor(DEMO_USERS.frontDesk), `/api/patients/${patientId}/ledger`);
  const planId = ledger.status === 200 ? ledger.body.payment_plan?.id : undefined;
  if (planId === undefined) return;
  const ended = await asUser<unknown>(await sessionFor(DEMO_USERS.frontDesk), `/api/payment-plans/${planId}/end`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), reason: 'test cleanup' },
  });
  assert.equal(ended.status, 200, JSON.stringify(ended.body));
}

test('the front desk sets up a 5800 plan with 1000 down and 24 payments of 200 by keys, the balance falls when 1000 posts, and a missed installment is on the payment plans worklist after the clock moves', async () => {
  await page.timecop.freeze(FROZEN_AT);
  await signIn(page);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', OFFICE_DAY);
  const officeId = (await liveBook(page)).office_id;
  const registered = await asUser<RegisteredPatientPayload>(await sessionFor(DEMO_USERS.frontDesk), '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: PATIENT_FIRST,
        last_name: PATIENT_LAST,
        birth_date: '1984-03-09',
        mobile_phone: '5550100199',
      },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const patientId = registered.body.patient_id;
  try {
    await makeCurrent(patientId);
    await page.startKeyboardOnly();
    await openLedger();
    await expect(page.getByTestId('ledger-name')).toHaveText(PATIENT_NAME);
    await expect(page.getByTestId('ledger-payment-plan')).toHaveCount(0);

    await page.press('n');
    await typeStep('Plan total', typedDollars(TOTAL_CENTS));
    await typeStep('Down payment', typedDollars(DOWN_CENTS));
    await typeStep('Monthly payment', typedDollars(MONTHLY_CENTS));
    await typeStep('Number of monthly payments', String(MONTHLY_COUNT));
    await typeStep('First monthly payment date', 'today');
    const summary = `Set up ${dollars(TOTAL_CENTS)} plan: ${dollars(DOWN_CENTS)} down, ${MONTHLY_COUNT} × ${dollars(MONTHLY_CENTS)} monthly from ${shownDay(OFFICE_DAY)}`;
    await expect(page.getByTestId('menu-title')).toHaveText(summary);
    await page.press('Enter');
    await expect(page.getByTestId('payment-plan-summary')).toHaveText(
      `Total ${dollars(TOTAL_CENTS)} · Paid ${dollars(0)} · Plan balance ${dollars(TOTAL_CENTS)} · Started ${shownDay(OFFICE_DAY)}`,
    );
    assert.deepEqual(await fieldsOf('payment-plan-row', ['kind', 'due', 'amount', 'paid', 'standing']), scheduleRows('Due', 'Due'));

    const opened = await liveLedger(patientId);
    assert.equal(opened.payment_plan?.total_cents, TOTAL_CENTS);
    assert.equal(opened.payment_plan?.paid_cents, 0);
    assert.equal(opened.payment_plan?.balance_cents, TOTAL_CENTS);
    assert.equal(opened.payment_plan?.started_on, OFFICE_DAY);
    assert.deepEqual(
      opened.payment_plan?.installments.map((installment) => [installment.due_on, installment.kind, installment.amount_cents, installment.paid_cents, installment.standing]),
      [['2026-06-15', 'down', DOWN_CENTS, 0, 'due'], ...MONTHLY_DUES.map((due) => [due, 'monthly', MONTHLY_CENTS, 0, 'due'])],
    );

    await page.press('p');
    await typeStep('Amount', typedDollars(DOWN_CENTS));
    await expect(page.getByTestId('menu-title')).toHaveText('Tender');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText(`Take ${dollars(DOWN_CENTS)} by Card`);
    await page.press('Enter');
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(0)} · Awaiting insurance ${dollars(0)} · Credit ${dollars(DOWN_CENTS)}`,
    );
    await expect(page.getByTestId('payment-plan-summary')).toHaveText(
      `Total ${dollars(TOTAL_CENTS)} · Paid ${dollars(DOWN_CENTS)} · Plan balance ${dollars(TOTAL_CENTS - DOWN_CENTS)} · Started ${shownDay(OFFICE_DAY)}`,
    );
    assert.deepEqual(await fieldsOf('payment-plan-row', ['kind', 'due', 'amount', 'paid', 'standing']), scheduleRows('Paid', 'Due'));
    const paidDown = await liveLedger(patientId);
    assert.equal(paidDown.payment_plan?.paid_cents, DOWN_CENTS);
    assert.equal(paidDown.payment_plan?.balance_cents, TOTAL_CENTS - DOWN_CENTS);
    assert.equal(paidDown.payment_plan?.installments[0]?.standing, 'paid');
    assert.equal(paidDown.payment_plan?.installments[0]?.paid_cents, DOWN_CENTS);
    assert.equal(paidDown.payment_plan?.installments[1]?.standing, 'due');
    assert.equal(paidDown.payment_plan?.installments[1]?.paid_cents, 0);

    const traveled = await page.timecop.advance(TWO_DAYS_MS);
    assert.equal(traveled.server_now, '2026-06-17T17:00:00.000Z');
    await signIn(page);
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', DAY_AFTER_TRAVEL);
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('o');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Payment plans');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'payment_plans');
    const report = await api<ReportPayload>('/api/reports/payment_plans');
    assert.equal(report.status, 200);
    assert.equal(report.body.rows.length, 1);
    assert.equal(report.body.rows[0]?.patient_id, patientId);
    assert.deepEqual(report.body.rows[0]?.cells, [WORKLIST_NAME, MONTHLY_CENTS, 1, OFFICE_DAY, TOTAL_CENTS - DOWN_CENTS, TOTAL_CENTS]);
    assert.deepEqual(report.body.totals, [null, MONTHLY_CENTS, 1, null, TOTAL_CENTS - DOWN_CENTS, TOTAL_CENTS]);
    assert.deepEqual(await page.locator('[data-testid="report-row"] td').allTextContents(), [
      WORKLIST_NAME,
      dollars(MONTHLY_CENTS),
      '1',
      shownDay(OFFICE_DAY),
      dollars(TOTAL_CENTS - DOWN_CENTS),
      dollars(TOTAL_CENTS),
    ]);
    assert.equal(await page.locator('[data-testid="report-row"]').count(), 1);
    assert.deepEqual(await page.locator('[data-testid="report-totals"] td').allTextContents(), [
      'Total',
      dollars(MONTHLY_CENTS),
      '1',
      '—',
      dollars(TOTAL_CENTS - DOWN_CENTS),
      dollars(TOTAL_CENTS),
    ]);

    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await makeCurrent(patientId);
    await openLedger();
    await expect(page.getByTestId('payment-plan-summary')).toHaveText(
      `Total ${dollars(TOTAL_CENTS)} · Paid ${dollars(DOWN_CENTS)} · Plan balance ${dollars(TOTAL_CENTS - DOWN_CENTS)} · Started ${shownDay(OFFICE_DAY)}`,
    );
    assert.deepEqual(await fieldsOf('payment-plan-row', ['kind', 'due', 'amount', 'paid', 'standing']), scheduleRows('Paid', 'Missed'));
    const missed = await liveLedger(patientId);
    assert.equal(missed.payment_plan?.installments[1]?.standing, 'missed');
    assert.equal(missed.payment_plan?.installments[1]?.due_on, OFFICE_DAY);
    assert.equal(missed.payment_plan?.balance_cents, TOTAL_CENTS - DOWN_CENTS);

    await page.press('e');
    await typeStep('Reason for ending the plan', 'Paid off early');
    await expect(page.getByTestId('menu-title')).toHaveText(`End ${dollars(TOTAL_CENTS)} payment plan`);
    await page.press('Enter');
    await expect(page.getByTestId('ledger-payment-plan')).toHaveCount(0);
    assert.equal((await liveLedger(patientId)).payment_plan, null);
  } finally {
    await endOpenPlan(patientId);
    await page.timecop.reset();
  }
});
