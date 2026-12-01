import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { after, beforeEach, describe } from 'node:test';
import type { AddCoverageRequest, AppointmentPayload, BookedAppointmentPayload, ChartCommandResult, ChartSummaryPayload, CoverageAddedPayload, DayBookPayload, InsurancePlanPayload, OfficePayload, OfficeProviderPayload, PatientClaimsPayload, ProcedureCodeCatalogPayload, RegisteredPatientPayload, RegisterPatientRequest, ReportCellPayload, ReportColumnKindPayload, ReportPayload, SubmitClaimRequest, ProcedureCodeSummaryPayload, StaffPayload } from '../src/lib/api/types.ts';
import { dueDay } from '../src/lib/chart/labCase.ts';
import { reportTable } from '../src/lib/menu/reports.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { undoWrites, waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { delay, DENTIST_ID, officeLocal, openDayBook, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { EMERGENCY_TYPE_ID } from './emergency.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-worklists', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-reports-unbilled', () => {
  const test = bindKeyboardTests(page);

  const BUILDUP = 'DEMO-BLD';

  const SEEDED_CHART = 'C-1025';

  const SEEDED_PATIENT = 'Ashby-Lund, Cedric';

  const OVERRIDE_REASON = 'Payer confirmed late filing by phone';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const MEMBER_ID = 'MB-7710442';

  const LABELS = ['Patient', 'Service date', 'Code', 'Fee', 'Carrier', 'Plan', 'Days old', 'Filing limit', 'Days left'];

  const WHOLE_MOUTH = { numbering_system: null, tooth: null, surfaces: null, region_kind: 'whole_mouth', region: null };

  type Json<T> = { status: number; body: T };

  type AgedProcedure = { patientId: string; first: string; last: string; procedureId: string };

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

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function agedProcedure(): Promise<AgedProcedure> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const officeId = (await liveBook(page)).office_id;
    const today = await shownDate();
    const first = letters(7);
    const last = letters(8);
    const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        home_office_id: officeId,
        person: { first_name: first, last_name: last, birth_date: '1984-03-09', mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201, JSON.stringify(registered.body));
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
    assert.ok(plan, 'no Delta PPO plan in the demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: MEMBER_ID,
      group_number: null,
      ordinal: 'primary',
      effective_from: shiftDate(today, -227),
    };
    const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
      method: 'POST',
      body: coverage,
    });
    assert.equal(added.status, 200, JSON.stringify(added.body));
    const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
    const buildup = catalog.body.codes.find((entry) => entry.code === BUILDUP);
    assert.ok(buildup, `no ${BUILDUP} in the demo`);
    const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'record_completed_procedure',
            input: {
              chart_id: registered.body.chart_id,
              procedure_code_id: buildup.id,
              service_date: shiftDate(today, -197),
              provider_id: DENTIST_ID,
              office_id: officeId,
              target: WHOLE_MOUTH,
              plan_item_id: null,
              material: null,
              alloy: null,
            },
          },
        ],
      },
    });
    assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
    const billing = await sessionFor(DEMO_USERS.billing);
    const claims = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
    assert.equal(claims.status, 200, JSON.stringify(claims.body));
    const procedure = claims.body.unclaimed.flatMap((day) => day.procedures).find((entry) => entry.code === BUILDUP);
    assert.ok(procedure, 'the recorded buildup is not unclaimed');
    return { patientId: registered.body.patient_id, first, last, procedureId: procedure.procedure_id };
  }

  async function seededBuildupId(): Promise<string> {
    const billing = await sessionFor(DEMO_USERS.billing);
    const people = await asUser<Array<{ patient_id: string; chart_number: string | null }>>(billing, `/api/people?q=${SEEDED_CHART}`);
    assert.equal(people.status, 200, JSON.stringify(people.body));
    const seeded = people.body.find((person) => person.chart_number === SEEDED_CHART);
    assert.ok(seeded, `no ${SEEDED_CHART} in the demo`);
    const claims = await asUser<PatientClaimsPayload>(billing, `/api/patients/${seeded.patient_id}/claims`);
    assert.equal(claims.status, 200, JSON.stringify(claims.body));
    const procedure = claims.body.unclaimed.flatMap((day) => day.procedures).find((entry) => entry.code === BUILDUP);
    assert.ok(procedure, `no unclaimed ${BUILDUP} on ${SEEDED_CHART}`);
    return procedure.procedure_id;
  }

  async function submitWithOverride(patient: AgedProcedure): Promise<void> {
    const billing = await sessionFor(DEMO_USERS.billing);
    const before = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patient.patientId}/claims`);
    assert.equal(before.status, 200, JSON.stringify(before.body));
    const coverage = before.body.coverages[0];
    assert.ok(coverage);
    const created = await asUser<{ claim_id: string }>(billing, `/api/patients/${patient.patientId}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        coverage_id: coverage.coverage_id,
        procedure_ids: [patient.procedureId],
      },
    });
    assert.equal(created.status, 200, JSON.stringify(created.body));
    const body: SubmitClaimRequest = { idempotency_key: crypto.randomUUID(), override_reason: OVERRIDE_REASON };
    const submitted = await asUser<PatientClaimsPayload>(billing, `/api/claims/${created.body.claim_id}/submit`, {
      method: 'POST',
      body,
    });
    assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
    const stored = await asUser<PatientClaimsPayload>(billing, `/api/patients/${patient.patientId}/claims`);
    assert.equal(stored.status, 200);
    const claim = stored.body.claims.find((entry) => entry.claim_id === created.body.claim_id);
    assert.equal(claim?.status, 'submitted');
    assert.equal(claim?.lines.some((line) => line.procedure_id === patient.procedureId), true);
  }

  async function shownRows(): Promise<string[][]> {
    const shown = await page.evalScript('Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent))');
    return shown.result as string[][];
  }

  function cell(procedureId: string, column: string) {
    return page.locator(`[data-testid="report-row"][data-key="${procedureId}"] [data-column="${column}"]`);
  }

  async function openAgedUnbilled(): Promise<ReportPayload> {
    await pressSequence(page, ['Control+Space', 'g', 'w', 'b']);
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'aged_unbilled');
    await expect(page.getByTestId('report-title')).toHaveText('Aged unbilled');
    const live = await pageJson(page, '/api/reports/aged_unbilled');
    assert.equal(live.status, 200, JSON.stringify(live.body));
    const report = live.body as ReportPayload;
    assert.equal(report.name, 'aged_unbilled');
    assert.equal(report.title, 'Aged unbilled');
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), LABELS);
    assert.deepEqual(await shownRows(), reportTable(report).rows.map((row) => row.cells));
    assert.equal(report.totals?.[0], null);
    assert.deepEqual(await page.locator('[data-testid="report-totals"] td').allTextContents(), reportTable(report).totals);
    return report;
  }

  test('Control+Space g w b lists a procedure 197 days old with Days old 197, Filing limit 90 and Days left -107', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const aged = await agedProcedure();
    await openDayBook(page, DEMO_USERS.billing);
    await page.startKeyboardOnly();
    const report = await openAgedUnbilled();
    const row = report.rows.find((entry) => entry.key === aged.procedureId);
    assert.ok(row);
    assert.equal(row.cells[0], `${aged.last}, ${aged.first}`);
    assert.equal(row.cells[6], 197);
    assert.equal(row.cells[7], 90);
    assert.equal(row.cells[8], -107);
    await expect(cell(aged.procedureId, 'patient')).toHaveText(`${aged.last}, ${aged.first}`);
    await expect(cell(aged.procedureId, 'days_old')).toHaveText('197');
    await expect(cell(aged.procedureId, 'limit')).toHaveText('90');
    await expect(cell(aged.procedureId, 'days_left')).toHaveText('-107');
  });

  test('after the claim for that procedure is submitted with an override reason the worklist no longer lists it', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    const aged = await agedProcedure();
    const seededId = await seededBuildupId();
    await submitWithOverride(aged);
    await openDayBook(page, DEMO_USERS.billing);
    await page.startKeyboardOnly();
    const report = await openAgedUnbilled();
    assert.equal(report.rows.some((entry) => entry.key === aged.procedureId), false);
    await expect(page.locator(`[data-testid="report-row"][data-key="${aged.procedureId}"]`)).toHaveCount(0);
    const seeded = report.rows.find((entry) => entry.key === seededId);
    assert.ok(seeded);
    assert.equal(seeded.cells[0], SEEDED_PATIENT);
    assert.equal(seeded.cells[6], 197);
    assert.equal(seeded.cells[7], 90);
    assert.equal(seeded.cells[8], -107);
    await expect(cell(seededId, 'patient')).toHaveText(SEEDED_PATIENT);
    await expect(cell(seededId, 'days_old')).toHaveText('197');
    await expect(cell(seededId, 'limit')).toHaveText('90');
    await expect(cell(seededId, 'days_left')).toHaveText('-107');
  });
});

describe('keyboard-reports-unscheduled', () => {
  const test = bindKeyboardTests(page);

  const REPORT = '/api/reports/unscheduled_treatment';

  const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';

  const CROWN = 'DEMO-CRN';

  const ADULT_BIRTH = '1984-07-19';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const NO_VALUE = '—';

  const LABELS = ['Patient', 'Unscheduled value', 'Date accepted', 'Days since acceptance', 'Items', 'Follow-up owner'];

  const BASES = ['accepted unscheduled plan item fees'];

  type Json<T> = { status: number; body: T };

  type AddedPlanItem = {
    patientId: string;
    chartId: string;
    planItemId: string;
    feeCents: number;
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

  function expectedTotals(report: ReportPayload): string[] {
    assert.ok(report.totals !== null);
    return ['Total', ...report.totals.slice(1).map((cell, index) => shownCell(report.columns[index + 1]?.kind ?? 'text', cell))];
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
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`);
  }

  function readParams(url: string): Record<string, string> {
    return Object.fromEntries(new URL(url, 'http://local').searchParams);
  }

  function isUnscheduledGet(entry: FetchEntry): boolean {
    if (entry.method !== 'GET' || !entry.done) return false;
    return new URL(entry.url, 'http://local').pathname.endsWith(REPORT);
  }

  async function waitForReportRead(cursor: number): Promise<Record<string, string>> {
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const found = (await page.fetchLog()).slice(cursor).find(isUnscheduledGet);
      if (found) {
        assert.equal(found.status, 200);
        return readParams(found.url);
      }
      await delay(50);
    }
    throw new Error('the card never read the unscheduled treatment report');
  }

  async function assertCardEquals(report: ReportPayload): Promise<void> {
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('report-title')).toHaveText('Unscheduled treatment');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'unscheduled_treatment');
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(),
      LABELS,
    );
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(),
      BASES,
    );
    assert.deepEqual(await rowKeys(), report.rows.map((row) => row.key));
    assert.deepEqual(await shownRows(), report.rows.map((row) => shownRow(report, row.cells)));
    assert.deepEqual(await totalsShown(), expectedTotals(report));
  }

  async function createAcceptedPatient(officeId: string, providerId: string): Promise<AddedPlanItem> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        home_office_id: officeId,
        person: { first_name: letters(7), last_name: letters(8), birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201, JSON.stringify(registered.body));

    const setProvider = await asUser(frontDesk, `/api/patients/${encodeURIComponent(registered.body.patient_id)}/provider-of-record`, {
      method: 'POST',
      body: { idempotency_key: randomUUID(), provider_id: providerId },
    });
    assert.equal(setProvider.status, 200, JSON.stringify(setProvider.body));

    const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(
      clinician,
      `/api/charts/${encodeURIComponent(registered.body.chart_id)}/procedure-codes`,
    );
    const crown = catalog.body.codes.find((entry) => entry.code === CROWN);
    assert.ok(crown, `no ${CROWN} in the demo`);

    const planned = await asUser<ChartCommandResult>(clinician, `/api/charts/${encodeURIComponent(registered.body.chart_id)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        commands: [
          {
            command: 'plan_items',
            items: [
              {
                procedure_code_id: crown.id,
                phase: 1,
                target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
                material: null,
                alloy: null,
              },
            ],
          },
        ],
      },
    });
    assert.equal(planned.status, 200, JSON.stringify(planned.body));

    const summary = await asUser<ChartSummaryPayload>(clinician, `/api/charts/${encodeURIComponent(registered.body.chart_id)}/summary`);
    assert.equal(summary.status, 200, JSON.stringify(summary.body));
    const item = summary.body.plan?.items[0];
    assert.ok(item, 'expected a planned crown item');
    assert.ok(item.fee_cents !== null && item.fee_cents > 0, `expected positive fee, got ${item.fee_cents}`);

    const accepted = await asUser<ChartCommandResult>(clinician, `/api/charts/${encodeURIComponent(registered.body.chart_id)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        commands: [{ command: 'accept_plan_item', plan_item_id: item.plan_item_id }],
      },
    });
    assert.equal(accepted.status, 200, JSON.stringify(accepted.body));

    return {
      patientId: registered.body.patient_id,
      chartId: registered.body.chart_id,
      planItemId: item.plan_item_id,
      feeCents: item.fee_cents,
    };
  }

  async function cleanupAcceptedPatient(added: AddedPlanItem | null): Promise<void> {
    if (added === null) return;
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const declined = await asUser<ChartCommandResult>(clinician, `/api/charts/${encodeURIComponent(added.chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        commands: [{ command: 'decline_plan_item', plan_item_id: added.planItemId, reason: 'test cleanup', follow_up_on: null }],
      },
    });
    assert.equal(declined.status, 200, JSON.stringify(declined.body));
  }

  test('manager opens Unscheduled treatment via Control+Space t s and g w s, matches server rows and totals, filters by provider and patient with f p, f a, f x, and opens a patient with o', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const officesResponse = await pageJson(page, '/api/offices');
    assert.equal(officesResponse.ok, true);
    const officeId = (officesResponse.body as OfficePayload[])[0]?.id ?? '';
    assert.notEqual(officeId, '');

    const providersResponse = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(officeId)}`);
    assert.equal(providersResponse.ok, true);
    const providers = providersResponse.body as OfficeProviderPayload[];
    const dentistIndex = providers.findIndex((entry) => entry.provider_role === 'dentist');
    const hygienistIndex = providers.findIndex((entry) => entry.provider_role === 'hygienist');
    assert.ok(dentistIndex >= 0 && dentistIndex < 9);
    assert.ok(hygienistIndex >= 0 && hygienistIndex < 9);
    const dentist = providers[dentistIndex] as OfficeProviderPayload;
    const hygienist = providers[hygienistIndex] as OfficeProviderPayload;

    const baseline = await liveReport();
    assert.equal(baseline.rows.length, 1);
    const odetteRow = baseline.rows[0];
    assert.ok(odetteRow !== undefined && odetteRow.patient_id !== null);
    const odetteId = odetteRow.patient_id;

    let added: AddedPlanItem | null = null;
    try {
      added = await createAcceptedPatient(officeId, dentist.id);

      const all = await liveReport();
      assert.equal(all.rows.length, 2);
      assert.equal(all.rows[0]?.patient_id, added.patientId);
      assert.equal(all.rows[1]?.patient_id, odetteId);
      assert.equal(Number(all.totals?.[1]), added.feeCents + Number(odetteRow.cells[1]));
      assert.equal(Number(all.totals?.[4]), 2);

      const byDentist = await liveReport(`?provider_id=${encodeURIComponent(dentist.id)}`);
      assert.equal(byDentist.rows.length, 1);
      assert.equal(byDentist.rows[0]?.patient_id, added.patientId);

      const byHygienist = await liveReport(`?provider_id=${encodeURIComponent(hygienist.id)}`);
      assert.equal(byHygienist.rows.length, 0);

      const byOdette = await liveReport(`?patient_id=${encodeURIComponent(odetteId)}`);
      assert.equal(byOdette.rows.length, 1);
      assert.equal(byOdette.rows[0]?.patient_id, odetteId);

      await page.startKeyboardOnly();

      const openCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 't']);
      await expect(page.getByTestId('menu-title')).toHaveText('Reports');
      await expect(page.getByTestId('menu-row-unscheduled_treatment')).toContainText('Unscheduled treatment');
      await expect(page.getByTestId('menu-row-unscheduled_treatment')).toContainText('s');
      await page.press('s');
      await expect(page.getByTestId('report-card')).toBeVisible();
      assert.deepEqual(await waitForReportRead(openCursor), {});
      await assertCardEquals(all);

      const dentistCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('p');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press(String(dentistIndex + 1));
      await expect(page.getByTestId('menu-title')).toHaveCount(0);
      assert.deepEqual(await waitForReportRead(dentistCursor), { provider_id: dentist.id });
      await expect(page.getByTestId('report-subtitle')).toContainText(dentist.name);
      await assertCardEquals(byDentist);

      const hygienistCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('p');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press(String(hygienistIndex + 1));
      await expect(page.getByTestId('menu-title')).toHaveCount(0);
      assert.deepEqual(await waitForReportRead(hygienistCursor), { provider_id: hygienist.id });
      await expect(page.getByTestId('report-subtitle')).toContainText(hygienist.name);
      await assertCardEquals(byHygienist);

      const removeProviderCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('x');
      await expect(page.getByTestId('menu-title')).toHaveCount(0);
      assert.deepEqual(await waitForReportRead(removeProviderCursor), {});
      await assertCardEquals(all);

      await page.press('j');
      await page.press('o');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', odetteId);
      await expect(page.getByTestId('current-patient-name')).toHaveText('Odette Brandvold');

      const worklistCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'g', 'w']);
      await expect(page.getByTestId('menu-title')).toHaveText('Reports');
      await expect(page.getByTestId('menu-row-unscheduled_treatment')).toContainText('Unscheduled treatment');
      await expect(page.getByTestId('menu-row-unscheduled_treatment')).toContainText('s');
      await page.press('s');
      await expect(page.getByTestId('report-card')).toBeVisible();
      assert.deepEqual(await waitForReportRead(worklistCursor), {});
      await assertCardEquals(all);

      const patientCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('a');
      await expect(page.getByTestId('menu-title')).toHaveCount(0);
      assert.deepEqual(await waitForReportRead(patientCursor), { patient_id: odetteId });
      await expect(page.getByTestId('report-subtitle')).toContainText('Brandvold, Odette');
      await assertCardEquals(byOdette);

      const removePatientCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('x');
      await expect(page.getByTestId('menu-title')).toHaveCount(0);
      assert.deepEqual(await waitForReportRead(removePatientCursor), {});
      await assertCardEquals(all);

      await page.press('Escape');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
    } finally {
      await cleanupAcceptedPatient(added);
    }

    const afterCleanup = await liveReport();
    assert.deepEqual(afterCleanup.rows, baseline.rows);
    assert.deepEqual(afterCleanup.totals, baseline.totals);
  });

  async function ownerSetBy(patientId: string, userId: string | null): Promise<void> {
    const set = await pageJson(page, `/api/patients/${encodeURIComponent(patientId)}/treatment-follow-up-owner`, {
      method: 'POST',
      body: { idempotency_key: randomUUID(), user_id: userId },
    });
    assert.equal(set.status, 200, JSON.stringify(set.body));
  }

  async function expectFilteredCard(cursor: number, params: Record<string, string>): Promise<void> {
    assert.deepEqual(await waitForReportRead(cursor), params);
    await assertCardEquals(await liveReport(`?${new URLSearchParams(params).toString()}`));
  }

  async function pressFilter(key: string, title: string): Promise<number> {
    const cursor = await page.fetchCursor();
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Filter');
    await page.press(key);
    await expect(page.getByTestId('menu-title')).toHaveText(title);
    return cursor;
  }

  test('f o, f c and f d narrow Unscheduled treatment and p w assigns the owner shown', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const officeId = ((await pageJson(page, '/api/offices')).body as OfficePayload[])[0]?.id ?? '';
    assert.notEqual(officeId, '');
    const providers = (await pageJson(page, `/api/providers?office_id=${encodeURIComponent(officeId)}`)).body as OfficeProviderPayload[];
    const staff = (await pageJson(page, '/api/staff')).body as StaffPayload[];
    const clinicianName = 'Dr. Naomi Abernathy';
    const owner = staff[0];
    assert.ok(owner !== undefined && owner.name !== clinicianName);
    const crown = ((await pageJson(page, '/api/report-procedure-codes')).body as ProcedureCodeSummaryPayload[]).find((entry) => entry.code === CROWN);
    assert.ok(crown, `no ${CROWN} offered to the Procedure filter`);

    const baseline = await liveReport();
    const odetteId = baseline.rows[0]?.patient_id;
    assert.ok(baseline.rows.length === 1 && odetteId !== null && odetteId !== undefined);

    let added: AddedPlanItem | null = null;
    try {
      added = await createAcceptedPatient(officeId, providers[0]?.id ?? '');
      const all = await liveReport();
      assert.deepEqual(all.rows.map((row) => [row.patient_id, row.cells[5]]), [[added.patientId, clinicianName], [odetteId, clinicianName]]);

      await page.startKeyboardOnly();
      await pressSequence(page, ['Control+Space', 't', 's']);
      await expect(page.getByTestId('report-card')).toBeVisible();
      await assertCardEquals(all);
      await page.press('o');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', added.patientId);
      const patientName = (await page.locator('[data-testid="current-patient-name"]').allTextContents())[0] ?? '';

      const postCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'p', 'w']);
      await expect(page.getByTestId('menu-title')).toHaveText('Follow-up owner');
      assert.deepEqual(await page.locator('[data-testid^="menu-row-"] .label').allTextContents(), [...staff.map((member) => member.name), 'None']);
      await page.press('1');
      await confirmWithY(page, 'Set follow-up owner', `Set ${owner.name} as treatment follow-up owner for ${patientName}?`);
      await expect(page.getByTestId('registration-toast')).toHaveText(`Set ${owner.name} as treatment follow-up owner for ${patientName}.`);
      const posted = (await page.fetchLog()).slice(postCursor).filter((entry) => entry.method === 'POST' && entry.url.endsWith('/treatment-follow-up-owner'));
      assert.equal(posted.length, 1);

      const assigned = await liveReport();
      assert.deepEqual(assigned.rows.map((row) => row.cells[5]), [owner.name, clinicianName]);
      await pressSequence(page, ['Control+Space', 't', 's']);
      await expect(page.getByTestId('report-card')).toBeVisible();
      await assertCardEquals(assigned);
      assert.equal((await shownRows())[0]?.[5], owner.name);

      let cursor = await pressFilter('o', 'Owner');
      assert.deepEqual(await page.locator('[data-testid^="menu-row-"] .label').allTextContents(), staff.map((member) => member.name));
      await page.press('1');
      await expectFilteredCard(cursor, { user_id: owner.id });
      await expect(page.getByTestId('report-subtitle')).toContainText(owner.name);
      assert.deepEqual(await rowKeys(), [added.patientId]);

      cursor = await pressFilter('c', 'Procedure');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), CROWN);
      await page.press('Enter');
      await expectFilteredCard(cursor, { user_id: owner.id, procedure_code_id: crown.id });
      await expect(page.getByTestId('report-subtitle')).toContainText(CROWN);

      cursor = await page.fetchCursor();
      await page.press('f');
      await page.press('x');
      await expect(page.getByTestId('menu-title')).toHaveText('Remove');
      await page.press('o');
      await expectFilteredCard(cursor, { procedure_code_id: crown.id });
      assert.deepEqual(await rowKeys(), [added.patientId]);

      cursor = await page.fetchCursor();
      await page.press('f');
      await page.press('x');
      await expectFilteredCard(cursor, {});
      assert.deepEqual(await rowKeys(), [added.patientId, odetteId]);

      cursor = await pressFilter('d', 'Days since acceptance, at least');
      await typeIntoFocused(page, page.getByTestId('menu-filter'), '1');
      await page.press('Enter');
      await expectFilteredCard(cursor, { min_days: '1' });
      await expect(page.getByTestId('report-subtitle')).toContainText('1 or more days');
      assert.deepEqual(await rowKeys(), [odetteId]);

      cursor = await page.fetchCursor();
      await page.press('f');
      await page.press('x');
      await expectFilteredCard(cursor, {});

      await page.press('Escape');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await pressSequence(page, ['Control+Space', 'p', 'w']);
      await expect(page.getByTestId('menu-title')).toHaveText('Follow-up owner');
      await page.press('n');
      await confirmWithY(page, 'Set follow-up owner', `Clear the treatment follow-up owner for ${patientName}?`);
      await expect(page.getByTestId('registration-toast')).toHaveText(`Cleared the treatment follow-up owner for ${patientName}.`);
      assert.deepEqual((await liveReport()).rows.map((row) => row.cells[5]), [clinicianName, clinicianName]);
    } finally {
      if (added !== null) await ownerSetBy(added.patientId, null);
      await cleanupAcceptedPatient(added);
    }
    assert.deepEqual((await liveReport()).rows, baseline.rows);
  });
});

describe('keyboard-reports-predeterminations', () => {
  const test = bindKeyboardTests(page);

  const REPORT = '/api/reports/predeterminations';

  const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';

  const COLUMN_KEYS = ['patient', 'payer', 'plan', 'sent', 'days_outstanding', 'turnaround', 'amount', 'status'];

  const COLUMN_LABELS = ['Patient', 'Payer', 'Plan', 'Sent', 'Days outstanding', 'Turnaround', 'Amount', 'Status'];

  const COLUMN_BASES = ['submitted predetermination fees'];

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    );
  }

  async function rowKeys(): Promise<string[]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`);
  }

  async function highlightedKeys(): Promise<string[]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"][data-highlighted="true"]')).map((row) => row.getAttribute('data-key'))`,
    );
  }

  async function totalsShown(): Promise<string[]> {
    return page.locator('[data-testid="report-totals"] td').allTextContents();
  }

  async function definitionsShown(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-definitions"]')).flatMap((list) => {
      const terms = Array.from(list.querySelectorAll('dt')).map((term) => term.textContent);
      const texts = Array.from(list.querySelectorAll('dd')).map((text) => text.textContent);
      return terms.map((term, index) => [term, texts[index]]);
    })`);
  }

  function isPredeterminationsGet(entry: FetchEntry): boolean {
    if (entry.method !== 'GET' || !entry.done) return false;
    return new URL(entry.url, 'http://local').pathname.endsWith(REPORT);
  }

  async function waitForReportRead(cursor: number): Promise<void> {
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const found = (await page.fetchLog()).slice(cursor).find(isPredeterminationsGet);
      if (found) {
        assert.equal(found.status, 200);
        return;
      }
      await delay(50);
    }
    throw new Error('the card never read the predeterminations report');
  }

  async function liveReport(): Promise<ReportPayload> {
    const response = await pageJson(page, REPORT);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function assertCardMatches(report: ReportPayload): Promise<void> {
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Predeterminations');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'predeterminations');
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
    assert.deepEqual(
      await read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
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
    const table = reportTable(report);
    assert.deepEqual(await rowKeys(), report.rows.map((row) => row.key));
    assert.deepEqual(await shownRows(), table.rows.map((row) => row.cells));
    assert.deepEqual(await totalsShown(), table.totals);
    assert.deepEqual(
      await definitionsShown(),
      report.definitions.map((definition) => [definition.term, definition.text]),
    );
  }

  test('W7-06: treatment coordinator opens Predeterminations via Control+Space g w q and t q, verifies overdue and pending rows match GET /api/reports/predeterminations, and presses o then Enter to open the overdue patient chart and plan', async () => {
    await openDayBook(page, DEMO_USERS.treatmentCoordinator);
    const today = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(today);
    await page.startKeyboardOnly();

    const live = await liveReport();
    assert.equal(live.name, 'predeterminations');
    assert.equal(live.title, 'Predeterminations');
    assert.equal(live.period, null);
    assert.equal(live.rows.length, 2);
    const overdue = live.rows[0];
    const pending = live.rows[1];
    assert.ok(overdue !== undefined && overdue.patient_id !== null);
    assert.ok(pending !== undefined && pending.patient_id !== null);
    assert.equal(overdue.cells[0], 'Reardon, Colm');
    assert.equal(overdue.cells[1], 'Delta');
    assert.equal(overdue.cells[2], 'PPO');
    assert.equal(overdue.cells[4], 20);
    assert.equal(overdue.cells[5], 14);
    assert.equal(overdue.cells[6], 145_000);
    assert.equal(overdue.cells[7], 'Past turnaround');
    assert.equal(pending.cells[0], 'Whitcomb, Imani');
    assert.equal(pending.cells[1], 'Delta');
    assert.equal(pending.cells[2], 'PPO');
    assert.equal(pending.cells[4], 5);
    assert.equal(pending.cells[5], 14);
    assert.equal(pending.cells[6], 73_250);
    assert.equal(pending.cells[7], 'Pending');
    assert.deepEqual(live.totals, [null, null, null, null, null, null, 218_250, null]);

    const worklistCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'g', 'w']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-predeterminations')).toContainText('Predeterminations');
    await expect(page.getByTestId('menu-row-predeterminations')).toContainText('q');
    await page.press('q');
    await waitForReportRead(worklistCursor);
    await assertCardMatches(live);
    assert.deepEqual(await highlightedKeys(), [overdue.key]);
    assert.deepEqual(await totalsShown(), ['Total', '—', '—', '—', '—', '—', '$2182.50', '—']);

    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);

    const reportsCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-predeterminations')).toContainText('Predeterminations');
    await expect(page.getByTestId('menu-row-predeterminations')).toContainText('q');
    await page.press('q');
    await waitForReportRead(reportsCursor);
    await assertCardMatches(live);
    assert.deepEqual(await highlightedKeys(), [overdue.key]);

    await page.press('o');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', overdue.patient_id);
    await expect(page.getByTestId('current-patient-name')).toHaveText('Colm Reardon');
    await expect(page.locator('[data-testid="command-menu"] .row.hi')).toHaveAttribute(
      'data-testid',
      'menu-row-patient.chart',
    );

    await page.press('Enter');
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await expect(page.getByTestId('chart-patient')).toHaveText('Colm Reardon');
    await expect(page.getByTestId('plan-card')).toBeVisible();
    const sentOn = String(overdue.cells[3]);
    await expect(page.getByTestId('plan-predet-request')).toHaveText(
      `Awaiting predetermination · Delta PPO · $1450.00 · Sent ${dueDay(sentOn, today)} · 20 days`,
    );
  });

  test('billing opens Predeterminations via Control+Space g w q, jumps to the pending patient with j and o, and hygienist without claim.view is not offered Predeterminations', async () => {
    await openDayBook(page, DEMO_USERS.billing);
    await page.startKeyboardOnly();

    const live = await liveReport();
    const pending = live.rows[1];
    assert.ok(pending !== undefined && pending.patient_id !== null);

    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'g', 'w', 'q']);
    await waitForReportRead(cursor);
    await assertCardMatches(live);

    await page.press('j');
    assert.deepEqual(await highlightedKeys(), [pending.key]);
    await page.press('o');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', pending.patient_id);
    await expect(page.getByTestId('current-patient-name')).toHaveText('Imani Whitcomb');
    await page.press('Escape');

    await page.endKeyboardOnly();
    await page.reset();
    await openDayBook(page, DEMO_USERS.hygienist);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-predeterminations')).toHaveCount(0);
    await page.press('Escape');
    const denied = await pageJson(page, REPORT);
    assert.equal(denied.status, 404);
    assert.deepEqual(denied.body, { error: 'not_found' });
  });
});

describe('keyboard-reactivation', () => {
  const test = bindKeyboardTests(page);

  const LABELS = ['Patient', 'Last visit', 'Last provider', 'Lifetime production', 'Unscheduled treatment'];

  async function shownRows(): Promise<string[][]> {
    const shown = await page.evalScript('Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent))');
    return shown.result as string[][];
  }

  test("Control+Space g w r opens Reactivation with its five labelled columns and the server's rows, and o makes the highlighted patient current", async () => {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    const live = await pageJson(page, '/api/reports/reactivation');
    assert.equal(live.status, 200, JSON.stringify(live.body));
    const report = live.body as ReportPayload;
    assert.equal(report.rows.length, 1);
    const row = report.rows[0];
    assert.ok(row);
    assert.equal(row.patient_id, row.key);
    assert.equal(typeof row.cells[1], 'string');
    assert.match(String(row.cells[1]), /^\d{4}-\d{2}-\d{2}$/);
    assert.deepEqual(row.cells, ['Brandvold, Odette', row.cells[1], 'Dr. Naomi Abernathy', 145_000, 35_000]);
    await pressSequence(page, ['Control+Space', 'g', 'w', 'r']);
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Reactivation');
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), LABELS);
    assert.deepEqual(await shownRows(), reportTable(report).rows.map((shown) => shown.cells));
    await page.press('o');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('current-patient-name')).toHaveText('Odette Brandvold');
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', row.patient_id ?? '');
  });
});

describe('unconfirmed-list', () => {
  const CHILD_PHONE = '3035557101';

  const GUARDIAN_PHONE = '3035557102';

  const GUARDIAN_BIRTH = '1980-04-02';

  const VISIT_MINUTES = 15;

  const FIRST_OFFSET_MINUTES = 20;

  const LAST_OFFSET_MINUTES = 22 * 60;

  const SLOT_STEP_MINUTES = 15;

  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const LABELS = ['Patient', 'Visit', 'Provider', 'Type', 'Call', 'Phone', 'Reminder preference', 'Confirmation'];

  const test = bindKeyboardTests(page);

  function letters(length: number): string {
    let text = '';
    for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
    return text[0].toUpperCase() + text.slice(1);
  }

  function wall(timeZone: string, stamp: string): { day: string; time: string } {
    const text = new Date(stamp).toLocaleString('sv-SE', { timeZone }).slice(0, 16);
    return { day: text.slice(0, 10), time: text.slice(11, 16) };
  }

  function plusMinutes(stamp: string, minutes: number): string {
    return new Date(Date.parse(stamp) + minutes * 60_000).toISOString();
  }

  function visitText(startsLocal: string): string {
    const [date, clock] = startsLocal.split('T');
    const [year, month, day] = date.split('-').map(Number);
    const [hour, minute] = clock.split(':').map(Number);
    const onClock = hour % 12 === 0 ? 12 : hour % 12;
    return `${MONTHS[month - 1]} ${day}, ${year} ${onClock}:${String(minute).padStart(2, '0')} ${hour < 12 ? 'AM' : 'PM'}`;
  }

  function overlaps(starts: string, ends: string, slotStart: string, slotEnd: string): boolean {
    return starts < slotEnd && slotStart < ends;
  }

  async function register(input: {
    first: string;
    last: string;
    birth: string;
    mobile: string;
    homeOfficeId: string;
    responsiblePersonId: string | null;
  }): Promise<RegisteredPatientPayload> {
    const body: RegisterPatientRequest = {
      idempotency_key: crypto.randomUUID(),
      home_office_id: input.homeOfficeId,
      person: { first_name: input.first, last_name: input.last, birth_date: input.birth, mobile_phone: input.mobile },
      responsible_person_id: input.responsiblePersonId,
    };
    const response = await pageJson(page, '/api/patients', { method: 'POST', body });
    assert.equal(response.status, 201, JSON.stringify(response.body));
    return response.body as RegisteredPatientPayload;
  }

  async function dayBook(officeId: string, day: string): Promise<DayBookPayload> {
    const response = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${day}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as DayBookPayload;
  }

  function slotTaken(book: DayBookPayload, chairId: string, providerId: string, slotStart: string, slotEnd: string): boolean {
    for (const visit of book.appointments) {
      if (visit.status === 'cancelled' || visit.status === 'no-show') continue;
      const hits =
        visit.operatory_id === chairId || visit.provider_segments.some((segment) => segment.provider_id === providerId);
      if (hits && overlaps(visit.starts_local, visit.ends_local, slotStart, slotEnd)) return true;
    }
    return book.blockouts.some((block) => {
      const hits =
        (block.resource.kind === 'operatory' && block.resource.id === chairId) ||
        (block.resource.kind === 'provider' && block.resource.id === providerId);
      return hits && overlaps(block.starts_local, block.ends_local, slotStart, slotEnd);
    });
  }

  async function bookSoon(
    officeId: string,
    timeZone: string,
    serverNow: string,
    patientId: string,
    providers: OfficeProviderPayload[],
  ): Promise<{ appointmentId: string; startsLocal: string; day: string; providerName: string }> {
    const chairs = (await liveBook(page)).operatories.filter((operatory) => operatory.kind === 'chair');
    assert.ok(chairs.length > 0);
    assert.ok(providers.length > 0);
    const books = new Map<string, DayBookPayload>();
    const refusals: string[] = [];
    for (let offset = FIRST_OFFSET_MINUTES; offset <= LAST_OFFSET_MINUTES; offset += SLOT_STEP_MINUTES) {
      const at = wall(timeZone, plusMinutes(serverNow, offset));
      const end = wall(timeZone, plusMinutes(serverNow, offset + VISIT_MINUTES));
      if (end.day !== at.day) continue;
      const startsLocal = `${at.day}T${at.time}:00`;
      const endsLocal = `${end.day}T${end.time}:00`;
      let book = books.get(at.day);
      if (book === undefined) {
        book = await dayBook(officeId, at.day);
        books.set(at.day, book);
      }
      for (const provider of providers) {
        for (const chair of chairs) {
          if (slotTaken(book, chair.id, provider.id, startsLocal, endsLocal)) continue;
          const response = await pageJson(page, '/api/appointments', {
            method: 'POST',
            body: {
              idempotency_key: crypto.randomUUID(),
              patient_id: patientId,
              office_id: officeId,
              appointment_type_id: EMERGENCY_TYPE_ID,
              starts_local: startsLocal,
              minutes: VISIT_MINUTES,
              operatory_id: chair.id,
              provider_id: provider.id,
              exam_dentist_id: null,
            },
          });
          if (response.ok) {
            return {
              appointmentId: (response.body as BookedAppointmentPayload).appointment_id,
              startsLocal,
              day: at.day,
              providerName: provider.name,
            };
          }
          if (response.status !== 409) throw new Error(JSON.stringify(response.body));
          refusals.push(`${startsLocal} ${provider.name} ${chair.name}`);
          if (refusals.length >= 8) throw new Error(`no free chair: ${refusals.join('; ')}`);
        }
      }
    }
    throw new Error('no chair was free inside the next 22 hours');
  }

  async function shownDate(): Promise<string> {
    const shown = await page.getByTestId('date-label').attribute('data-date');
    assert.ok(shown);
    return shown;
  }

  async function goToDay(day: string): Promise<void> {
    const start = await shownDate();
    if (start === day) {
      await pressSequence(page, ['Control+Space', 'g', 'n']);
      await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', shiftDate(day, 1));
      await pressSequence(page, ['Control+Space', 'g', 'p']);
      await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', day);
      return;
    }
    const forward = start < day;
    for (let step = 0; step < 3 && (await shownDate()) !== day; step += 1) {
      await pressSequence(page, ['Control+Space', 'g', forward ? 'n' : 'p']);
    }
    assert.equal(await shownDate(), day);
  }

  async function visitOnTheBook(appointmentId: string): Promise<AppointmentPayload> {
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const visit = (await liveBook(page)).appointments.find((entry) => entry.appointment_id === appointmentId);
      if (visit) return visit;
      await delay(100);
    }
    throw new Error(`visit ${appointmentId} never appeared on the day book`);
  }

  function cell(appointmentId: string, column: string) {
    return page.locator(`[data-testid="report-row"][data-key="${appointmentId}"] [data-column="${column}"]`);
  }

  test("the front desk opens the unconfirmed call list by keys, sees a minor's guardian and phone, confirms the visit, and the row leaves", async () => {
    await openDayBook(page, DEMO_USERS.frontDesk);
    const book = await liveBook(page);
    const session = await pageJson(page, '/api/session');
    assert.equal(session.status, 200);
    const serverNow = (session.body as { server_now: string }).server_now;
    const localNow = await officeLocal(page, serverNow);
    assert.equal(localNow.slice(0, 10), wall(book.timezone, serverNow).day);
    const providers = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(book.office_id)}`);
    assert.equal(providers.status, 200);
    const listed = providers.body as OfficeProviderPayload[];
    assert.ok(listed.length > 0);
    const last = letters(8);
    const birth = `${Number(localNow.slice(0, 4)) - 9}-06-15`;
    const guardian = await register({
      first: 'Maya',
      last,
      birth: GUARDIAN_BIRTH,
      mobile: GUARDIAN_PHONE,
      homeOfficeId: book.office_id,
      responsiblePersonId: null,
    });
    const child = await register({
      first: 'Kit',
      last,
      birth,
      mobile: CHILD_PHONE,
      homeOfficeId: book.office_id,
      responsiblePersonId: guardian.person_id,
    });
    const booked = await bookSoon(book.office_id, book.timezone, serverNow, child.patient_id, listed);
    await page.startKeyboardOnly();
    await goToDay(booked.day);
    const visit = await visitOnTheBook(booked.appointmentId);
    assert.equal(visit.starts_local, booked.startsLocal);
    assert.equal(visit.patient_name, `Kit ${last}`);
    assert.equal(visit.appointment_type?.name, 'Emergency');
    assert.deepEqual(
      visit.provider_segments.map((segment) => segment.provider_name),
      [booked.providerName],
    );

    await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'unconfirmed');
    await expect(page.getByTestId('report-title')).toHaveText('Unconfirmed call list');
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), LABELS);
    await expect(cell(booked.appointmentId, 'patient')).toHaveText(`Kit ${last}`);
    await expect(cell(booked.appointmentId, 'visit')).toHaveText(visitText(visit.starts_local));
    await expect(cell(booked.appointmentId, 'provider')).toHaveText(booked.providerName);
    await expect(cell(booked.appointmentId, 'type')).toHaveText('Emergency');
    await expect(cell(booked.appointmentId, 'call')).toHaveText(`Guardian: Maya ${last}`);
    await expect(cell(booked.appointmentId, 'phone')).toHaveText(GUARDIAN_PHONE);
    await expect(cell(booked.appointmentId, 'confirmation')).toHaveText('Unconfirmed');

    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await selectVisitWithKeys(page, visit);
    await pressSequence(page, ['Control+Space', 'a', 'c']);
    await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: Kit ${last}`);

    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
    const read = await waitForFetch(page, cursor, '/api/reports/unconfirmed');
    assert.equal(read.status, 200);
    assert.equal(read.ok, true);
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'unconfirmed');
    await expect(page.getByTestId('report-title')).toHaveText('Unconfirmed call list');
    await expect(page.locator(`[data-testid="report-row"][data-key="${booked.appointmentId}"]`)).toHaveCount(0);
  });

  test('the front desk records a left message by keys, the call list row reads Left message, undo returns it to Unconfirmed, and confirming removes the row', async () => {
    await openDayBook(page, DEMO_USERS.frontDesk);
    const book = await liveBook(page);
    const session = await pageJson(page, '/api/session');
    assert.equal(session.status, 200);
    const serverNow = (session.body as { server_now: string }).server_now;
    const providers = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(book.office_id)}`);
    assert.equal(providers.status, 200);
    const listed = providers.body as OfficeProviderPayload[];
    assert.ok(listed.length > 0);
    const last = letters(8);
    const patient = await register({
      first: 'Nia',
      last,
      birth: '1986-05-14',
      mobile: '3035557109',
      homeOfficeId: book.office_id,
      responsiblePersonId: null,
    });
    const cleanupCursor = await page.fetchCursor();
    try {
      const booked = await bookSoon(book.office_id, book.timezone, serverNow, patient.patient_id, listed);
      await page.startKeyboardOnly();
      await goToDay(booked.day);
      const visit = await visitOnTheBook(booked.appointmentId);
      const card = page.locator(`[data-testid="appointment-card"][data-appointment-id="${booked.appointmentId}"]`);
      await expect(card.locator('[role="img"][aria-label="Unconfirmed"]')).toBeVisible();

      await selectVisitWithKeys(page, visit);
      const leftCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'a', 'l']);
      const leftPost = await waitForFetch(page, leftCursor, `/api/appointments/${booked.appointmentId}/left-message`, 'POST');
      assert.equal(leftPost.status, 200);
      assert.equal(leftPost.ok, true);
      assert.equal(new URL(leftPost.url, 'http://localhost').pathname, `/api/appointments/${booked.appointmentId}/left-message`);
      await expect(page.getByTestId('appointment-toast')).toContainText(`Left message: Nia ${last}`);
      await expect(page.getByTestId('appointment-toast-undo')).toBeVisible();
      await expect(page.getByTestId('appointment-toast-undo')).toContainText('Undo');
      await expect(card.locator('[role="img"][aria-label="Left message"]')).toBeVisible();

      const listAfterLeftCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
      const listAfterLeft = await waitForFetch(page, listAfterLeftCursor, '/api/reports/unconfirmed');
      assert.equal(listAfterLeft.status, 200);
      await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'unconfirmed');
      await expect(cell(booked.appointmentId, 'patient')).toHaveText(`Nia ${last}`);
      await expect(cell(booked.appointmentId, 'confirmation')).toHaveText('Left message');

      await page.press('Escape');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await expect(page.getByTestId('appointment-toast-undo')).toBeVisible();

      const undoCursor = await page.fetchCursor();
      await page.pressUndo();
      const undoPost = await waitForFetch(page, undoCursor, `/api/appointments/${booked.appointmentId}/undo`, 'POST');
      assert.equal(undoPost.status, 200);
      assert.equal(undoPost.ok, true);
      await expect(page.getByTestId('appointment-toast')).toHaveCount(0);
      await expect(card.locator('[role="img"][aria-label="Unconfirmed"]')).toBeVisible();

      const listAfterUndoCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
      const listAfterUndo = await waitForFetch(page, listAfterUndoCursor, '/api/reports/unconfirmed');
      assert.equal(listAfterUndo.status, 200);
      await expect(cell(booked.appointmentId, 'confirmation')).toHaveText('Unconfirmed');

      await page.press('Escape');
      await expect(page.getByTestId('report-card')).toHaveCount(0);

      const confirmCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'a', 'c']);
      const confirmPost = await waitForFetch(page, confirmCursor, `/api/appointments/${booked.appointmentId}/confirm`, 'POST');
      assert.equal(confirmPost.status, 200);
      assert.equal(confirmPost.ok, true);
      await expect(page.getByTestId('appointment-toast')).toContainText(`Confirmed: Nia ${last}`);
      await expect(card.locator('[role="img"][aria-label="Confirmed"]')).toBeVisible();

      await pressSequence(page, ['Control+Space', 'a']);
      const leftRow = page.getByTestId('menu-row-appointment.left_message');
      await expect(leftRow).toBeVisible();
      await expect(leftRow).toHaveAttribute('disabled', '');
      await expect(page.getByTestId('menu-reason-appointment.left_message')).toHaveText('Not allowed for this visit now');
      const blockedCursor = await page.fetchCursor();
      await page.press('l');
      await expect(page.getByTestId('menu-title')).toHaveText('Appointment');
      await expect(leftRow).toBeVisible();
      const blockedPosts = (await page.fetchLog()).slice(blockedCursor).filter((entry) => entry.method === 'POST');
      assert.deepEqual(blockedPosts, []);
      await page.press('Escape');
      await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
      await page.press('Escape');
      await expect(page.getByTestId('command-menu')).toHaveCount(0);

      const listAfterConfirmCursor = await page.fetchCursor();
      await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
      const listAfterConfirm = await waitForFetch(page, listAfterConfirmCursor, '/api/reports/unconfirmed');
      assert.equal(listAfterConfirm.status, 200);
      await expect(page.locator(`[data-testid="report-row"][data-key="${booked.appointmentId}"]`)).toHaveCount(0);
      await page.press('Escape');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
    } finally {
      await undoWrites(page, cleanupCursor);
    }
  });
});
