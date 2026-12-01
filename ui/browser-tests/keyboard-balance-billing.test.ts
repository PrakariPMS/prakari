import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ClaimCreatedPayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  PatientClaimsPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-balance-billing', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const CROWN = 'DEMO-CRN';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const MEMBER_ID = 'MB-8841205';
const TOOTH_FOURTEEN = { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null };
const OVERRIDE_REASON = 'Non-covered crown upgrade authorized by patient';
const EXPECTED_WARNING =
  'Patient cannot be billed above the contracted allowed amount of $1180.00 for DEMO-CRN. A manager override with a reason is required.';

type Json<T> = { status: number; body: T };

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

async function api<T>(path: string): Promise<Json<T>> {
  const response = await pageJson(page, path);
  return { status: response.status, body: response.body as T };
}

async function shownDate(): Promise<string> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  return shown;
}

async function patientWithSubmittedCrown(): Promise<{
  patient: RegisteredPatientPayload;
  name: string;
  claimId: string;
}> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const officeId = (await liveBook(page)).office_id;
  const today = await shownDate();
  const firstName = letters(7);
  const lastName = letters(8);
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: { first_name: firstName, last_name: lastName, birth_date: '1984-03-09', mobile_phone: `555${digits(7)}` },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201);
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
    effective_from: shiftDate(today, -30),
    demote_existing_primary: false,
  };
  const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverage,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
  const crown = catalog.body.codes.find((entry) => entry.code === CROWN);
  assert.ok(crown, 'no crown code in the demo');
  const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_completed_procedure',
          input: {
            chart_id: registered.body.chart_id,
            procedure_code_id: crown.id,
            service_date: today,
            provider_id: DENTIST_ID,
            office_id: officeId,
            target: TOOTH_FOURTEEN,
            plan_item_id: null,
            material: null,
            alloy: null,
          },
        },
      ],
    },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  const claimsBefore = await asUser<PatientClaimsPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`);
  const procedureId = claimsBefore.body.unclaimed[0]?.procedures[0]?.procedure_id;
  assert.ok(procedureId, 'no unclaimed crown procedure');
  const charged = await asUser<unknown>(frontDesk, `/api/patients/${registered.body.patient_id}/charges`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), procedure_ids: [procedureId] },
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  const created = await asUser<ClaimCreatedPayload>(billing, `/api/patients/${registered.body.patient_id}/claims`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      coverage_id: added.body.coverage_id,
      procedure_ids: [procedureId],
      document_ids: [],
    },
  });
  assert.equal(created.status, 200, JSON.stringify(created.body));
  const submitted = await asUser<unknown>(billing, `/api/claims/${created.body.claim_id}/submit`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(submitted.status, 200, JSON.stringify(submitted.body));
  return { patient: registered.body, name: `${firstName} ${lastName}`, claimId: created.body.claim_id };
}

async function openClaimsCardFor(patient: RegisteredPatientPayload): Promise<void> {
  await page.open(`/#patient=${patient.patient_id}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patient.patient_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible({ timeout: waitDeadline() });
}

async function typeStep(title: string, text: string | null): Promise<void> {
  await expect(page.getByTestId('menu-title')).toContainText(title, { timeout: waitDeadline() });
  if (text !== null) await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function keyFullFeePatientEob(): Promise<void> {
  await page.press('e');
  await typeStep('Allowed', null);
  await typeStep('Write-off', '0');
  await typeStep('Paid', '0');
  await typeStep('Patient', null);
  await expect(page.getByTestId('menu-title')).toHaveText('Payment method');
  await page.press('k');
  await expect(page.getByTestId('menu-title')).toContainText('Post EOB');
  await expect(page.getByTestId('menu-title')).toContainText('Patient $1450.00');
  await page.press('Enter');
}

function eobPosts(entries: readonly FetchEntry[], claimId: string): FetchEntry[] {
  return entries.filter((entry) => entry.method === 'POST' && entry.url === `/api/claims/${claimId}/eob` && entry.done);
}

test('W6-05: billing trying to bill the 1,450 practice fee on an in-network crown sees the balance-billing warning and is blocked with nothing posted', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const { patient, claimId } = await patientWithSubmittedCrown();
  await openClaimsCardFor(patient);

  await keyFullFeePatientEob();

  await expect(page.getByTestId('registration-toast')).toContainText(EXPECTED_WARNING, { timeout: waitDeadline() });
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');

  const log = await page.fetchLog();
  assert.equal(eobPosts(log, claimId).length, 1);
  assert.equal(eobPosts(log, claimId)[0]?.status, 409);

  const after = await api<PatientClaimsPayload>(`/api/patients/${patient.patient_id}/claims`);
  assert.equal(after.status, 200);
  assert.equal(after.body.claims[0]?.status, 'submitted');
  assert.equal(after.body.claims[0]?.lines[0]?.eob, null);
});

test('W6-05: office manager sees the balance-billing warning, Escape posts nothing, and overriding with a reason posts cleanly and records the override in the patient audit trail', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const { patient, name, claimId } = await patientWithSubmittedCrown();
  await openClaimsCardFor(patient);

  await keyFullFeePatientEob();
  await expect(page.getByTestId('menu-title')).toContainText(EXPECTED_WARNING, { timeout: waitDeadline() });
  await expect(page.getByTestId('menu-title')).toContainText('Override reason');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(eobPosts(await page.fetchLog(), claimId).length, 1);

  await keyFullFeePatientEob();
  await expect(page.getByTestId('menu-title')).toContainText('Override reason', { timeout: waitDeadline() });
  await typeIntoFocused(page, page.getByTestId('menu-filter'), OVERRIDE_REASON);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Bill above the $1180.00 contracted amount for ${name}? Reason: ${OVERRIDE_REASON}`,
  );
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(eobPosts(await page.fetchLog(), claimId).length, 2);
  await expect(page.getByTestId('claim-summary')).toContainText('Submitted');

  await keyFullFeePatientEob();
  await expect(page.getByTestId('menu-title')).toContainText('Override reason', { timeout: waitDeadline() });
  await typeIntoFocused(page, page.getByTestId('menu-filter'), OVERRIDE_REASON);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Bill above the $1180.00 contracted amount for ${name}? Reason: ${OVERRIDE_REASON}`,
  );
  await page.press('Enter');

  await expect(page.getByTestId('registration-toast')).toContainText(
    `Posted EOB for ${name}: write-off $0.00, insurance $0.00, patient $1450.00.`,
    { timeout: waitDeadline() },
  );
  await expect(page.getByTestId('claim-summary')).toContainText('Closed');
  await expect(page.getByTestId('claim-line').locator('[data-field="eob"]')).toContainText('Patient $1450.00');

  const audit = await api<ReportPayload>(`/api/reports/patient_audit?patient_id=${patient.patient_id}`);
  assert.equal(audit.status, 200);
  const overrideRow = audit.body.rows.find((row) => row.cells.includes('override_balance_billing'));
  assert.ok(overrideRow, `expected override_balance_billing in patient audit: ${JSON.stringify(audit.body.rows)}`);
});
