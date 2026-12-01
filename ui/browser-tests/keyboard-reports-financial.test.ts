import assert from 'node:assert/strict';
import { after, beforeEach, describe } from 'node:test';
import type { AddCoverageRequest, ChartCommandResult, ClaimPayload, CoverageAddedPayload, EobPostedPayload, InsurancePlanPayload, LedgerPayload, PatientClaimsPayload, RegisteredPatientPayload, ReportCellPayload, ReportColumnKindPayload, ReportPayload, ReportRowPayload } from '../src/lib/api/types.ts';
import { reportTable } from '../src/lib/menu/reports.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { delay, DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { dollars, ledgerKit } from './ledger.ts';

const page = new Browser('prakari-keyboard-reports-financial', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-reports-aging', () => {
  const test = bindKeyboardTests(page);

  const { sessionFor, asUser, liveLedger, patientWithCompleted } = ledgerKit(page);

  const REPORT = '/api/reports/ar_aging';

  const COLUMNS = ['bucket', 'patient', 'insurance', 'write_off', 'total'];

  const LABELS = ['Age', 'Patient', 'Insurance', 'Write-off pending', 'Total'];

  const BUCKET_KEYS = ['0-30', '31-60', '61-90', '90+'];

  const DAYS_IN_AR_PATTERN =
    /^\d+ days?\. Total receivable -?[\d,]+\.\d{2} divided by gross production of the last 90 days [\d,]+\.\d{2}, times 90\.$/;

  function dollars(cents: number): string {
    const sign = cents < 0 ? '-' : '';
    const magnitude = Math.abs(cents);
    return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
  }

  async function signInManager(): Promise<void> {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
  }

  async function liveReport(): Promise<ReportPayload> {
    const response = await pageJson(page, REPORT);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    );
  }

  async function totalsShown(): Promise<string[]> {
    return page.locator('[data-testid="report-totals"] td').allTextContents();
  }

  async function rowKeys(): Promise<string[]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`,
    );
  }

  async function columnKeys(): Promise<string[]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`,
    );
  }

  async function definitionsShown(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-definitions"]')).flatMap((list) => {
      const terms = Array.from(list.querySelectorAll('dt')).map((term) => term.textContent);
      const texts = Array.from(list.querySelectorAll('dd')).map((text) => text.textContent);
      return terms.map((term, index) => [term, texts[index]]);
    })`);
  }

  async function openArAging(): Promise<void> {
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('i');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('AR aging');
  }

  async function createChargedProcedure(): Promise<{ fee: number; entryId: string; frontDesk: string }> {
    const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
    assert.ok(uncharged && uncharged.fee_cents !== null);
    const fee = uncharged.fee_cents;
    const charged = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
    const chargeRow = (await liveLedger(patient.patient_id)).rows.find((row) => row.kind === 'charge');
    assert.ok(chargeRow);
    return { fee, entryId: chargeRow.entry_id, frontDesk };
  }

  test('Control+Space t i shows four bucket rows whose cells and totals equal the live GET /api/reports/ar_aging, and the 0-30 Patient cell and the Total are higher than the read taken before the test charge by exactly its fee', async () => {
    await signInManager();
    const before = await liveReport();
    assert.deepEqual(
      before.rows.map((row) => row.key),
      BUCKET_KEYS,
    );
    assert.ok(before.totals !== null);
    const beforeCurrentPatient = Number(before.rows[0]?.cells[1]);
    const beforeCurrentTotal = Number(before.rows[0]?.cells[4]);
    const beforePatientTotal = Number(before.totals[1]);
    const beforeInsuranceTotal = Number(before.totals[2]);
    const beforeWriteOffTotal = Number(before.totals[3]);
    const beforeTotal = Number(before.totals[4]);
    assert.ok(beforeInsuranceTotal > 0, 'the demo book has insurance receivables to show');

    const { fee, entryId, frontDesk } = await createChargedProcedure();
    try {
      const after = await liveReport();
      assert.ok(after.totals !== null);
      assert.equal(Number(after.rows[0]?.cells[1]) - beforeCurrentPatient, fee);
      assert.equal(Number(after.rows[0]?.cells[4]) - beforeCurrentTotal, fee);
      assert.equal(Number(after.totals[1]) - beforePatientTotal, fee);
      assert.equal(Number(after.totals[2]), beforeInsuranceTotal);
      assert.equal(Number(after.totals[3]), beforeWriteOffTotal);
      assert.equal(Number(after.totals[4]) - beforeTotal, fee);

      await openArAging();
      assert.deepEqual(await columnKeys(), COLUMNS);
      assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), LABELS);
      assert.deepEqual(await rowKeys(), BUCKET_KEYS);
      assert.deepEqual(
        await shownRows(),
        after.rows.map((row) => row.cells.map((cell, index) => (index === 0 ? String(cell) : dollars(Number(cell))))),
      );
      assert.deepEqual(await totalsShown(), ['Total', ...after.totals.slice(1).map((cell) => dollars(Number(cell)))]);
      const renderedRows = await shownRows();
      const renderedTotals = await totalsShown();
      assert.equal(renderedRows[0]?.[1], dollars(beforeCurrentPatient + fee));
      assert.equal(renderedTotals[4], dollars(beforeTotal + fee));
    } finally {
      const reversed = await asUser<unknown>(frontDesk, `/api/journal-entries/${entryId}/reverse`, {
        method: 'POST',
        body: { idempotency_key: crypto.randomUUID() },
      });
      assert.equal(reversed.status, 200, JSON.stringify(reversed.body));
    }
  });

  const CIGNA = 'Cigna';

  const CIGNA_PLAN = 'PPO';

  const CIGNA_DEDUCTIBLE_CENTS = 5_000;

  const CIGNA_COINSURANCE_PERCENT = 80;

  const LONG_AGO = '2020-01-01';

  function bucketTotals(report: ReportPayload): { patient: number; insurance: number; writeOff: number; total: number } {
    assert.ok(report.totals !== null);
    return {
      patient: Number(report.totals[1]),
      insurance: Number(report.totals[2]),
      writeOff: Number(report.totals[3]),
      total: Number(report.totals[4]),
    };
  }

  async function chargedCignaPatient(): Promise<{ patient: RegisteredPatientPayload; fee: number; billing: string }> {
    const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const billing = await sessionFor(DEMO_USERS.billing);
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === CIGNA && entry.name === CIGNA_PLAN);
    assert.ok(plan, 'no Cigna PPO plan in the demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: patient.person_id,
      subscriber_relationship: 'self',
      member_id: 'MB-7714302',
      group_number: 'GRP-3306',
      ordinal: 'primary',
      effective_from: LONG_AGO,
    };
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${patient.patient_id}/coverage`, { method: 'POST', body: coverage });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
    assert.ok(uncharged && uncharged.fee_cents !== null);
    const charged = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
    return { patient, fee: uncharged.fee_cents, billing };
  }

  async function submitClaimFor(billing: string, patientId: string): Promise<void> {
    const view = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patientId}/claims`);
    assert.equal(view.status, 200, JSON.stringify(view.body));
    const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${patientId}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: view.body.coverages[0].coverage_id,
        procedure_ids: view.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
  }

  test('a charge with known plan terms puts the patient portion in the Patient column, the payer estimate in Insurance, and keeps the patient portion in Patient after the claim is submitted', async () => {
    await signInManager();
    const before = bucketTotals(await liveReport());
    const { patient, fee, billing } = await chargedCignaPatient();
    const insurerShare = Math.round(((fee - CIGNA_DEDUCTIBLE_CENTS) * CIGNA_COINSURANCE_PERCENT) / 100);
    const patientShare = fee - insurerShare;
    assert.deepEqual([fee, insurerShare, patientShare], [73_250, 54_600, 18_650]);
    const estimated = await liveLedger(patient.patient_id);
    assert.equal(estimated.patient_due_cents, patientShare);
    assert.equal(estimated.insurance_estimate_cents, insurerShare);
    assert.equal(estimated.insurance_pending_cents, 0);
    const afterCharge = bucketTotals(await liveReport());
    assert.deepEqual(
      [afterCharge.patient - before.patient, afterCharge.insurance - before.insurance, afterCharge.writeOff - before.writeOff, afterCharge.total - before.total],
      [patientShare, insurerShare, 0, fee],
    );

    await submitClaimFor(billing, patient.patient_id);
    const submitted = await liveLedger(patient.patient_id);
    assert.equal(submitted.patient_due_cents, patientShare);
    assert.equal(submitted.insurance_estimate_cents, 0);
    assert.equal(submitted.insurance_pending_cents, insurerShare);
    const afterSubmit = await liveReport();
    const submittedTotals = bucketTotals(afterSubmit);
    assert.deepEqual(
      [submittedTotals.patient - before.patient, submittedTotals.insurance - before.insurance, submittedTotals.writeOff - before.writeOff, submittedTotals.total - before.total],
      [patientShare, insurerShare, 0, fee],
    );

    await openArAging();
    assert.deepEqual(await totalsShown(), ['Total', ...(afterSubmit.totals ?? []).slice(1).map((cell) => dollars(Number(cell)))]);
  });

  test('the Days in AR definition on the card equals the server text', async () => {
    await signInManager();
    const live = await liveReport();
    const daysDefinition = live.definitions.find((definition) => definition.term === 'Days in AR');
    assert.ok(daysDefinition, 'expected Days in AR definition from server');
    assert.match(daysDefinition.text, DAYS_IN_AR_PATTERN);

    await openArAging();
    const shown = await definitionsShown();
    assert.deepEqual(
      shown,
      live.definitions.map((definition) => [definition.term, definition.text]),
    );
    const shownDays = shown.find(([term]) => term === 'Days in AR');
    assert.deepEqual(shownDays, ['Days in AR', daysDefinition.text]);
  });
});

describe('keyboard-reports-credit', () => {
  const test = bindKeyboardTests(page);

  const { sessionFor, asUser, liveLedger, paidPatient, openLedger } = ledgerKit(page);

  const UNAPPLY_REASON = 'Insurance pays this charge';

  const REFUND_REASON = 'Patient paid twice';

  const COLUMNS = ['patient', 'received', 'tender', 'paid', 'credit', 'reason'];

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

  async function liveReport(): Promise<ReportPayload> {
    const response = await pageJson(page, '/api/reports/credit_balances');
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function shownRows(): Promise<string[][]> {
    const shown = await page.evalScript(
      'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent))',
    );
    return shown.result as string[][];
  }

  async function columnKeys(): Promise<string[]> {
    const shown = await page.evalScript(
      'Array.from(document.querySelectorAll(\'[data-testid="report-column"]\')).map((column) => column.getAttribute(\'data-column\'))',
    );
    return shown.result as string[];
  }

  async function highlightedKey(): Promise<string | null> {
    const shown = await page.evalScript(
      'Array.from(document.querySelectorAll(\'[data-testid="report-row"][data-highlighted="true"]\')).map((row) => row.getAttribute(\'data-key\'))',
    );
    const keys = shown.result as Array<string | null>;
    return keys[0] ?? null;
  }

  async function openCreditBalances(): Promise<void> {
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('c');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Credit balances');
  }

  async function highlightReceipt(receiptId: string): Promise<void> {
    for (let step = 0; step < 300; step += 1) {
      const current = await highlightedKey();
      if (current === receiptId) return;
      await page.press('j');
      const deadline = Date.now() + 2_000;
      let moved = current;
      while (Date.now() < deadline) {
        moved = await highlightedKey();
        if (moved !== current) break;
        await delay(20);
      }
      if (moved === current) throw new Error(`highlight stayed on ${current} before reaching ${receiptId}`);
    }
    throw new Error(`did not reach ${receiptId}`);
  }

  function receiptIdOf(ledger: LedgerPayload): string {
    const receiptId = ledger.rows.find((row) => row.kind === 'payment')?.receipt_id;
    assert.equal(typeof receiptId, 'string');
    return receiptId ?? '';
  }

  test('Control+Space t c lists the credited patient with the credit and the un-apply reason, equal to the server read', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const { patient, fee } = await creditedPatient();
    await page.startKeyboardOnly();
    const live = await liveReport();
    assert.deepEqual(
      live.columns.map((column) => column.key),
      COLUMNS,
    );
    const liveRows = live.rows.filter((row) => row.patient_id === patient.patient_id);
    assert.equal(liveRows.length, 1);
    const liveRow = liveRows[0];
    assert.ok(liveRow);
    assert.equal(liveRow.cells[4], fee);
    assert.equal(liveRow.cells[5], UNAPPLY_REASON);
    await openCreditBalances();
    assert.deepEqual(await columnKeys(), COLUMNS);
    const formatted = reportTable(live);
    const ours = formatted.rows.find((row) => row.key === liveRow.key);
    assert.ok(ours);
    assert.equal(ours.cells[4], dollars(fee));
    assert.equal(ours.cells[5], UNAPPLY_REASON);
    assert.deepEqual(
      await shownRows(),
      formatted.rows.map((row) => row.cells),
    );
  });

  test('o on the credited row makes that patient current and a refund by keys removes the receipt from the report', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const { patient, fee } = await creditedPatient();
    await page.startKeyboardOnly();
    const before = await liveLedger(patient.patient_id);
    const receiptId = receiptIdOf(before);
    const listed = await liveReport();
    assert.equal(listed.rows.filter((row) => row.key === receiptId).length, 1);
    await openCreditBalances();
    await expect(page.locator(`[data-testid="report-row"][data-key="${receiptId}"]`)).toHaveCount(1);
    await highlightReceipt(receiptId);
    await page.press('o');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patient.patient_id);
    await page.startKeyboardOnly();
    await openLedger();
    await refundByKeys('', 'k', REFUND_REASON);
    await expect(page.getByTestId('menu-title')).toHaveText(`Refund ${dollars(fee)} by Check`);
    await page.press('Enter');
    await expect(page.getByTestId('ledger-header')).toHaveText(
      `Patient owes ${dollars(fee)} · Awaiting insurance $0.00 · Credit $0.00`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('ledger-card')).toHaveCount(0);
    await page.startKeyboardOnly();
    await openCreditBalances();
    const after = await liveReport();
    assert.equal(after.rows.filter((row) => row.key === receiptId).length, 0);
    await expect(page.locator(`[data-testid="report-row"][data-key="${receiptId}"]`)).toHaveCount(0);
  });
});

describe('keyboard-reports-fees', () => {
  const test = bindKeyboardTests(page);

  const REPORT = '/api/reports/contracted_fees';

  const NO_VALUE = '—';

  const COLUMN_KEYS = ['carrier', 'plan', 'code', 'practice', 'contracted', 'share', 'previous', 'since'];

  const COLUMN_LABELS = [
    'Carrier',
    'Plan',
    'Code',
    'Practice fee',
    'Contracted fee',
    'Share',
    'Share before',
    'Practice fee since',
  ];

  const COLUMN_BASES = ['the practice schedule today', "the plan's allowed schedule today"];

  function dollars(cents: number): string {
    const sign = cents < 0 ? '-' : '';
    const magnitude = Math.abs(cents);
    return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
  }

  function cents(text: string): number {
    return Math.round(Number(text.replace('$', '')) * 100);
  }

  function percent(basisPoints: number): string {
    const tenths = Math.round(Math.abs(basisPoints) / 10);
    const sign = basisPoints < 0 ? '-' : '';
    return `${sign}${Math.floor(tenths / 10)}.${tenths % 10}%`;
  }

  function shareBasisPoints(contractedCents: number, practiceCents: number): number {
    const scaled = contractedCents * 10_000;
    const quotient = Math.floor(scaled / practiceCents);
    const remainder = scaled % practiceCents;
    return remainder * 2 >= practiceCents ? quotient + 1 : quotient;
  }

  function shownCell(kind: ReportColumnKindPayload, cell: ReportCellPayload | null): string {
    if (cell === null) return NO_VALUE;
    if (kind === 'money') return dollars(Number(cell));
    if (kind === 'percent') return percent(Number(cell));
    if (kind === 'date') return shortDate(String(cell));
    return String(cell);
  }

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    );
  }

  async function totalsShown(): Promise<string[]> {
    return page.locator('[data-testid="report-totals"] td').allTextContents();
  }

  async function liveReport(): Promise<ReportPayload> {
    const response = await pageJson(page, REPORT);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function signInManager(): Promise<void> {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
  }

  test('Control+Space t f shows Contracted fees with the demo Delta rows and each row matches the live server read and contracted-over-practice share', async () => {
    await signInManager();
    const live = await liveReport();
    assert.equal(live.name, 'contracted_fees');
    assert.equal(live.title, 'Contracted fees');
    assert.equal(live.period, null);
    assert.equal(live.totals, null);
    assert.ok(live.rows.length > 0, 'the demo has contracted fee rows');

    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    const menuRow = page.getByTestId('menu-row-contracted_fees');
    await expect(menuRow).toContainText('Contracted fees');
    await expect(menuRow).toContainText('f');
    await page.press('f');

    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Contracted fees');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'contracted_fees');
    assert.deepEqual(
      await read(
        `Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`,
      ),
      COLUMN_KEYS,
    );
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(),
      COLUMN_LABELS,
    );
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(),
      COLUMN_BASES,
    );
    assert.deepEqual(await totalsShown(), []);

    const expectedRows = live.rows.map((row) =>
      row.cells.map((cell, index) => shownCell(live.columns[index]?.kind ?? 'text', cell)),
    );
    const rows = await shownRows();
    assert.deepEqual(rows, expectedRows);

    const deltaRows = rows.filter((row) => row[0] === 'Delta');
    assert.ok(deltaRows.length > 0, 'expected at least one Delta row');
    for (const row of deltaRows) {
      const practiceCents = cents(row[3] ?? '');
      const contractedCents = cents(row[4] ?? '');
      assert.ok(practiceCents > 0, `expected positive practice fee on ${JSON.stringify(row)}`);
      assert.equal(row[5], percent(shareBasisPoints(contractedCents, practiceCents)));
    }

    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
  });
});

describe('keyboard-reports-payer-payments', () => {
  const test = bindKeyboardTests(page);

  const REPORT = '/api/reports/unapplied_payments';

  const CROWN = 'DEMO-CRN';

  const DELTA = 'Delta';

  const ADULT_BIRTH = '1984-03-09';

  const MEMBER_ID = 'MB-6612408';

  const GROUP_NUMBER = 'GRP-5582';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const NO_VALUE = '—';

  const TOTALS_LABEL = 'Total';

  const MATCHED_STATUS = 'Matched';

  const EXPECTED_COLUMNS = ['carrier', 'received', 'tender', 'amount', 'matched', 'claims', 'unapplied', 'status'];

  type Json<T> = { status: number; body: T };

  type PostedCarrierPayment = {
    receiptId: string;
    paidCents: number;
    carrier: string;
    tender: string;
    receivedOn: string;
  };

  function letters(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
    return text[0].toUpperCase() + text.slice(1);
  }

  function digits(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += String(Math.floor(Math.random() * 10));
    return text;
  }

  function dollars(cents: number): string {
    const sign = cents < 0 ? '-' : '';
    const magnitude = Math.abs(cents);
    return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
  }

  function shownCell(kind: ReportColumnKindPayload, cell: ReportCellPayload | null): string {
    if (cell === null) return NO_VALUE;
    if (kind === 'money') return dollars(Number(cell));
    if (kind === 'date') return shortDate(String(cell));
    return String(cell);
  }

  function shownRow(report: ReportPayload, cells: ReadonlyArray<ReportCellPayload | null>): string[] {
    return cells.map((cell, index) => shownCell(report.columns[index]?.kind ?? 'text', cell));
  }

  function shownTotals(report: ReportPayload): string[] {
    assert.ok(report.totals, 'the report has a totals row');
    return report.totals.map((cell, index) => (index === 0 && cell === null ? TOTALS_LABEL : shownCell(report.columns[index]?.kind ?? 'text', cell)));
  }

  function columnIndex(report: ReportPayload, key: string): number {
    const index = report.columns.findIndex((column) => column.key === key);
    assert.ok(index >= 0, key);
    return index;
  }

  function totalNumber(report: ReportPayload, key: string): number {
    assert.ok(report.totals, 'the report has a totals row');
    const cell = report.totals[columnIndex(report, key)];
    assert.equal(typeof cell, 'number', `${key} ${JSON.stringify(cell)}`);
    return cell as number;
  }

  async function signInManager(): Promise<void> {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
  }

  async function sessionFor(userId: string): Promise<string> {
    const response = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    assert.equal(response.ok, true);
    const pair = response.headers.getSetCookie()[0]?.split(';')[0];
    assert.ok(pair);
    return pair;
  }

  async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await page.request(path, {
      method: init?.method ?? 'GET',
      headers: { cookie, 'content-type': 'application/json' },
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    return { status: response.status, body: (await response.json()) as T };
  }

  async function liveReport(query = ''): Promise<ReportPayload> {
    const response = await pageJson(page, `${REPORT}${query}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
  }

  async function totalsShown(): Promise<string[]> {
    return page.locator('[data-testid="report-totals"] td').allTextContents();
  }

  async function rowKeys(): Promise<string[]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`);
  }

  async function definitionsShown(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-definitions"]')).flatMap((list) => {
      const terms = Array.from(list.querySelectorAll('dt')).map((term) => term.textContent);
      const texts = Array.from(list.querySelectorAll('dd')).map((text) => text.textContent);
      return terms.map((term, index) => [term, texts[index]]);
    })`);
  }

  function isReportGet(entry: FetchEntry): boolean {
    if (entry.method !== 'GET' || !entry.done) return false;
    return new URL(entry.url, 'http://local').pathname.endsWith(REPORT);
  }

  async function waitForReportRead(cursor: number): Promise<Record<string, string>> {
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const found = (await page.fetchLog()).slice(cursor).find(isReportGet);
      if (found) {
        assert.equal(found.status, 200);
        return Object.fromEntries(new URL(found.url, 'http://local').searchParams);
      }
      await delay(50);
    }
    throw new Error('the card never read the payer payments report');
  }

  async function postCrownEob(): Promise<PostedCarrierPayment> {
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
        person: { first_name: letters(7), last_name: letters(8), birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201, JSON.stringify(registered.body));
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === DELTA && entry.name === 'PPO');
    assert.ok(plan, 'no Delta PPO plan in the demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: MEMBER_ID,
      group_number: GROUP_NUMBER,
      ordinal: 'primary',
      effective_from: shiftDate(today, -30),
    };
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
      method: 'POST',
      body: coverage,
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
    const code = catalog.body.codes.find((entry) => entry.code === CROWN);
    assert.ok(code, `no ${CROWN} in the demo`);
    const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'record_completed_procedure',
            input: {
              chart_id: registered.body.chart_id,
              procedure_code_id: code.id,
              service_date: today,
              provider_id: DENTIST_ID,
              office_id: officeId,
              target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
        ],
      },
    });
    assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
    const ledger = await asUser<LedgerPayload>(billing, `/api/patients/${registered.body.patient_id}/ledger`);
    const charged = await asUser<unknown>(billing, `/api/patients/${registered.body.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: ledger.body.uncharged.map((procedure) => procedure.procedure_id) },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
    const view = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    assert.equal(view.status, 200, JSON.stringify(view.body));
    const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${registered.body.patient_id}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: view.body.coverages[0].coverage_id,
        procedure_ids: view.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
    const claims = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    const claim = claims.body.claims.find((entry) => entry.claim_id === created.body.claim_id);
    assert.ok(claim);
    return postEobPayment(billing, officeId, today, claim);
  }

  async function postEobPayment(billing: string, officeId: string, today: string, claim: ClaimPayload): Promise<PostedCarrierPayment> {
    assert.equal(claim.lines.length, 1);
    const line = claim.lines[0];
    assert.equal(line.code, CROWN);
    assert.equal(claim.carrier, DELTA);
    const writeOff = line.fee_cents - line.allowed_cents;
    const paid = Math.floor(line.allowed_cents / 2);
    assert.ok(paid > 0, `expected positive paid amount, got ${paid}`);
    const patientPortion = line.allowed_cents - paid;
    const posted = await asUser<EobPostedPayload>(billing, `/api/claims/${claim.claim_id}/eob`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        office_id: officeId,
        method: 'eft',
        lines: [
          {
            procedure_id: line.procedure_id,
            allowed_cents: line.allowed_cents,
            write_off_cents: writeOff,
            paid_cents: paid,
            patient_cents: patientPortion,
            open_cents: 0,
          },
        ],
      },
    });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
    assert.ok(posted.body.receipt_id, 'posting a paid EOB creates a carrier receipt');
    assert.equal(posted.body.paid_cents, paid);
    return {
      receiptId: posted.body.receipt_id,
      paidCents: paid,
      carrier: claim.carrier,
      tender: 'eft',
      receivedOn: today,
    };
  }

  async function openPayerPayments(): Promise<void> {
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-unapplied_payments')).toContainText('Payer payments');
    await expect(page.getByTestId('menu-row-unapplied_payments')).toContainText('m');
    await page.press('m');
    await expect(page.getByTestId('report-card')).toBeVisible();
  }

  test('Control+Space t m opens Payer payments for this month listing the posted carrier payment as Matched, equal to the server read, with the Received total raised by that exact amount', async () => {
    await signInManager();
    const before = await liveReport();
    const beforeReceived = totalNumber(before, 'amount');
    const beforeMatched = totalNumber(before, 'matched');
    const beforeUnapplied = totalNumber(before, 'unapplied');

    const posted = await postCrownEob();
    assert.equal(before.rows.some((row) => row.key === posted.receiptId), false);

    const cursor = await page.fetchCursor();
    await openPayerPayments();
    assert.deepEqual(await waitForReportRead(cursor), {});

    const after = await liveReport();
    assert.equal(after.name, 'unapplied_payments');
    assert.equal(after.title, 'Payer payments');
    assert.ok(after.period !== null, 'default period is this month');
    assert.equal(totalNumber(after, 'amount') - beforeReceived, posted.paidCents);
    assert.equal(totalNumber(after, 'matched') - beforeMatched, posted.paidCents);
    assert.equal(totalNumber(after, 'unapplied'), beforeUnapplied);

    const postedRowIndex = after.rows.findIndex((row) => row.key === posted.receiptId);
    assert.ok(postedRowIndex >= 0, `receipt ${posted.receiptId} is listed`);
    const liveRow = after.rows[postedRowIndex];
    assert.deepEqual(liveRow.cells, [
      posted.carrier,
      posted.receivedOn,
      posted.tender,
      posted.paidCents,
      posted.paidCents,
      1,
      0,
      MATCHED_STATUS,
    ]);

    await expect(page.getByTestId('report-title')).toHaveText('Payer payments');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'unapplied_payments');
    await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(after.period.from)} to ${shortDate(after.period.to)}`);

    assert.deepEqual(
      await read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
      EXPECTED_COLUMNS,
    );
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(),
      after.columns.map((column) => column.label),
    );
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(),
      after.columns.flatMap((column) => (column.basis === null ? [] : [column.basis])),
    );
    assert.deepEqual(await rowKeys(), after.rows.map((row) => row.key));
    const tableRows = await shownRows();
    assert.deepEqual(tableRows, after.rows.map((row) => shownRow(after, row.cells)));
    assert.deepEqual(tableRows[postedRowIndex], [
      posted.carrier,
      shortDate(posted.receivedOn),
      posted.tender,
      dollars(posted.paidCents),
      dollars(posted.paidCents),
      '1',
      '$0.00',
      MATCHED_STATUS,
    ]);
    assert.deepEqual(await totalsShown(), shownTotals(after));
    assert.deepEqual(
      await definitionsShown(),
      after.definitions.map((definition) => [definition.term, definition.text]),
    );
  });
});

describe('keyboard-reports-writeoffs', () => {
  const test = bindKeyboardTests(page);

  const REPORT = '/api/reports/write_offs';

  const CROWN = 'DEMO-CRN';

  const DELTA = 'Delta';

  const ADULT_BIRTH = '1984-03-09';

  const MEMBER_ID = 'MB-5521907';

  const GROUP_NUMBER = 'GRP-4471';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const NO_VALUE = '—';

  const TOTALS_LABEL = 'Total';

  type Json<T> = { status: number; body: T };

  type PostedWriteOff = { writeOff: number; fee: number; carrier: string; code: string };

  function letters(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
    return text[0].toUpperCase() + text.slice(1);
  }

  function digits(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += String(Math.floor(Math.random() * 10));
    return text;
  }

  function dollars(cents: number): string {
    const sign = cents < 0 ? '-' : '';
    const magnitude = Math.abs(cents);
    return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
  }

  function percent(basisPoints: number): string {
    const tenths = Math.round(Math.abs(basisPoints) / 10);
    const sign = basisPoints < 0 ? '-' : '';
    return `${sign}${Math.floor(tenths / 10)}.${tenths % 10}%`;
  }

  function shownCell(kind: ReportColumnKindPayload, cell: ReportCellPayload | null): string {
    if (cell === null) return NO_VALUE;
    if (kind === 'money') return dollars(Number(cell));
    if (kind === 'percent') return percent(Number(cell));
    if (kind === 'date') return shortDate(String(cell));
    return String(cell);
  }

  function shownRow(report: ReportPayload, cells: ReadonlyArray<ReportCellPayload | null>): string[] {
    return cells.map((cell, index) => shownCell(report.columns[index]?.kind ?? 'text', cell));
  }

  function shownTotals(report: ReportPayload): string[] {
    assert.ok(report.totals, 'the report has a totals row');
    return report.totals.map((cell, index) => (index === 0 && cell === null ? TOTALS_LABEL : shownCell(report.columns[index]?.kind ?? 'text', cell)));
  }

  function columnIndex(report: ReportPayload, key: string): number {
    const index = report.columns.findIndex((column) => column.key === key);
    assert.ok(index >= 0, key);
    return index;
  }

  function cellNumber(report: ReportPayload, cells: ReadonlyArray<ReportCellPayload | null>, key: string): number {
    const cell = cells[columnIndex(report, key)];
    assert.equal(typeof cell, 'number', `${key} ${JSON.stringify(cell)}`);
    return cell as number;
  }

  function rowNamed(report: ReportPayload, label: string): ReportRowPayload {
    const matches = report.rows.filter((row) => row.cells[0] === label);
    assert.equal(matches.length, 1, JSON.stringify(report.rows.map((row) => row.cells[0])));
    return matches[0];
  }

  function writeOffTotal(report: ReportPayload): number {
    assert.ok(report.totals);
    return cellNumber(report, report.totals, 'write_off');
  }

  async function signInManager(): Promise<void> {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
  }

  async function sessionFor(userId: string): Promise<string> {
    const response = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    assert.equal(response.ok, true);
    const pair = response.headers.getSetCookie()[0]?.split(';')[0];
    assert.ok(pair);
    return pair;
  }

  async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await page.request(path, {
      method: init?.method ?? 'GET',
      headers: { cookie, 'content-type': 'application/json' },
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    return { status: response.status, body: (await response.json()) as T };
  }

  async function liveReport(query = ''): Promise<ReportPayload> {
    const response = await pageJson(page, `${REPORT}${query}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
  }

  async function totalsShown(): Promise<string[]> {
    return page.locator('[data-testid="report-totals"] td').allTextContents();
  }

  async function rowKeys(): Promise<string[]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`);
  }

  async function highlightedKeys(): Promise<string[]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"][data-highlighted="true"]')).map((row) => row.getAttribute('data-key'))`);
  }

  async function definitionsShown(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-definitions"]')).flatMap((list) => {
      const terms = Array.from(list.querySelectorAll('dt')).map((term) => term.textContent);
      const texts = Array.from(list.querySelectorAll('dd')).map((text) => text.textContent);
      return terms.map((term, index) => [term, texts[index]]);
    })`);
  }

  function readParams(url: string): Record<string, string> {
    return Object.fromEntries(new URL(url, 'http://local').searchParams);
  }

  function isWriteOffGet(entry: FetchEntry): boolean {
    if (entry.method !== 'GET' || !entry.done) return false;
    return new URL(entry.url, 'http://local').pathname.endsWith('/api/reports/write_offs');
  }

  async function cardParams(cursor: number): Promise<Record<string, string>> {
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      const found = (await page.fetchLog()).slice(cursor).find(isWriteOffGet);
      if (found) {
        assert.equal(found.status, 200);
        return readParams(found.url);
      }
      await delay(50);
    }
    throw new Error('the card never read the write-offs report');
  }

  async function assertCardEquals(report: ReportPayload): Promise<void> {
    assert.equal(report.name, 'write_offs');
    assert.equal(report.title, 'PPO write-offs');
    assert.ok(report.rows.length > 0, 'the report has rows');
    await expect(page.getByTestId('report-title')).toHaveText('PPO write-offs');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'write_offs');
    const period = report.period;
    assert.ok(period);
    await expect(page.getByTestId('report-subtitle')).toHaveText([`${shortDate(period.from)} to ${shortDate(period.to)}`, ...report.filters.map((filter) => filter.label)].join(' · '));
    assert.deepEqual(
      await read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
      report.columns.map((column) => column.key),
    );
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), report.columns.map((column) => column.label));
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(),
      report.columns.flatMap((column) => (column.basis === null ? [] : [column.basis])),
    );
    assert.deepEqual(await rowKeys(), report.rows.map((row) => row.key));
    assert.deepEqual(await shownRows(), report.rows.map((row) => shownRow(report, row.cells)));
    assert.deepEqual(await totalsShown(), shownTotals(report));
    assert.deepEqual(await highlightedKeys(), [report.rows[0].key]);
    assert.deepEqual(
      await definitionsShown(),
      report.definitions.map((definition) => [definition.term, definition.text]),
    );
  }

  async function openWriteOffs(): Promise<void> {
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('w');
    await expect(page.getByTestId('report-card')).toBeVisible();
  }

  async function groupedBy(letter: string): Promise<void> {
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Filter');
    await page.press('g');
    await expect(page.getByTestId('menu-title')).toHaveText('Group by');
    await page.press(letter);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
  }

  async function postCrownWriteOff(): Promise<PostedWriteOff> {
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
        person: { first_name: letters(7), last_name: letters(8), birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201, JSON.stringify(registered.body));
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === DELTA && entry.name === 'PPO');
    assert.ok(plan, 'no Delta PPO plan in the demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: MEMBER_ID,
      group_number: GROUP_NUMBER,
      ordinal: 'primary',
      effective_from: shiftDate(today, -30),
    };
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
      method: 'POST',
      body: coverage,
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
    const code = catalog.body.codes.find((entry) => entry.code === CROWN);
    assert.ok(code, `no ${CROWN} in the demo`);
    const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'record_completed_procedure',
            input: {
              chart_id: registered.body.chart_id,
              procedure_code_id: code.id,
              service_date: today,
              provider_id: DENTIST_ID,
              office_id: officeId,
              target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
        ],
      },
    });
    assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
    const ledger = await asUser<LedgerPayload>(billing, `/api/patients/${registered.body.patient_id}/ledger`);
    const charged = await asUser<unknown>(billing, `/api/patients/${registered.body.patient_id}/charges`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), procedure_ids: ledger.body.uncharged.map((procedure) => procedure.procedure_id) },
    });
    assert.equal(charged.status, 200, JSON.stringify(charged.body));
    const view = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    assert.equal(view.status, 200, JSON.stringify(view.body));
    const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${registered.body.patient_id}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: view.body.coverages[0].coverage_id,
        procedure_ids: view.body.unclaimed.flatMap((day) => day.procedures.map((procedure) => procedure.procedure_id)),
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID() },
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
    const claims = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    const claim = claims.body.claims.find((entry) => entry.claim_id === created.body.claim_id);
    assert.ok(claim);
    return postEob(billing, officeId, claim);
  }

  async function postEob(billing: string, officeId: string, claim: ClaimPayload): Promise<PostedWriteOff> {
    assert.equal(claim.lines.length, 1);
    const line = claim.lines[0];
    assert.equal(line.code, CROWN);
    assert.equal(claim.carrier, DELTA);
    const writeOff = line.fee_cents - line.allowed_cents;
    assert.ok(writeOff > 0, `posted write-off is ${writeOff}`);
    assert.notEqual(writeOff, line.fee_cents);
    const paid = Math.floor(line.allowed_cents / 2);
    const patientPortion = line.allowed_cents - paid;
    const posted = await asUser<unknown>(billing, `/api/claims/${claim.claim_id}/eob`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        office_id: officeId,
        method: 'check',
        lines: [
          {
            procedure_id: line.procedure_id,
            allowed_cents: line.allowed_cents,
            write_off_cents: writeOff,
            paid_cents: paid,
            patient_cents: patientPortion,
            open_cents: 0,
          },
        ],
      },
    });
    assert.equal(posted.status, 200, JSON.stringify(posted.body));
    return { writeOff, fee: line.fee_cents, carrier: claim.carrier, code: line.code };
  }

  test("Control+Space t w shows PPO write-offs by payer equal to the server read, and the test's own EOB write-off raised the Delta row and the total by exactly that amount against the read taken before it", async () => {
    await signInManager();
    const before = await liveReport();
    const posted = await postCrownWriteOff();
    const earlier = rowNamed(before, posted.carrier);
    const earlierWriteOff = cellNumber(before, earlier.cells, 'write_off');
    const earlierTotal = writeOffTotal(before);
    const cursor = await page.fetchCursor();
    await openWriteOffs();
    assert.deepEqual(await cardParams(cursor), {});
    const after = await liveReport();
    assert.deepEqual(after.filters, []);
    assert.equal(after.columns[0]?.key, 'payer');
    assert.equal(after.columns[0]?.label, 'Payer');
    const later = rowNamed(after, posted.carrier);
    assert.equal(cellNumber(after, later.cells, 'write_off') - earlierWriteOff, posted.writeOff);
    assert.equal(writeOffTotal(after) - earlierTotal, posted.writeOff);
    assert.equal(later.key, earlier.key);
    await assertCardEquals(after);
  });

  test('f g c regroups by code with group_by=code in the request and the same Write-off total as by payer', async () => {
    await signInManager();
    const byPayer = await liveReport();
    const byCode = await liveReport('?group_by=code');
    assert.notEqual(writeOffTotal(byPayer), 0);
    assert.equal(writeOffTotal(byCode), writeOffTotal(byPayer));
    assert.notDeepEqual(byCode.rows.map((row) => row.key), byPayer.rows.map((row) => row.key));
    assert.equal(byCode.filters[0]?.value, 'code');
    assert.equal(byCode.filters[0]?.label, 'By code');
    const cursor = await page.fetchCursor();
    await openWriteOffs();
    assert.deepEqual(await cardParams(cursor), {});
    const payerShown = await liveReport();
    assert.deepEqual(await rowKeys(), payerShown.rows.map((row) => row.key));
    assert.deepEqual(await rowKeys(), byPayer.rows.map((row) => row.key));
    const payerTotal = (await totalsShown())[columnIndex(payerShown, 'write_off')];
    assert.equal(payerTotal, shownTotals(payerShown)[columnIndex(payerShown, 'write_off')]);
    const regroup = await page.fetchCursor();
    await groupedBy('c');
    assert.deepEqual(await cardParams(regroup), { group_by: 'code' });
    const codeShown = await liveReport('?group_by=code');
    assert.equal(codeShown.columns[0]?.label, 'Code');
    assert.equal(writeOffTotal(codeShown), writeOffTotal(payerShown));
    assert.notEqual(writeOffTotal(codeShown), 0);
    assert.notDeepEqual(codeShown.rows.map((row) => row.key), payerShown.rows.map((row) => row.key));
    await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(codeShown.period?.from ?? '')} to ${shortDate(codeShown.period?.to ?? '')} · By code`);
    assert.deepEqual(await rowKeys(), codeShown.rows.map((row) => row.key));
    assert.deepEqual(await rowKeys(), byCode.rows.map((row) => row.key));
    assert.equal((await totalsShown())[columnIndex(codeShown, 'write_off')], payerTotal);
    await assertCardEquals(codeShown);
  });
});
