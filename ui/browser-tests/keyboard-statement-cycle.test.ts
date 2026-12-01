import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { ChartCommandResult, PatientPayload, ProcedureCodeCatalogPayload, RegisteredPatientPayload, ReportPayload } from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence } from './keyboard.ts';
import { ROOT_CANAL, dollars, ledgerKit } from './ledger.ts';
import { COUNT_PRINTS } from './print.ts';

const page = new Browser('prakari-keyboard-statement-cycle', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, shownDate, liveLedger, patientWithCompleted } = ledgerKit(page);

const OWED_CENTS = 48_000;
const DEPENDENT_OWES_CENTS = 12_000;
const STATEMENTS_PATH = '/api/reports/ar_aging?group_by=statements';
const SHOWN_ONCE = [['ar_aging', 'patient', 'success', null]];
const COLUMNS = ['Account', 'Patient owes', 'Oldest charge'];
const OWES_BASIS = 'open balance less insurance estimate and awaiting insurance';

type Account = { patientId: string; personId: string; name: string };

async function accountOwing(owedCents: number): Promise<Account> {
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const [uncharged] = (await liveLedger(patient.patient_id)).uncharged;
  assert.ok(uncharged && uncharged.fee_cents !== null);
  assert.ok(uncharged.fee_cents > owedCents, 'the charge is above what the account is left owing');
  const charged = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  const paid = await asUser<unknown>(frontDesk, `/api/patients/${patient.patient_id}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: uncharged.fee_cents - owedCents },
  });
  assert.equal(paid.status, 200, JSON.stringify(paid.body));
  assert.equal((await liveLedger(patient.patient_id)).patient_due_cents, owedCents);
  const named = await asUser<PatientPayload>(frontDesk, `/api/patients/${patient.patient_id}`);
  assert.equal(named.status, 200);
  return { patientId: patient.patient_id, personId: patient.person_id, name: named.body.display_name };
}

async function dependentOwing(guarantorPersonId: string, owedCents: number): Promise<string> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const officeId = (await liveBook(page)).office_id;
  const lastName = 'Dependent' + Array.from({ length: 8 }, () => String.fromCharCode(97 + Math.floor(Math.random() * 26))).join('');
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: { first_name: 'Dana', last_name: lastName, birth_date: '1984-03-09' },
      responsible_person_id: guarantorPersonId,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
  const code = catalog.body.codes.find((entry) => entry.code === ROOT_CANAL);
  assert.ok(code, `no ${ROOT_CANAL} in the demo`);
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
            service_date: await shownDate(),
            provider_id: DENTIST_ID,
            office_id: officeId,
            target: { numbering_system: 'universal', tooth: '19', surfaces: null, region_kind: null, region: null },
            plan_item_id: null,
            material: null,
            alloy: null,
          },
        },
      ],
    },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  const [uncharged] = (await liveLedger(registered.body.patient_id)).uncharged;
  assert.ok(uncharged && uncharged.fee_cents !== null && uncharged.fee_cents > owedCents);
  const charged = await asUser<unknown>(frontDesk, `/api/patients/${registered.body.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  const paid = await asUser<unknown>(frontDesk, `/api/patients/${registered.body.patient_id}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: uncharged.fee_cents - owedCents },
  });
  assert.equal(paid.status, 200, JSON.stringify(paid.body));
  return registered.body.patient_id;
}

async function auditRowsOf(patientId: string): Promise<unknown[]> {
  const audit = await asUser<ReportPayload>(await sessionFor(DEMO_USERS.owner), `/api/reports/patient_audit?patient_id=${patientId}`);
  assert.equal(audit.status, 200);
  return audit.body.rows.map((row) => [row.cells[2], row.cells[3], row.cells[7], row.cells[8]]).filter((cells) => cells[0] === 'ar_aging');
}

async function shownRows(): Promise<Array<{ key: string; cells: string[] }>> {
  return (
    await page.evalScript(
      'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => ({ key: row.getAttribute(\'data-key\'), cells: Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent) }))',
    )
  ).result as Array<{ key: string; cells: string[] }>;
}

async function highlightedKey(): Promise<string | null> {
  return page.locator('[data-testid="report-row"][data-highlighted="true"]').attribute('data-key');
}

async function chooseStatementsView(): Promise<void> {
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-subtitle')).toHaveText('Statements');
}

async function highlightRow(patientId: string): Promise<void> {
  const keys = (await shownRows()).map((row) => row.key);
  const wanted = keys.indexOf(patientId);
  assert.notEqual(wanted, -1, `no statement row for ${patientId} among ${keys.join(', ')}`);
  const from = keys.indexOf((await highlightedKey()) ?? '');
  for (let step = from; step < wanted; step += 1) await page.press('j');
  await expect(page.locator(`[data-testid="report-row"][data-key="${patientId}"]`)).toHaveAttribute('data-highlighted', 'true');
}

async function walkToStatement(account: Account, today: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('i');
  await expect(page.getByTestId('report-title')).toHaveText('AR aging');
  await chooseStatementsView();
  assert.deepEqual(
    await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(),
    COLUMNS,
  );
  await highlightRow(account.patientId);
  const row = (await shownRows()).find((shown) => shown.key === account.patientId);
  assert.deepEqual(row?.cells, [account.name, dollars(OWED_CENTS), shortDate(today)]);
  await page.press('o');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', account.patientId);
  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await page.evalScript(COUNT_PRINTS);
  await page.press('s');
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
  await expect(page.getByTestId('statement-due')).toHaveText(`Amount due now: ${dollars(OWED_CENTS)}`);
}

test('the statement cycle lists one row for a guarantor and a dependent owing 480.00 together and audits both patients, and the row opens the account whose statement prints Amount due now 480.00, for the office manager and for billing', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const account = await accountOwing(OWED_CENTS - DEPENDENT_OWES_CENTS);
  const dependentId = await dependentOwing(account.personId, DEPENDENT_OWES_CENTS);
  assert.equal((await liveLedger(account.patientId)).patient_due_cents, OWED_CENTS);
  const today = await shownDate();
  const read = await asUser<ReportPayload>(await sessionFor(DEMO_USERS.manager), STATEMENTS_PATH);
  assert.equal(read.status, 200, JSON.stringify(read.body));
  assert.deepEqual(read.body.columns.map((column) => [column.label, column.basis, column.phi]), [
    ['Account', null, true],
    ['Patient owes', OWES_BASIS, false],
    ['Oldest charge', null, false],
  ]);
  const listed = read.body.rows.find((row) => row.key === account.patientId);
  assert.deepEqual(listed?.cells, [account.name, OWED_CENTS, today]);
  assert.equal(listed?.patient_id, account.patientId);
  assert.equal(read.body.totals?.[1], read.body.rows.reduce((sum, row) => sum + Number(row.cells[1]), 0));
  for (const row of read.body.rows) {
    assert.ok(row.patient_id);
    assert.equal(Number(row.cells[1]), (await liveLedger(row.patient_id)).patient_due_cents);
  }

  assert.equal(read.body.rows.filter((row) => row.key === dependentId).length, 0);
  assert.deepEqual(await auditRowsOf(account.patientId), SHOWN_ONCE);
  assert.deepEqual(await auditRowsOf(dependentId), SHOWN_ONCE);
  assert.deepEqual((await asUser<ReportPayload>(await sessionFor(DEMO_USERS.billing), STATEMENTS_PATH)).body.rows, read.body.rows);

  await page.startKeyboardOnly();
  await walkToStatement(account, today);
  await page.endKeyboardOnly();

  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  await walkToStatement(account, today);
});
