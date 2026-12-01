import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  ChartCommandResult,
  FamilyStatementPayload,
  PatientPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { ROOT_CANAL, dollars, ledgerKit } from './ledger.ts';
import { COUNT_PRINTS } from './print.ts';

const page = new Browser('prakari-keyboard-family-statement-month-close', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, shownDate, liveLedger, patientWithCompleted } = ledgerKit(page);

type FamilySetup = {
  guarantor: { patientId: string; personId: string; chartId: string; name: string };
  childOne: { patientId: string; chartId: string; name: string };
  childTwo: { patientId: string; chartId: string; name: string };
  expectedDueCents: number;
};

async function registerChildAndCharge(
  guarantorPersonId: string,
  firstName: string,
  lastName: string,
  birthDate: string,
  tooth: string,
  today: string,
): Promise<{ patientId: string; chartId: string; name: string; feeCents: number }> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const officeId = (await liveBook(page)).office_id;
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: { first_name: firstName, last_name: lastName, birth_date: birthDate },
      responsible_person_id: guarantorPersonId,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
  const code = catalog.body.codes.find((entry) => entry.code === ROOT_CANAL);
  assert.ok(code, `no ${ROOT_CANAL} in demo catalog`);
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
            target: { numbering_system: 'universal', tooth, surfaces: null, region_kind: null, region: null },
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
  assert.ok(uncharged && uncharged.fee_cents !== null);
  const charged = await asUser<unknown>(frontDesk, `/api/patients/${registered.body.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  const patient = await asUser<PatientPayload>(frontDesk, `/api/patients/${registered.body.patient_id}`);
  assert.equal(patient.status, 200);
  return {
    patientId: registered.body.patient_id,
    chartId: registered.body.chart_id,
    name: patient.body.display_name,
    feeCents: uncharged.fee_cents,
  };
}

async function stageFamily(today: string): Promise<FamilySetup> {
  const adult = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const [uncharged] = (await liveLedger(adult.patient_id)).uncharged;
  assert.ok(uncharged && uncharged.fee_cents !== null);
  const adultCharged = await asUser<unknown>(frontDesk, `/api/patients/${adult.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [uncharged.procedure_id] },
  });
  assert.equal(adultCharged.status, 200, JSON.stringify(adultCharged.body));
  const paidCents = 25_000;
  const adultPaid = await asUser<unknown>(frontDesk, `/api/patients/${adult.patient_id}/receipts`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), tender: 'card', amount_cents: paidCents },
  });
  assert.equal(adultPaid.status, 200, JSON.stringify(adultPaid.body));
  const adultPatient = await asUser<PatientPayload>(frontDesk, `/api/patients/${adult.patient_id}`);
  assert.equal(adultPatient.status, 200);

  const suffix = Array.from({ length: 6 }, () => String.fromCharCode(97 + Math.floor(Math.random() * 26))).join('');
  const childOne = await registerChildAndCharge(adult.person_id, 'Leo', `Fam${suffix}`, '2016-05-12', '19', today);
  const childTwo = await registerChildAndCharge(adult.person_id, 'Sofia', `Fam${suffix}`, '2019-09-21', '14', today);

  assert.notEqual(adult.chart_id, childOne.chartId);
  assert.notEqual(adult.chart_id, childTwo.chartId);
  assert.notEqual(childOne.chartId, childTwo.chartId);

  const expectedDueCents = uncharged.fee_cents - paidCents + childOne.feeCents + childTwo.feeCents;
  const read = await asUser<FamilyStatementPayload>(frontDesk, `/api/patients/${childOne.patientId}/family-statement`);
  assert.equal(read.status, 200, JSON.stringify(read.body));
  assert.equal(read.body.total_patient_due_cents, expectedDueCents);
  assert.equal(read.body.members.length, 3);

  return {
    guarantor: {
      patientId: adult.patient_id,
      personId: adult.person_id,
      chartId: adult.chart_id,
      name: adultPatient.body.display_name,
    },
    childOne: { patientId: childOne.patientId, chartId: childOne.chartId, name: childOne.name },
    childTwo: { patientId: childTwo.patientId, chartId: childTwo.chartId, name: childTwo.name },
    expectedDueCents,
  };
}

async function shownReportRows(): Promise<Array<{ key: string; cells: string[] }>> {
  return (
    await page.evalScript(
      'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => ({ key: row.getAttribute(\'data-key\'), cells: Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent) }))',
    )
  ).result as Array<{ key: string; cells: string[] }>;
}

async function highlightReportRow(targetKey: string): Promise<void> {
  const keys = (await shownReportRows()).map((row) => row.key);
  const wanted = keys.indexOf(targetKey);
  assert.notEqual(wanted, -1, `no report row ${targetKey} among ${keys.join(', ')}`);
  const currentKey = await page.locator('[data-testid="report-row"][data-highlighted="true"]').attribute('data-key');
  const from = keys.indexOf(currentKey ?? '');
  for (let step = from; step < wanted; step += 1) await page.press('j');
  for (let step = from; step > wanted; step -= 1) await page.press('k');
  await expect(page.locator(`[data-testid="report-row"][data-key="${targetKey}"]`)).toHaveAttribute('data-highlighted', 'true');
}

async function closeBooksThroughToday(today: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await expect(page.getByTestId('menu-row-continue')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), today);
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-post')).toBeVisible();
  await page.press('Enter');

  const blocked = page.getByTestId('menu-row-override');
  const toast = page.getByTestId('registration-toast');
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    if ((await blocked.count()) > 0) break;
    if ((await toast.count()) > 0) {
      const text = await toast.text();
      if (text.includes('Closed the books through')) return;
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  await expect(blocked).toBeVisible();
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for closing with these outstanding');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Month-end close reconciliation verified');
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-post')).toBeVisible();
  await page.press('Enter');
  await expect(toast).toContainText(`Closed the books through ${shortDate(today)}`);
}

test('W1-03 and W21-06: family guarantor statement prints one combined statement for adult and two children via m f, and d m reconciles insurance AR to ar_aging and produces closed-period statements', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const today = await shownDate();
  const monthStart = `${today.slice(0, 8)}01`;
  const family = await stageFamily(today);

  await page.startKeyboardOnly();

  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), family.childOne.name);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.ledger')).toBeVisible();
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toBeVisible();

  await page.evalScript(COUNT_PRINTS);
  await pressSequence(page, ['Control+Space', 'm', 'f']);
  await expect(page.getByTestId('statement-title')).toHaveText('Family statement');
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
  await expect(page.getByTestId('statement-for')).toHaveText(`For ${family.guarantor.name}`);
  await expect(page.getByTestId('statement-date')).toHaveText(`Statement date ${shortDate(today)}`);
  await expect(page.getByTestId('statement-member')).toHaveCount(3);
  const memberNames = await page.locator('[data-testid="statement-member"] [data-field="patient"]').allTextContents();
  assert.deepEqual(memberNames, [family.guarantor.name, family.childOne.name, family.childTwo.name]);
  await expect(page.getByTestId('statement-due')).toHaveText(`Amount due now: ${dollars(family.expectedDueCents)}`);

  await page.press('s');
  await expect(page.getByTestId('statement-title')).toHaveText('Statement');
  assert.equal((await page.evalScript('globalThis.__printed')).result, 2);

  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);

  const managerSession = await sessionFor(DEMO_USERS.manager);
  const agingRead = await asUser<ReportPayload>(managerSession, '/api/reports/ar_aging');
  assert.equal(agingRead.status, 200);
  const agingInsuranceCents = Number(agingRead.body.totals?.[2]);

  await pressSequence(page, ['Control+Space', 'd', 'm']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Month close');

  const summaryRows = await shownReportRows();
  assert.deepEqual(
    summaryRows.map((row) => row.key),
    ['period_status', 'claims_submitted', 'claims_paid', 'claims_denied', 'claims_outstanding', 'insurance_ar'],
  );
  const insuranceArRow = summaryRows.find((row) => row.key === 'insurance_ar');
  assert.equal(insuranceArRow?.cells[2], dollars(agingInsuranceCents));

  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press('s');
  await expect(page.getByTestId('report-empty')).toBeVisible();
  await expect(page.getByTestId('report-definitions')).toContainText('Period not closed');

  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await closeBooksThroughToday(today);

  await pressSequence(page, ['Control+Space', 'd', 'm']);
  await expect(page.getByTestId('report-title')).toHaveText('Month close');
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Period');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('From');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), monthStart);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('To');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), today);
  await page.press('Enter');

  await expect(page.locator('[data-testid="report-row"][data-key="period_status"]')).toContainText(`Closed through ${today}`);

  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press('s');
  await expect(page.getByTestId('report-subtitle')).toContainText('Statements for closed month');

  await highlightReportRow(family.guarantor.patientId);
  const guarantorRow = (await shownReportRows()).find((row) => row.key === family.guarantor.patientId);
  assert.deepEqual(guarantorRow?.cells, [family.guarantor.name, dollars(family.expectedDueCents), shortDate(today)]);

  const cursor = await page.fetchCursor();
  await page.press('o');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-patient.ledger')).toBeVisible();
  await page.press('l');
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await page.evalScript(COUNT_PRINTS);
  await page.press('f');
  await expect(page.getByTestId('statement-title')).toHaveText('Family statement');
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
  await expect(page.getByTestId('statement-date')).toHaveText(`Statement date ${shortDate(today)}`);
  await expect(page.getByTestId('statement-due')).toHaveText(`Amount due now: ${dollars(family.expectedDueCents)}`);

  const statementCalls = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.url.includes(`/api/patients/${family.guarantor.patientId}/family-statement`))
    .map((entry) => entry.url);
  assert.ok(
    statementCalls.some((url) => url.includes(`through=${today}`)),
    `expected closed-period statement request with through=${today}, got ${statementCalls.join(', ')}`,
  );
});
