import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import type { AppointmentPayload, ChartSummaryPayload, LedgerPayload, LedgerRowPayload, OfficePayload, PeopleMatchPayload, RegistrationPayload, TakePaymentRequest } from '../src/lib/api/types.ts';
import { itemState } from '../src/lib/chart/planCard.ts';
import { ledgerHeader } from '../src/lib/menu/ledger.ts';
import { coverageRows } from '../src/lib/menu/patientCard.ts';
import { formatPatientResult } from '../src/lib/menu/patientResult.ts';
import { visitTimes } from '../src/lib/time.ts';
import { balanceText, identityLine } from '../src/lib/visitDetail.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, type BrowserElement, expectLocator as expect, type FetchEntry, PERMISSIONS_PROBE } from './browser.ts';
import { chartIdOf, delay, openDayBook, pageJson, signIn, signInClinician } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, highlightedOpening, landedVisit, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { bodyOf, dollars, ledgerKit, NO_PROCEDURES, shortDay, typedDollars } from './ledger.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';

const page = new Browser('prakari-keyboard-billing-ledger', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('billing-role', () => {
  const CHART_VIEW_REFUSAL =
    'Needs chart.view. Dental assistant, Dentist, Expanded-function hygienist or EFDA, Hygienist or Owner can do this.';

  const MARISOL = 'Marisol Vega';

  const MARISOL_CHART = 'C-1001';

  const OWEN = 'Owen Mbeki';

  const OWEN_CHART = 'C-1004';

  const PLAN = 'Cigna · PPO';

  const MEMBER = 'CG-5530917';

  const GROUP = 'GRP-2208';

  const VISIT_RANGE = '8:00–9:15 AM';

  const VISIT_MINUTES = '75 min';

  const CHAIR = 'Op 1 · Crown / endo';

  const BALANCE = 'Balance $295.00';

  const PEOPLE_KEYS = [
    'person_id',
    'patient_id',
    'chart_id',
    'display_name',
    'chart_number',
    'birth_date',
    'next_visit',
    'next_visit_withheld',
  ];

  const VISIT_KEYS = ['appointment_id', 'office_id', 'date', 'starts_local'];

  const IDENTITY_KEYS = ['person_id', 'patient_id', 'chart_id', 'display_name', 'chart_number', 'birth_date', 'next_visit'];

  const CLINICAL_MARKERS = ['amalgam', 'radiograph', 'perio', 'sensitivity', 'occlusal', 'anaesthetic', 'crown prep', 'Blood pressure'];

  const CLOSED_ROWS = [
    'menu-row-record.note',
    'menu-row-view.exam',
    'menu-row-view.compare',
    'menu-row-view.compare_graph',
    'menu-row-view.export_perio',
    'menu-row-view.print_exam',
    'menu-row-view.staging_evidence',
    'menu-row-view.srp_recommendations',
    'menu-row-view.tooth',
    'menu-row-record.image',
    'notes-card',
    'perio-grid',
    'chart',
  ];

  const test = bindKeyboardTests(page);

  function sortedKeys(value: object): string[] {
    return Object.keys(value).sort();
  }

  function withoutIdentity(row: PeopleMatchPayload): Record<string, unknown> {
    const copy: Record<string, unknown> = { ...row };
    for (const key of IDENTITY_KEYS) delete copy[key];
    return copy;
  }

  const CLINICAL_CHART_READ =
    /\/api\/charts\/[^/?#]+\/(?:state|header|summary|history|prescriptions(?:\/[^?#]*)?|notes|entries|stops|plan-version|planned-items|procedure-codes|today-visit|documents(?:\/files)?|perio(?:\/[^?#]*)?)(?:[?#]|$)/;

  function clinicalReads(log: readonly FetchEntry[]): string[] {
    return log
      .filter((entry) => CLINICAL_CHART_READ.test(entry.url))
      .map((entry) => `${entry.method} ${entry.status} ${entry.url}`);
  }

  function apiFetchesAfter(log: readonly FetchEntry[], cursor: number): string[] {
    return log
      .slice(cursor)
      .filter((entry) => entry.url.includes('/api/'))
      .map((entry) => `${entry.method} ${entry.url}`);
  }

  async function peopleNamed(query: string, name: string, chart: string): Promise<PeopleMatchPayload> {
    const response = await pageJson(page, `/api/people?q=${encodeURIComponent(query)}`);
    assert.equal(response.status, 200);
    const people = response.body as PeopleMatchPayload[];
    const found = people.filter((person) => person.display_name === name && person.chart_number === chart);
    assert.equal(found.length, 1);
    return found[0];
  }

  async function coverageCells(): Promise<Array<Record<string, string>>> {
    const column = (field: string) => page.locator(`[data-testid="coverage-row"] [data-field="${field}"]`).allTextContents();
    const [plan, order, subscriber, relationship, member, group, from, to] = await Promise.all(
      ['plan', 'order', 'subscriber', 'relationship', 'member', 'group', 'from', 'to'].map(column),
    );
    return plan.map((_, index) => ({
      plan: plan[index] ?? '',
      order: order[index] ?? '',
      subscriber: subscriber[index] ?? '',
      relationship: relationship[index] ?? '',
      member: member[index] ?? '',
      group: group[index] ?? '',
      from: from[index] ?? '',
      to: to[index] ?? '',
    }));
  }

  test('billing sees the appointment, the insurance card and the ledger balance, and chart notes, perio and documents stay closed with no clinical read and no clinical marker in search', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    await page.startKeyboardOnly();
    const book = await liveBook(page);
    const visit = book.appointments.find(
      (entry) => entry.patient_name === MARISOL && entry.chart_number === MARISOL_CHART && entry.status !== 'cancelled',
    );
    assert.ok(visit);
    assert.equal(visit.starts_local.slice(11, 16), '08:00');
    assert.equal(visit.ends_local.slice(11, 16), '09:15');
    assert.equal(visit.plan_name, 'PPO');
    assert.equal(visit.balance_cents, 29500);
    assert.equal(visit.appointment_type?.name, 'Crown / endo');
    assert.equal(book.operatories.find((operatory) => operatory.id === visit.operatory_id)?.name, 'Op 1');
    const times = visitTimes(visit.starts_local, visit.ends_local, book.timezone);
    assert.equal(times.range, VISIT_RANGE);
    assert.equal(times.minutes, 75);
    await selectVisitWithKeys(page, visit);
    const panel = page.getByTestId('side-panel');
    await expect(panel.getByTestId('panel-name')).toHaveText(MARISOL);
    await expect(panel.getByTestId('panel-chart')).toHaveText(MARISOL_CHART);
    await expect(panel.getByTestId('panel-range')).toHaveText(VISIT_RANGE);
    await expect(panel.getByTestId('panel-minutes')).toHaveText(VISIT_MINUTES);
    await expect(panel.getByTestId('panel-chair')).toHaveText(CHAIR);
    await expect(panel.getByTestId('panel-balance')).toHaveText(BALANCE);
    assert.equal(balanceText(29500), BALANCE);
    await expect(panel.getByTestId('panel-identity')).toHaveText(identityLine(visit, book.date));
    assert.equal(identityLine(visit, book.date).includes(MARISOL_CHART), true);
    assert.equal(identityLine(visit, book.date).includes('PPO'), true);

    const marisol = await peopleNamed('Marisol Vega', MARISOL, MARISOL_CHART);
    const owen = await peopleNamed('Owen Mbeki', OWEN, OWEN_CHART);
    assert.deepEqual(sortedKeys(marisol), [...PEOPLE_KEYS].sort());
    assert.deepEqual(sortedKeys(owen), [...PEOPLE_KEYS].sort());
    assert.equal(marisol.next_visit_withheld, false);
    assert.equal(owen.next_visit_withheld, false);
    for (const row of [marisol, owen]) {
      if (row.next_visit !== null) assert.deepEqual(sortedKeys(row.next_visit), [...VISIT_KEYS].sort());
    }
    assert.deepEqual(withoutIdentity(marisol), { next_visit_withheld: false });
    assert.deepEqual(withoutIdentity(owen), { next_visit_withheld: false });
    const encoded = JSON.stringify([marisol, owen]);
    for (const marker of CLINICAL_MARKERS) assert.equal(encoded.includes(marker), false, encoded);

    await page.press('/');
    const menu = page.getByRole('dialog', { name: 'Command menu' });
    const filter = menu.getByTestId('menu-filter');
    await expect(menu.getByTestId('menu-title')).toHaveText('Find patient');
    await expect(filter).toBeVisible();
    await typeIntoFocused(page, filter, 'Marisol');
    const result = menu.locator('[data-testid^="menu-row-find."]:not([data-testid$=".provider-error"])');
    await expect(result).toHaveCount(1);
    const shown = formatPatientResult({
      name: marisol.display_name,
      chartNumber: marisol.chart_number,
      nextVisitDate: marisol.next_visit?.date ?? null,
      nextVisitWithheld: marisol.next_visit_withheld,
      privacy: false,
    });
    const resultText = (await result.text()).replace(/\s+/g, ' ').trim();
    assert.equal(resultText, `${shown.label} ${shown.detail}`);
    for (const marker of CLINICAL_MARKERS) assert.equal(resultText.includes(marker), false, resultText);
    await page.press('Enter');

    await page.press('d');
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-name')).toHaveText(MARISOL);
    await expect(page.getByTestId('patient-card-chart')).toHaveText(MARISOL_CHART);
    const registration = await pageJson(page, `/api/patients/${visit.patient_id}/registration`);
    assert.equal(registration.status, 200);
    const card = registration.body as RegistrationPayload;
    assert.equal(card.coverage.length, 1);
    const coverage = card.coverage[0];
    assert.ok(coverage);
    assert.equal(coverage.carrier_name, 'Cigna');
    assert.equal(coverage.plan_name, 'PPO');
    assert.equal(coverage.member_id, MEMBER);
    assert.equal(coverage.group_number, GROUP);
    assert.equal(coverage.subscriber_relationship, 'self');
    assert.equal(coverage.ordinal, 'primary');
    assert.equal(coverage.subscriber_name, MARISOL);
    assert.equal(coverage.effective_to, null);
    const expectedRows = coverageRows(card.coverage, (full) => full, book.date);
    assert.equal(expectedRows.length, 1);
    assert.equal(expectedRows[0]?.plan, PLAN);
    assert.equal(expectedRows[0]?.order, 'Primary');
    assert.equal(expectedRows[0]?.subscriber, MARISOL);
    assert.equal(expectedRows[0]?.relationship, 'Self');
    assert.equal(expectedRows[0]?.member, MEMBER);
    assert.equal(expectedRows[0]?.group, GROUP);
    assert.equal(expectedRows[0]?.to, '—');
    assert.deepEqual(
      await coverageCells(),
      expectedRows.map((row) => ({
        plan: row.plan,
        order: row.order,
        subscriber: row.subscriber,
        relationship: row.relationship,
        member: row.member,
        group: row.group,
        from: row.from,
        to: row.to,
      })),
    );

    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await page.press('Control+Space');
    await page.press('p');
    await page.press('l');
    await expect(page.getByTestId('ledger-card')).toBeVisible();
    await expect(page.getByTestId('ledger-name')).toHaveText(MARISOL);
    const ledgerResponse = await pageJson(page, `/api/patients/${visit.patient_id}/ledger`);
    assert.equal(ledgerResponse.status, 200);
    const ledger = ledgerResponse.body as LedgerPayload;
    assert.equal(ledger.balance_cents, 29500);
    const header = ledgerHeader(ledger, book.timezone);
    await expect(page.getByTestId('ledger-header')).toHaveText(header);
    assert.equal(ledger.patient_due_cents, 9_900);
    assert.equal(ledger.insurance_pending_cents, 19_600);
    assert.equal(ledger.patient_due_cents + ledger.insurance_pending_cents, ledger.balance_cents);
    assert.equal(header.startsWith('Patient owes $99.00 · Awaiting insurance $196.00 (claim submitted '), true);

    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.press('Control+Space');
    await page.press('p');
    const chartRow = page.getByTestId('menu-row-patient.chart');
    await expect(chartRow).toBeVisible();
    await expect(chartRow).toHaveClass(/dimmed/);
    await expect(chartRow).toContainText('Needs chart.view');
    for (const testId of CLOSED_ROWS) await expect(page.getByTestId(testId)).toHaveCount(0);
    const cursor = await page.fetchCursor();
    await page.press('c');
    await untilRequestsSettle(page);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toHaveText(CHART_VIEW_REFUSAL);
    for (const testId of CLOSED_ROWS) await expect(page.getByTestId(testId)).toHaveCount(0);
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
    assert.deepEqual(clinicalReads(await page.fetchLog()), []);
  });
});

describe('daybook-plan-items-front-desk', () => {
  const test = bindKeyboardTests(page);

  const LINES = [
    '#20 · DEMO-RET · Bridge retainer · $1050.00',
    '#21 · DEMO-PON · Pontic · $980.00',
    '#22 · DEMO-RET · Bridge retainer · $1050.00',
    '#32 · DEMO-EXT · Extraction · $210.00',
  ];

  async function findPatient(name: string): Promise<void> {
    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
    await page.press('Enter');
  }

  async function acceptOpenPlan(): Promise<{ chartId: string; ids: string[] }> {
    await findPatient('Vega');
    await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
    await page.press('c');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await page.press('a');
    await expect(page.getByTestId('menu-title')).toHaveText('Accept');
    await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText('Accept 4 items ($3,290, patient $1,946) for Marisol Vega?');
    await page.press('y');
    await expect(page.getByTestId('chart-toast')).toContainText('Accepted 4 items for Marisol Vega');
    const chartId = await chartIdOf(page);
    assert.notEqual(chartId, '');
    const summary = await pageJson(page, `/api/charts/${chartId}/summary`);
    assert.equal(summary.ok, true);
    const ids = ((summary.body as ChartSummaryPayload).plan?.items ?? [])
      .filter((item) => itemState(item) === 'accepted')
      .map((item) => item.plan_item_id);
    assert.equal(ids.length, 4);
    const people = (await pageJson(page, '/api/people?q=Vega')).body as Array<{ display_name: string; patient_id: string | null }>;
    const patientId = people.find((person) => person.display_name.startsWith('Marisol'))?.patient_id;
    assert.ok(patientId);
    const claims = (await pageJson(page, `/api/patients/${patientId}/claims`)).body as { coverages: Array<{ coverage_id: string }> };
    const approved = await pageJson(page, `/api/patients/${patientId}/predeterminations`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: claims.coverages[0].coverage_id,
        plan_item_ids: ids,
        number: 'PD-BOOK-LEDGER',
        approved_cents: 134400,
        expires_on: '2099-12-31',
      },
    });
    assert.equal(approved.ok, true, JSON.stringify(approved.body));
    await page.press('Escape');
    await expect(page.getByTestId('chart-toast')).toHaveCount(0);
    await page.press('Escape');
    await expect(page.getByTestId('date-label')).toBeVisible();
    return { chartId, ids };
  }

  async function bookChoice(choice: string): Promise<{ planItemIds: string[]; visit: AppointmentPayload }> {
    await findPatient('Vega');
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('r');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
    const cursor = await page.fetchCursor();
    await page.press(choice);
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    const opening = await highlightedOpening(page);
    await page.press('Enter');
    const booking = await waitForFetch(page, cursor, '/api/appointments', 'POST');
    const sent = JSON.parse(booking.requestBody) as { plan_item_ids?: string[] };
    const booked = JSON.parse(booking.responseBody) as { appointment_id: string };
    const visit = await landedVisit(page, booked.appointment_id, opening);
    await expect(page.getByTestId('panel-name')).toHaveText('Marisol Vega');
    return { planItemIds: sent.plan_item_ids ?? [], visit };
  }

  test('a stock front desk user without chart.view books plan items by letter and the panel shows the block', async () => {
    await signInClinician(page);
    await page.startKeyboardOnly();
    const accepted = await acceptOpenPlan();

    await page.signInAs(DEMO_USERS.stockFrontDesk);
    await page.open('/');
    await page.startKeyboardOnly();
    await page.waitUntilAll(
      [page.getByTestId('operatory-header').probe('result.count === 4'), PERMISSIONS_PROBE],
      'four operatory headers and loaded permissions',
    );
    const summary = await pageJson(page, `/api/charts/${accepted.chartId}/summary`);
    assert.equal(summary.ok, false);
    assert.equal(summary.status, 403);

    const one = await bookChoice('b');
    assert.deepEqual(one.planItemIds, [accepted.ids[0]]);
    await expect(page.getByTestId('plan-line')).toHaveCount(1);
    await expect(page.getByTestId('plan-line')).toHaveText(LINES[0]);

    const all = await bookChoice('a');
    assert.deepEqual(all.planItemIds, accepted.ids);
    await expect(page.getByTestId('plan-line')).toHaveCount(4);
    assert.deepEqual(
      (await page.getByTestId('plan-line').allTextContents()).map((line) => line.trim()),
      LINES,
    );

    const none = await bookChoice('n');
    assert.deepEqual(none.planItemIds, []);
    assert.deepEqual(none.visit.items, []);
    await expect(page.getByTestId('plan-line')).toHaveCount(0);
    const panel = await page.getByTestId('side-panel').evaluate((element: BrowserElement) => element.textContent ?? '');
    assert.equal(panel.includes('Planned for this visit'), false);
  });
});

describe('keyboard-ledger-financing', () => {
  const test = bindKeyboardTests(page);

  const { liveLedger, patientWithCompleted, makeCurrent, openLedger, fieldsOf, postsTo } = ledgerKit(page);

  const REMAINING_CENTS = 10_000;

  const CARD_PAYMENT_CENTS = 10_000;

  async function typeAmount(cents: number): Promise<void> {
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), typedDollars(cents));
    await page.press('Enter');
  }

  test('the front desk posts a financing approval by keys, the ledger row names the financing company and the balance falls by the amount', async () => {
    await signIn(page);
    const patient = await patientWithCompleted([
      { tooth: '3', surfaces: null },
      { tooth: '14', surfaces: null },
      { tooth: '30', surfaces: null },
    ]);
    const uncharged = (await liveLedger(patient.patient_id)).uncharged;
    assert.equal(uncharged.length, 3);
    const total = uncharged.reduce((sum, procedure) => {
      assert.ok(procedure.fee_cents !== null);
      return sum + procedure.fee_cents;
    }, 0);
    assert.ok(total > REMAINING_CENTS * 2);
    const amount = total - REMAINING_CENTS;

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
    await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 3 charges for ${chargedName}`);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(total)} · Awaiting insurance $0.00 · Credit $0.00`,
    );

    await page.press('p');
    await typeAmount(amount);
    await expect(page.getByTestId('menu-title')).toHaveText('Tender');
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Financing company');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'CareCredit');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Take ${dollars(amount)} by Financing from CareCredit`,
    );
    await page.press('Enter');

    await expect(page.getByTestId('ledger-header')).toHaveText(
      'Patient owes $100.00 · Awaiting insurance $0.00 · Credit $0.00',
    );
    await expect(page.getByTestId('ledger-receipt')).toHaveText(
      `Collected today: ${dollars(amount)} financing · Total ${dollars(amount)} · Remaining $100.00`,
    );

    const rows = await fieldsOf('ledger-row', ['kind', 'tender', 'amount']);
    const paymentRows = rows.filter(([kind]) => kind === 'Payment');
    assert.deepEqual(paymentRows, [['Payment', 'CareCredit · Financing', dollars(amount)]]);
    assert.equal(rows.some(([kind]) => kind === 'Write-off'), false);

    const receipts = (await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).map((entry) =>
      bodyOf<TakePaymentRequest>(entry),
    );
    assert.equal(receipts.length, 1);
    assert.deepEqual(Object.keys(receipts[0]).sort(), ['amount_cents', 'idempotency_key', 'source', 'tender']);
    assert.deepEqual(
      { tender: receipts[0].tender, source: receipts[0].source, amount_cents: receipts[0].amount_cents },
      { tender: 'financing', source: 'CareCredit', amount_cents: amount },
    );

    const stored = await liveLedger(patient.patient_id);
    assert.equal(stored.balance_cents, REMAINING_CENTS);
    assert.equal(stored.patient_due_cents, REMAINING_CENTS);
    assert.deepEqual(
      stored.rows
        .filter((row) => row.kind === 'payment')
        .map((row) => [row.tender, row.payer, row.amount_cents]),
      [['financing', 'CareCredit', amount]],
    );

    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  });

  test('a card payment asks for no financing company and sends no source', async () => {
    await signIn(page);
    const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
    const fee = (await liveLedger(patient.patient_id)).uncharged[0].fee_cents;
    assert.ok(fee !== null && fee > CARD_PAYMENT_CENTS);

    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    const cursor = await page.fetchCursor();

    await openLedger();
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
    );

    await page.press('p');
    await typeAmount(CARD_PAYMENT_CENTS);
    await expect(page.getByTestId('menu-title')).toHaveText('Tender');
    await page.press('c');
    await expect(page.getByTestId('menu-title')).toHaveText(`Take ${dollars(CARD_PAYMENT_CENTS)} by Card`);
    await page.press('Enter');

    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee - CARD_PAYMENT_CENTS)} · Awaiting insurance $0.00 · Credit $0.00`,
    );
    const rows = await fieldsOf('ledger-row', ['kind', 'tender', 'amount']);
    const paymentRows = rows.filter(([kind]) => kind === 'Payment');
    assert.deepEqual(paymentRows, [['Payment', 'Card', dollars(CARD_PAYMENT_CENTS)]]);

    const receipts = (await postsTo(cursor, /\/api\/patients\/[^/]+\/receipts$/)).map((entry) =>
      bodyOf<TakePaymentRequest>(entry),
    );
    assert.equal(receipts.length, 1);
    assert.equal('source' in receipts[0], false);
    assert.deepEqual(
      { tender: receipts[0].tender, amount_cents: receipts[0].amount_cents },
      { tender: 'card', amount_cents: CARD_PAYMENT_CENTS },
    );

    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  });

  test('a blank financing company shows the server refusal and leaves the balance unchanged', async () => {
    await signIn(page);
    const patient = await patientWithCompleted([{ tooth: '19', surfaces: null }]);
    const fee = (await liveLedger(patient.patient_id)).uncharged[0].fee_cents;
    assert.ok(fee !== null && fee > CARD_PAYMENT_CENTS);

    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();

    await openLedger();
    await page.press('c');
    await expect(page.getByTestId('menu-confirm')).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
    );

    await page.press('p');
    await typeAmount(CARD_PAYMENT_CENTS);
    await expect(page.getByTestId('menu-title')).toHaveText('Tender');
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Financing company');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(`Take ${dollars(CARD_PAYMENT_CENTS)} by Financing`);
    await page.press('Enter');

    await expect(page.getByTestId('registration-toast')).toHaveText('Name the financing company.');
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
    );
    assert.equal((await liveLedger(patient.patient_id)).rows.filter((row) => row.kind === 'payment').length, 0);

    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  });
});

describe('ledger-statement', () => {
  const test = bindKeyboardTests(page);

  const { api, shownDate, liveLedger, patientWithCompleted, paidPatient, makeCurrent, openLedger } = ledgerKit(page);

  const DUE = 'Amount due now: $120.50';

  const INSURANCE = 'Awaiting insurance: $732.50. This amount is with your insurance and is not due now.';

  const WRITE_OFF = 'Insurance adjustment pending: $147.00. Not due now.';

  const ESTIMATE = 'Insurance estimate: $33.33. Not yet billed; not due now.';

  const WRITE_OFF_ESTIMATE = 'Insurance adjustment expected: $11.17. Not due now.';

  const ACCOUNT_BALANCE = 'Account balance: $1044.50';

  const BALANCE = '$1044.50';

  const INSURANCE_AMOUNT = '$732.50';

  const SUBMITTED_AT = '2026-11-04 03:30:00';

  const KEY_HINT =
    'c Post charges · p Take payment · n Payment plan · r Refund · u Un-apply · j/k Row · x Reverse · s Statement · f Family statement · Esc Close';

  const ZERO_HEADER = 'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00';

  const STALE_NOTICE =
    'This card could not be read again after the last post, so what it shows is out of date. The next posting key reads it again and posts nothing.';

  const CARD_REREAD_TOAST = 'The card was read again. Nothing was posted.';

  const CARD_PAYMENT_CENTS = 4_000;

  type ShownRow = {
    date: string;
    kind: string;
    code: string;
    tooth: string;
    tender: string;
    amount: string;
    state: string;
  };

  type StatementProbe = {
    title: string[];
    office: string[];
    forWhom: string[];
    date: string[];
    due: string[];
    dueVisible: boolean[];
    estimate: string[];
    estimateVisible: boolean[];
    insurance: string[];
    insuranceVisible: boolean[];
    claims: string[];
    claimVisible: boolean[];
    writeOff: string[];
    writeOffVisible: boolean[];
    writeOffEstimate: string[];
    writeOffEstimateVisible: boolean[];
    balance: string[];
    balanceVisible: boolean[];
    credit: string[];
    whole: string;
    statementVisible: boolean;
    rows: ShownRow[];
  };

  type ScreenProbe = {
    statementDisplay: string;
    statementVisible: boolean;
    header: string;
    headerVisible: boolean;
    keys: string;
    keysVisible: boolean;
    scrimVisible: boolean;
    closeVisible: boolean;
    nameVisible: boolean;
    unchargedVisible: boolean;
    notYetCharged: boolean;
    activity: boolean;
    emptyVisible: boolean;
    printHost: boolean;
  };

  type PrintLayout = {
    others: string[];
    hostDisplay: string;
    hostIsCard: boolean;
    statementDisplay: string;
    statementVisible: boolean;
    header: string;
    headerVisible: boolean;
    headerDisplay: string;
    keysVisible: boolean;
    scrimVisible: boolean;
    closeVisible: boolean;
    nameVisible: boolean;
    unchargedVisible: boolean;
    notYetCharged: boolean;
    activity: boolean;
    emptyVisible: boolean;
  };

  const STATEMENT_PROBE = underPrintRules(`(() => {
    const nodes = (selector) => [...document.querySelectorAll(selector)];
    const text = (selector) => nodes(selector).map((node) => node.textContent);
    const visible = (selector) => nodes(selector).map((node) => node.checkVisibility());
    const fields = (node) => ({
      date: node.querySelector('[data-field="date"]').textContent,
      kind: node.querySelector('[data-field="kind"]').textContent,
      code: node.querySelector('[data-field="code"]').textContent,
      tooth: node.querySelector('[data-field="tooth"]').textContent,
      tender: node.querySelector('[data-field="tender"]').textContent,
      amount: node.querySelector('[data-field="amount"]').textContent,
      state: node.querySelector('[data-field="state"]').textContent,
    });
    const statement = document.querySelector('[data-testid="statement"]');
    return {
      title: text('[data-testid="statement-title"]'),
      office: text('[data-testid="statement-office"]'),
      forWhom: text('[data-testid="statement-for"]'),
      date: text('[data-testid="statement-date"]'),
      due: text('[data-testid="statement-due"]'),
      dueVisible: visible('[data-testid="statement-due"]'),
      estimate: text('[data-testid="statement-estimate"]'),
      estimateVisible: visible('[data-testid="statement-estimate"]'),
      insurance: text('[data-testid="statement-insurance"]'),
      insuranceVisible: visible('[data-testid="statement-insurance"]'),
      claims: text('[data-testid="statement-claim"]'),
      claimVisible: visible('[data-testid="statement-claim"]'),
      writeOff: text('[data-testid="statement-write-off"]'),
      writeOffVisible: visible('[data-testid="statement-write-off"]'),
      writeOffEstimate: text('[data-testid="statement-write-off-estimate"]'),
      writeOffEstimateVisible: visible('[data-testid="statement-write-off-estimate"]'),
      balance: text('[data-testid="statement-balance"]'),
      balanceVisible: visible('[data-testid="statement-balance"]'),
      credit: text('[data-testid="statement-credit"]'),
      whole: statement === null ? '' : statement.textContent,
      statementVisible: statement !== null && statement.checkVisibility(),
      rows: nodes('[data-testid="statement-row"]').map(fields),
    };
  })()`);

  const SCREEN_PROBE = `(() => {
    const node = (selector) => document.querySelector(selector);
    const shown = (selector) => {
      const found = node(selector);
      return found !== null && found.checkVisibility();
    };
    const heading = (name) => [...document.querySelectorAll('[data-testid="ledger-card"] h3')].find((item) => item.textContent === name);
    const activity = heading('Activity');
    const notYet = heading('Not yet charged');
    const statement = node('[data-testid="statement"]');
    const header = node('[data-testid="ledger-header"]');
    const keys = node('[data-testid="ledger-card"] .keys');
    return {
      statementDisplay: statement === null ? 'missing' : getComputedStyle(statement).display,
      statementVisible: shown('[data-testid="statement"]'),
      header: header === null ? '' : header.textContent,
      headerVisible: shown('[data-testid="ledger-header"]'),
      keys: keys === null ? '' : keys.textContent,
      keysVisible: shown('[data-testid="ledger-card"] .keys'),
      scrimVisible: shown('[data-testid="ledger-card"] .scrim'),
      closeVisible: shown('[data-testid="ledger-card"] .close'),
      nameVisible: shown('[data-testid="ledger-name"]'),
      unchargedVisible: shown('[data-testid="ledger-uncharged"]'),
      notYetCharged: notYet !== undefined && notYet.checkVisibility(),
      activity: activity !== undefined && activity.checkVisibility(),
      emptyVisible: shown('[data-testid="ledger-empty"]'),
      printHost: node('[data-testid="ledger-card"]')?.hasAttribute('data-print-host') === true,
    };
  })()`;

  const PRINT_LAYOUT = underPrintRules(`(() => {
    const node = (selector) => document.querySelector(selector);
    const shown = (selector) => {
      const found = node(selector);
      return found !== null && found.checkVisibility();
    };
    const heading = (name) => [...document.querySelectorAll('[data-testid="ledger-card"] h3')].find((item) => item.textContent === name);
    const activity = heading('Activity');
    const notYet = heading('Not yet charged');
    const shell = document.querySelector('.app-shell');
    const host = document.querySelector('[data-print-host]');
    const header = node('[data-testid="ledger-header"]');
    const statement = node('[data-testid="statement"]');
    const others = Array.from(shell.children).filter((child) => child !== host);
    return {
      others: others.map((child) => getComputedStyle(child).display),
      hostDisplay: host === null ? 'missing' : getComputedStyle(host).display,
      hostIsCard: host?.getAttribute('data-testid') === 'ledger-card',
      statementDisplay: statement === null ? 'missing' : getComputedStyle(statement).display,
      statementVisible: shown('[data-testid="statement"]'),
      header: header === null ? '' : header.textContent,
      headerVisible: shown('[data-testid="ledger-header"]'),
      headerDisplay: header === null ? 'missing' : getComputedStyle(header).display,
      keysVisible: shown('[data-testid="ledger-card"] .keys'),
      scrimVisible: shown('[data-testid="ledger-card"] .scrim'),
      closeVisible: shown('[data-testid="ledger-card"] .close'),
      nameVisible: shown('[data-testid="ledger-name"]'),
      unchargedVisible: shown('[data-testid="ledger-uncharged"]'),
      notYetCharged: notYet !== undefined && notYet.checkVisibility(),
      activity: activity !== undefined && activity.checkVisibility(),
      emptyVisible: shown('[data-testid="ledger-empty"]'),
    };
  })()`);

  function localDay(zone: string, instant: string): string {
    return new Date(`${instant.replace(' ', 'T')}Z`).toLocaleDateString('sv-SE', { timeZone: zone });
  }

  function groupedAmounts(rows: readonly LedgerRowPayload[]): string[] {
    const groups = new Map<string, number[]>();
    for (const row of rows) {
      const amounts = groups.get(row.occurred_on) ?? [];
      amounts.push(row.amount_cents);
      groups.set(row.occurred_on, amounts);
    }
    return [...groups.entries()]
      .sort(([left], [right]) => (left < right ? 1 : left > right ? -1 : 0))
      .flatMap(([, amounts]) => amounts.map((cents) => dollars(cents)));
  }

  async function officeZone(): Promise<{ name: string; timezone: string }> {
    const response = await api<OfficePayload[]>('/api/offices');
    assert.equal(response.status, 200);
    assert.equal(response.body.length, 1);
    return { name: response.body[0].name, timezone: response.body[0].timezone };
  }

  async function cardRows(): Promise<ShownRow[]> {
    const probe = `(() => {
      const card = document.querySelector('[data-testid="ledger-card"]');
      const rows = [];
      let date = '';
      for (const node of card.querySelectorAll('[data-testid="ledger-day"], [data-testid="ledger-row"]')) {
        if (node.getAttribute('data-testid') === 'ledger-day') {
          date = node.textContent;
          continue;
        }
        rows.push({
          date,
          kind: node.querySelector('[data-field="kind"]').textContent,
          code: node.querySelector('[data-field="code"]').textContent,
          tooth: node.querySelector('[data-field="tooth"]').textContent,
          tender: node.querySelector('[data-field="tender"]').textContent,
          amount: node.querySelector('[data-field="amount"]').textContent,
          state: node.querySelector('[data-field="state"]').textContent,
        });
      }
      return rows;
    })()`;
    return (await page.evalScript(probe)).result as ShownRow[];
  }

  async function typeAmount(cents: number): Promise<void> {
    await expect(page.getByTestId('menu-title')).toHaveText('Amount');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), dollars(cents).slice(1));
    await page.press('Enter');
  }

  async function untilReadsDone(cursor: number, path: string, count: number): Promise<void> {
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      const done = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes(path) && entry.done);
      if (done.length >= count) break;
      await delay(50);
    }
    await untilRequestsSettle(page);
    await page.evalScript('new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))');
  }

  test('s prints a statement whose amount due is what the patient owes, with the amount awaiting insurance on its own line and the office-local date the claim was submitted', async () => {
    await signIn(page);
    const { patient } = await paidPatient();
    const live = await liveLedger(patient.patient_id);
    const office = await officeZone();
    const submittedDay = localDay(office.timezone, SUBMITTED_AT);
    assert.notEqual(submittedDay, SUBMITTED_AT.slice(0, 10));
    assert.ok(live.rows.length > 0);
    assert.equal(live.rows.some((row) => row.entry_total_cents === 73_250), true);
    const stub: LedgerPayload = {
      ...live,
      balance_cents: 104_450,
      patient_due_cents: 12_050,
      insurance_estimate_cents: 3_333,
      write_off_estimate_cents: 1_117,
      insurance_pending_cents: 73_250,
      write_off_pending_cents: 14_700,
      credit_cents: 0,
      pending_claims: [
        { claim_id: 'claim-submitted', submitted_at: SUBMITTED_AT },
        { claim_id: 'claim-unsent', submitted_at: null },
      ],
      rows: live.rows.map((row, index) => ({ ...row, amount_cents: (index + 1) * 111 })),
    };
    const amounts = groupedAmounts(stub.rows);
    for (const amount of amounts) assert.equal(['$120.50', '$33.33', '$11.17', INSURANCE_AMOUNT, '$147.00', BALANCE].includes(amount), false);
    assert.equal(stub.rows.every((row) => row.amount_cents !== 73_250), true);
    assert.equal(12_050 + 3_333 + 1_117 + 73_250 + 14_700, 104_450);
    await page.setFetchRules([
      { urlIncludes: `/api/patients/${patient.patient_id}/ledger`, method: 'GET', respond: { status: 200, body: stub } },
    ]);
    await page.reload();
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openLedger();
    const claimDate = shortDay(submittedDay);
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes $120.50 · Insurance estimate $33.33 · Write-off estimate $11.17 · Awaiting insurance $732.50 (claim submitted ${claimDate}) · Write-off pending $147.00 · Credit $0.00`,
    );
    const [name] = await page.getByTestId('ledger-name').allTextContents();
    const statementDate = `Statement date ${shortDay(await shownDate())}`;
    await page.press('?');
    await expect(page.locator('[data-testid="key-binding"][data-path="m s"]')).toHaveCount(1);
    await expect(page.locator('[data-testid="key-binding"][data-path="m s"] .what')).toHaveText('Statement');
    await page.press('Escape');
    await expect(page.getByTestId('key-list')).toHaveCount(0);
    await page.evalScript(COUNT_PRINTS);
    const cursor = await page.fetchCursor();
    await page.press('s');
    assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
    assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
    const activity = await cardRows();
    const probe = (await page.evalScript(STATEMENT_PROBE)).result as StatementProbe;
    assert.deepEqual(probe.title, ['Statement']);
    assert.deepEqual(probe.office, [office.name]);
    assert.deepEqual(probe.forWhom, [`For ${name}`]);
    assert.deepEqual(probe.date, [statementDate]);
    assert.deepEqual(probe.rows, activity);
    assert.deepEqual(probe.rows.map((row) => row.amount), amounts);
    assert.equal(probe.statementVisible, true);
    assert.deepEqual(probe.due, [DUE]);
    assert.deepEqual(probe.dueVisible, [true]);
    assert.deepEqual(probe.estimate, [ESTIMATE]);
    assert.deepEqual(probe.estimateVisible, [true]);
    assert.deepEqual(probe.insurance, [INSURANCE]);
    assert.deepEqual(probe.insuranceVisible, [true]);
    assert.deepEqual(probe.claims, [`Claim submitted ${claimDate}`]);
    assert.deepEqual(probe.claimVisible, [true]);
    assert.deepEqual(probe.writeOff, [WRITE_OFF]);
    assert.deepEqual(probe.writeOffVisible, [true]);
    assert.deepEqual(probe.writeOffEstimate, [WRITE_OFF_ESTIMATE]);
    assert.deepEqual(probe.writeOffEstimateVisible, [true]);
    assert.deepEqual(probe.balance, [ACCOUNT_BALANCE]);
    assert.deepEqual(probe.balanceVisible, [true]);
    assert.deepEqual(probe.credit, []);
    assert.equal(probe.whole.split(BALANCE).length - 1, 1);
    assert.equal(probe.whole.split(INSURANCE_AMOUNT).length - 1, 1);
    assert.equal(probe.whole.split('$120.50').length - 1, 1);
    assert.equal(probe.whole.split('$147.00').length - 1, 1);
    assert.equal(probe.whole.split('$33.33').length - 1, 1);
    assert.equal(probe.whole.split('$11.17').length - 1, 1);
    assert.equal(probe.due[0].includes(INSURANCE_AMOUNT), false);
    assert.equal(probe.due[0].includes('$33.33'), false);
  });

  test('under the print rules only the statement shows: the shell, the scrim, the card header, the activity and the key hint are hidden, and on screen the statement is hidden', async () => {
    await signIn(page);
    const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
    const live = await liveLedger(patient.patient_id);
    assert.equal(live.patient_due_cents, 0);
    assert.equal(live.insurance_pending_cents, 0);
    assert.equal(live.write_off_pending_cents, 0);
    assert.equal(live.credit_cents, 0);
    assert.equal(live.rows.length, 0);
    assert.ok(live.uncharged.length > 0);
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openLedger();
    await expect(page.getByTestId('ledger-header')).toHaveText(ZERO_HEADER);
    await expect(page.getByTestId('statement')).toHaveCSS('display', 'none');
    const screen = (await page.evalScript(SCREEN_PROBE)).result as ScreenProbe;
    assert.deepEqual(screen, {
      statementDisplay: 'none',
      statementVisible: false,
      header: ZERO_HEADER,
      headerVisible: true,
      keys: KEY_HINT,
      keysVisible: true,
      scrimVisible: true,
      closeVisible: true,
      nameVisible: true,
      unchargedVisible: true,
      notYetCharged: true,
      activity: true,
      emptyVisible: true,
      printHost: true,
    });
    const printed = (await page.evalScript(PRINT_LAYOUT)).result as PrintLayout;
    assert.ok(printed.others.length >= 1);
    assert.deepEqual(printed.others, printed.others.map(() => 'none'));
    assert.equal(printed.hostIsCard, true);
    assert.notEqual(printed.hostDisplay, 'none');
    assert.equal(printed.statementDisplay, 'block');
    assert.equal(printed.statementVisible, true);
    assert.equal(printed.header, ZERO_HEADER);
    assert.equal(printed.headerVisible, false);
    assert.equal(printed.headerDisplay, 'none');
    assert.equal(printed.keysVisible, false);
    assert.equal(printed.scrimVisible, false);
    assert.equal(printed.closeVisible, false);
    assert.equal(printed.nameVisible, false);
    assert.equal(printed.unchargedVisible, false);
    assert.equal(printed.notYetCharged, false);
    assert.equal(printed.activity, false);
    assert.equal(printed.emptyVisible, false);
    await expect(page.getByTestId('statement-due')).toHaveCount(1);
    const due = (await page.evalScript(STATEMENT_PROBE)).result as StatementProbe;
    assert.deepEqual(due.due, ['Amount due now: $0.00']);
    assert.deepEqual(due.dueVisible, [true]);
    assert.deepEqual(due.estimate, []);
    assert.deepEqual(due.insurance, []);
    assert.deepEqual(due.claims, []);
    assert.deepEqual(due.writeOff, []);
    assert.deepEqual(due.writeOffEstimate, []);
    assert.deepEqual(due.balance, ['Account balance: $0.00']);
    assert.deepEqual(due.credit, []);
  });

  test('a patient with nothing awaiting insurance gets a statement with amount due $0.00 and no insurance, claim or adjustment line', async () => {
    await signIn(page);
    const { patient } = await paidPatient();
    const live = await liveLedger(patient.patient_id);
    assert.equal(live.patient_due_cents, 0);
    assert.equal(live.insurance_pending_cents, 0);
    assert.equal(live.write_off_pending_cents, 0);
    assert.deepEqual(live.pending_claims, []);
    await makeCurrent(patient.patient_id);
    await page.startKeyboardOnly();
    await openLedger();
    await page.evalScript(COUNT_PRINTS);
    const cursor = await page.fetchCursor();
    await page.press('s');
    assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
    assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
    const probe = (await page.evalScript(STATEMENT_PROBE)).result as StatementProbe;
    assert.deepEqual(probe.due, ['Amount due now: $0.00']);
    assert.deepEqual(probe.dueVisible, [true]);
    assert.deepEqual(probe.estimate, []);
    assert.deepEqual(probe.insurance, []);
    assert.deepEqual(probe.claims, []);
    assert.deepEqual(probe.writeOff, []);
    assert.deepEqual(probe.writeOffEstimate, []);
    assert.deepEqual(probe.balance, [`Account balance: ${dollars(live.balance_cents)}`]);
    if (live.credit_cents === 0) assert.deepEqual(probe.credit, []);
    else assert.deepEqual(probe.credit, [`Credit on account: ${dollars(live.credit_cents)}`]);
    assert.equal(probe.statementVisible, true);
  });

  test('s on a stale ledger card reads the ledger again and prints nothing', async () => {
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
        respond: { status: 500, body: { error: 'ledger_unavailable', message: 'The ledger could not be read.' } },
      },
    ]);
    const posted = await page.fetchCursor();
    try {
      await page.press('p');
      await typeAmount(CARD_PAYMENT_CENTS);
      await expect(page.getByTestId('menu-title')).toHaveText('Tender');
      await page.press('c');
      await expect(page.getByTestId('menu-title')).toHaveText('Take $40.00 by Card');
      await page.press('Enter');
      await untilReadsDone(posted, ledgerPath, 1);
      await expect(page.getByTestId('card-stale')).toHaveText(STALE_NOTICE);
      await page.setFetchRules([]);
      await page.evalScript(COUNT_PRINTS);
      const cursor = await page.fetchCursor();
      await page.press('s');
      await expect(page.getByTestId('registration-toast')).toHaveText(CARD_REREAD_TOAST);
      await expect(page.getByTestId('card-stale')).toHaveCount(0);
      await expect(page.getByTestId('command-menu')).toHaveCount(0);
      await expect(page.getByTestId('ledger-card')).toBeVisible();
      const reads = (await page.fetchLog())
        .slice(cursor)
        .filter((entry) => entry.method === 'GET' && entry.url.includes(ledgerPath) && entry.done && entry.status === 200);
      assert.equal(reads.length, 1);
      assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
      assert.equal((await page.evalScript('globalThis.__printed')).result, 0);
    } finally {
      await page.setFetchRules([]);
    }
  });
});
