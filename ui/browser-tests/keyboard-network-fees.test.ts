import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ClaimCreatedPayload,
  CoverageAddedPayload,
  FeeScheduleSummaryPayload,
  InsurancePlanPayload,
  OfficePayload,
  PatientClaimsPayload,
  ProcedureCodeSummaryPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openChartAsClinician, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { findPatientByKeys } from './emergency.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-network-fees', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const DENTIST_NAME = 'Dr. Naomi Abernathy';
const CROWN_CODE = 'DEMO-CRN';
const BUILDUP_CODE = 'DEMO-BLD';
const ALLOWED_SCHEDULE_NAME = 'Delta PPO allowed';
const DELTA_PPO_50 = 'PPO 50';
const ORIGINAL_BUILDUP_ALLOWED_CENTS = 28_500;
const HIGHER_BUILDUP_ALLOWED = '380.00';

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

async function asUser<T>(
  cookie: string,
  path: string,
  init?: { method?: string; body?: unknown },
): Promise<{ status: number; body: T }> {
  const response = await page.request(path, {
    method: init?.method ?? 'GET',
    headers: { cookie, 'content-type': 'application/json' },
    body: init?.body === undefined ? undefined : JSON.stringify(init.body),
  });
  return { status: response.status, body: (await response.json()) as T };
}

function uniqueName(prefix: string): string {
  const suffix = Math.random().toString(36).slice(2, 8).replace(/[0-9]/g, 'x');
  return `${prefix}${suffix[0].toUpperCase()}${suffix.slice(1)}`;
}

async function createDeltaPpo50Patient(
  frontDeskCookie: string,
  clinicianCookie: string,
  officeId: string,
  planId: string,
  codeId: string,
  tooth: string,
): Promise<{
  firstName: string;
  fullName: string;
  patientId: string;
  chartId: string;
  coverageId: string;
}> {
  const firstName = uniqueName('Net');
  const lastName = uniqueName('Pat');
  const registered = await asUser<RegisteredPatientPayload>(frontDeskCookie, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: firstName,
        last_name: lastName,
        birth_date: '1984-03-09',
        mobile_phone: null,
      },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const { patient_id: patientId, chart_id: chartId, person_id: personId } = registered.body;

  const coverageBody: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: planId,
    subscriber_person_id: personId,
    subscriber_relationship: 'self',
    ordinal: 'primary',
    effective_from: '2020-01-01',
    member_id: 'NET-500',
  };
  const added = await asUser<CoverageAddedPayload>(
    frontDeskCookie,
    `/api/patients/${encodeURIComponent(patientId)}/coverage`,
    { method: 'POST', body: coverageBody },
  );
  assert.equal(added.status, 200, JSON.stringify(added.body));

  const planned = await asUser<ChartCommandResult>(
    clinicianCookie,
    `/api/charts/${encodeURIComponent(chartId)}/commands`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'plan_items',
            items: [
              {
                procedure_code_id: codeId,
                target: {
                  numbering_system: 'universal',
                  tooth,
                  surfaces: null,
                  region_kind: null,
                  region: null,
                },
                phase: 1,
                material: null,
                alloy: null,
              },
            ],
          },
        ],
      },
    },
  );
  assert.equal(planned.status, 200, JSON.stringify(planned.body));
  return {
    firstName,
    fullName: `${firstName} ${lastName}`,
    patientId,
    chartId,
    coverageId: added.body.coverage_id,
  };
}

test('Setup Provider network row is dimmed without setup.catalog and sends no network requests', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's']);
  const networkRow = page.getByTestId('menu-row-setup.provider_network');
  await expect(networkRow).toBeVisible();
  await expect(networkRow).toHaveClass(/dimmed/);
  await expect(networkRow).toContainText('Needs practice catalog setup access');
  await page.press('n');
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toContainText(
    'Needs practice catalog setup access',
  );
  await expect(page.getByTestId('menu-title')).toHaveText('Setup');
  assert.deepEqual(
    (await page.fetchLog())
      .slice(cursor)
      .filter((entry) => entry.url.includes('/api/provider-plan-networks')),
    [],
  );
});

test('W5-05 & W6-07: setting a provider out of network via s n flags booking, day book, and Estimate with zero write-off', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const managerCookie = await sessionFor(DEMO_USERS.manager);
  const frontDeskCookie = await sessionFor(DEMO_USERS.frontDesk);
  const clinicianCookie = await sessionFor(DEMO_USERS.clinician);

  const offices = (await asUser<OfficePayload[]>(managerCookie, '/api/offices')).body;
  const officeId = offices[0]?.id;
  assert.ok(officeId);
  const codes = (await asUser<ProcedureCodeSummaryPayload[]>(managerCookie, '/api/procedure-codes')).body;
  const crownCode = codes.find((entry) => entry.code === CROWN_CODE);
  assert.ok(crownCode);
  const plans = (await asUser<InsurancePlanPayload[]>(frontDeskCookie, '/api/insurance-plans')).body;
  const deltaPpo50 = plans.find((entry) => entry.carrier_name === 'Delta' && entry.name === DELTA_PPO_50);
  assert.ok(deltaPpo50);

  const patient = await createDeltaPpo50Patient(
    frontDeskCookie,
    clinicianCookie,
    officeId,
    deltaPpo50.insurance_plan_id,
    crownCode.id,
    '14',
  );

  let setOutOfNetwork = false;
  try {
    await page.startKeyboardOnly();

    const cancelCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 's', 'n']);
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.pressText(DENTIST_NAME);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Insurance plan');
    await page.pressText('Delta · PPO 50');
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(`${DENTIST_NAME} · Delta PPO 50`);
    await page.press('o');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Set ${DENTIST_NAME} as out of network for Delta PPO 50?`,
    );
    await page.press('Escape');
    assert.deepEqual(
      (await page.fetchLog())
        .slice(cancelCursor)
        .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/provider-plan-networks')),
      [],
    );

    await pressSequence(page, ['Control+Space', 's', 'n']);
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.pressText(DENTIST_NAME);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Insurance plan');
    await page.pressText('Delta · PPO 50');
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(`${DENTIST_NAME} · Delta PPO 50`);
    await page.press('o');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Set ${DENTIST_NAME} as out of network for Delta PPO 50?`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `${DENTIST_NAME} is now out of network for Delta PPO 50`,
    );
    setOutOfNetwork = true;

    await findPatientByKeys(page, patient.fullName);
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('b');
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('e');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    const dentistRow = page.getByTestId(`menu-row-${DENTIST_ID}`);
    await expect(dentistRow).toBeVisible();
    await expect(dentistRow).toContainText('Out of network for Delta PPO 50');
    await page.pressText(DENTIST_NAME);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    const firstSlot = page.getByTestId('menu-row-slot:0');
    await expect(firstSlot).toBeVisible();
    await expect(firstSlot).toContainText('Out of network for Delta PPO 50');
    await page.press('Enter');
    await expect(page.getByTestId('appointment-toast')).toContainText(`Booked ${patient.fullName}`);
    await expect(page.getByTestId('panel-out-of-network')).toHaveText('Out of network · Delta PPO 50');

    await openChartAsClinician(page, patient.firstName);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await expect(page.getByTestId('estimate-card')).toBeVisible();
    await expect(page.getByTestId('estimate-coverage')).toContainText('Out of network');
    const line = page.getByTestId('estimate-line').first();
    await expect(line.locator('td[data-column="fee"]')).toHaveText('$1450.00');
    await expect(line.locator('td[data-column="allowed"]')).toHaveText('$1180.00');
    await expect(line.locator('td[data-column="writeoff"]')).toHaveText('$0.00');
    await expect(line.locator('td[data-column="insurer"]')).toHaveText('$590.00');
    await expect(line.locator('td[data-column="patient"]')).toHaveText('$860.00');
  } finally {
    if (setOutOfNetwork) {
      await asUser(managerCookie, '/api/provider-plan-networks', {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          provider_id: DENTIST_ID,
          insurance_plan_id: deltaPpo50.insurance_plan_id,
          in_network: true,
        },
      });
    }
    await page.signInAs(DEMO_USERS.manager);
  }
});

test('W6-09: contracted fee above practice fee bills the contracted fee with zero write-off across Estimate and Claims', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const today = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(today);

  const managerCookie = await sessionFor(DEMO_USERS.manager);
  const frontDeskCookie = await sessionFor(DEMO_USERS.frontDesk);
  const clinicianCookie = await sessionFor(DEMO_USERS.clinician);
  const billingCookie = await sessionFor(DEMO_USERS.billing);

  const offices = (await asUser<OfficePayload[]>(managerCookie, '/api/offices')).body;
  const officeId = offices[0]?.id;
  assert.ok(officeId);
  const schedules = (await asUser<FeeScheduleSummaryPayload[]>(managerCookie, '/api/fee-schedules')).body;
  const allowedSchedule = schedules.find((entry) => entry.name === ALLOWED_SCHEDULE_NAME);
  assert.ok(allowedSchedule);
  const codes = (await asUser<ProcedureCodeSummaryPayload[]>(managerCookie, '/api/procedure-codes')).body;
  const buildupCode = codes.find((entry) => entry.code === BUILDUP_CODE);
  assert.ok(buildupCode);
  const plans = (await asUser<InsurancePlanPayload[]>(frontDeskCookie, '/api/insurance-plans')).body;
  const deltaPpo50 = plans.find((entry) => entry.carrier_name === 'Delta' && entry.name === DELTA_PPO_50);
  assert.ok(deltaPpo50);

  let feeChanged = false;
  try {
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 's', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('Fee schedule');
    await page.pressText(ALLOWED_SCHEDULE_NAME);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Procedure code');
    await page.pressText(BUILDUP_CODE);
    await expect(page.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Effective from');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), today);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Fee amount');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), HIGHER_BUILDUP_ALLOWED);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText(
      `Set ${BUILDUP_CODE} on ${ALLOWED_SCHEDULE_NAME} to $${HIGHER_BUILDUP_ALLOWED} effective ${shortDate(today)}?`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Set ${BUILDUP_CODE} on ${ALLOWED_SCHEDULE_NAME} to $${HIGHER_BUILDUP_ALLOWED} effective ${shortDate(today)}`,
    );
    feeChanged = true;

    const patient = await createDeltaPpo50Patient(
      frontDeskCookie,
      clinicianCookie,
      officeId,
      deltaPpo50.insurance_plan_id,
      buildupCode.id,
      '14',
    );

    const completed = await asUser<ChartCommandResult>(
      clinicianCookie,
      `/api/charts/${encodeURIComponent(patient.chartId)}/commands`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [
            {
              command: 'complete_procedure',
              input: {
                chart_id: patient.chartId,
                procedure_code_id: buildupCode.id,
                service_date: today,
                provider_id: DENTIST_ID,
                office_id: officeId,
                target: {
                  numbering_system: 'universal',
                  tooth: '14',
                  surfaces: null,
                  region_kind: null,
                  region: null,
                },
                plan_item_id: null,
                material: null,
                alloy: null,
              },
            },
          ],
        },
      },
    );
    assert.equal(completed.status, 200, JSON.stringify(completed.body));

    const claimsBefore = (
      await asUser<PatientClaimsPayload>(billingCookie, `/api/patients/${encodeURIComponent(patient.patientId)}/claims`)
    ).body;
    const buildupProc = claimsBefore.unclaimed
      .flatMap((day) => day.procedures)
      .find((entry) => entry.code === BUILDUP_CODE && entry.tooth === '14');
    assert.ok(buildupProc);
    assert.equal(buildupProc.fee_cents, 38_000);

    const createdClaim = await asUser<ClaimCreatedPayload>(
      billingCookie,
      `/api/patients/${encodeURIComponent(patient.patientId)}/claims`,
      {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          coverage_id: patient.coverageId,
          procedure_ids: [buildupProc.procedure_id],
        },
      },
    );
    assert.equal(createdClaim.status, 200, JSON.stringify(createdClaim.body));

    const claimsAfter = (
      await asUser<PatientClaimsPayload>(billingCookie, `/api/patients/${encodeURIComponent(patient.patientId)}/claims`)
    ).body;
    const claimLine = claimsAfter.claims[0]?.lines[0];
    assert.ok(claimLine);
    assert.equal(claimLine.fee_cents, 38_000);
    assert.equal(claimLine.allowed_cents, 38_000);
    assert.equal(claimLine.in_network, true);
    assert.equal(claimsAfter.claims[0]?.held_write_off_cents, 0);

    await openChartAsClinician(page, patient.firstName);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'p', 't']);
    await expect(page.getByTestId('estimate-card')).toBeVisible();
    const estimateLine = page.getByTestId('estimate-line').first();
    await expect(estimateLine.locator('td[data-column="fee"]')).toHaveText('$380.00');
    await expect(estimateLine.locator('td[data-column="allowed"]')).toHaveText('$380.00');
    await expect(estimateLine.locator('td[data-column="writeoff"]')).toHaveText('$0.00');
    await expect(estimateLine.locator('td[data-column="insurer"]')).toHaveText('$190.00');
    await expect(estimateLine.locator('td[data-column="patient"]')).toHaveText('$190.00');
  } finally {
    if (feeChanged) {
      await asUser(managerCookie, `/api/fee-schedules/${encodeURIComponent(allowedSchedule.id)}/fees`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          procedure_code_id: buildupCode.id,
          effective_from: today,
          amount_cents: ORIGINAL_BUILDUP_ALLOWED_CENTS,
        },
      });
    }
  }
});
