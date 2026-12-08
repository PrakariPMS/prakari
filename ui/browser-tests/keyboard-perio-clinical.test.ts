import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  CoverageAddedPayload,
  InsurancePlanPayload,
  OutgoingReferralPayload,
  PatientClaimsPayload,
  PerioExamPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  RegistrationPayload,
} from '../src/lib/api/types.ts';
import { monthAndDay } from '../src/lib/chart/labCase.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-perio-clinical', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const ALL_SITES = ['DB', 'B', 'MB', 'DL', 'L', 'ML'];
const SPECIALIST_NAME = 'Dr. Nadia Okafor';
const OVERRIDE_REASON = 'Localized pseudopockets; re-evaluate after OHI';

type Json<T> = { status: number; body: T };

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) {
    text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  }
  return text[0].toUpperCase() + text.slice(1);
}

function digits(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) {
    text += String(Math.floor(Math.random() * 10));
  }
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

async function asUser<T>(
  cookie: string,
  path: string,
  init?: { method?: string; body?: unknown },
): Promise<Json<T>> {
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

async function registerInsuredPatient(
  today: string,
  withCoverage: boolean,
): Promise<{ patient: RegisteredPatientPayload; officeId: string; fullName: string; lastName: string }> {
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const officeId = (await liveBook(page)).office_id;
  const firstName = letters(7);
  const lastName = `Perio${letters(6)}`;
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: firstName,
        last_name: lastName,
        birth_date: '1983-06-14',
        mobile_phone: `555${digits(7)}`,
      },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  if (withCoverage) {
    const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
    const plan = plans.body.find((entry) => entry.carrier_name === 'Delta' && entry.name === 'PPO');
    assert.ok(plan, 'expected Delta PPO plan in demo');
    const coverage: AddCoverageRequest = {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: registered.body.person_id,
      subscriber_relationship: 'self',
      member_id: `PER-${digits(6)}`,
      group_number: null,
      ordinal: 'primary',
      effective_from: shiftDate(today, -180),
      demote_existing_primary: false,
    };
    const added = await asUser<CoverageAddedPayload>(
      frontDesk,
      `/api/patients/${registered.body.patient_id}/coverage`,
      { method: 'POST', body: coverage },
    );
    assert.equal(added.status, 200, JSON.stringify(added.body));
  }
  return {
    patient: registered.body,
    officeId,
    fullName: `${firstName} ${lastName}`,
    lastName,
  };
}

function calRange(first: number, last: number, depthMm: number, recessionMm: number): Record<string, unknown> {
  return {
    teeth: { first, last },
    sites: ALL_SITES,
    depth_mm: depthMm,
    recession_mm: recessionMm,
    bleeding: depthMm >= 4,
  };
}

async function recordPerioExam(
  cookie: string,
  chartId: string,
  examOn: string,
  entries: Record<string, unknown>[],
): Promise<void> {
  const posted = await asUser<ChartCommandResult>(cookie, `/api/charts/${chartId}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_perio_readings',
          input: { chart_id: chartId, exam_on: examOn, entries },
        },
      ],
    },
  });
  assert.equal(posted.status, 200, JSON.stringify(posted.body));
}

async function completeSrpQuadrants(
  cookie: string,
  chartId: string,
  officeId: string,
  serviceDate: string,
  regions: readonly string[],
): Promise<void> {
  const catalog = await asUser<ProcedureCodeCatalogPayload>(
    cookie,
    `/api/charts/${chartId}/procedure-codes`,
  );
  const srp = catalog.body.codes.find((entry) => entry.code === 'D4341');
  assert.ok(srp, 'expected D4341 in demo catalog');
  const posted = await asUser<ChartCommandResult>(cookie, `/api/charts/${chartId}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: regions.map((region) => ({
        command: 'complete_procedure',
        input: {
          chart_id: chartId,
          procedure_code_id: srp.id,
          service_date: serviceDate,
          provider_id: DENTIST_ID,
          office_id: officeId,
          target: {
            numbering_system: 'universal',
            tooth: null,
            surfaces: null,
            region_kind: 'quadrant',
            region,
          },
          plan_item_id: null,
          material: null,
          alloy: null,
        },
      })),
    },
  });
  assert.equal(posted.status, 200, JSON.stringify(posted.body));
}

async function openChartFor(userId: string, chartId: string): Promise<void> {
  await openDayBook(page, userId);
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('chart-patient')).toBeVisible();
  await expect(page.getByTestId('quick-line')).toBeVisible();
}

async function openClaimsCardFor(userId: string, patientId: string): Promise<void> {
  await openDayBook(page, userId);
  await page.open(`/#patient=${encodeURIComponent(patientId)}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p', 'm']);
  await expect(page.getByTestId('claims-card')).toBeVisible();
}

test('W13-02: finalizing perio chart proposes D4341 for qualifying quadrants only and dentist accepts or overrides with a reason', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  const today = await shownDate();
  const { patient } = await registerInsuredPatient(today, true);
  const hygienist = await sessionFor(DEMO_USERS.hygienist);

  await recordPerioExam(hygienist, patient.chart_id, today, [
    calRange(1, 4, 4, 0),
    calRange(9, 12, 3, 1),
    calRange(17, 20, 5, 1),
    calRange(25, 27, 4, 0),
    calRange(28, 28, 3, 0),
  ]);

  await openChartFor(DEMO_USERS.hygienist, patient.chart_id);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Finish exam');
  await page.press('y');
  await untilRequestsSettle(page);

  await pressSequence(page, ['Control+Space', 'v', 's']);
  await expect(page.getByTestId('menu-title')).toContainText('SRP recommendations');
  await expect(page.getByTestId('menu-row-UR')).toContainText('UR · D4341 · 4 teeth');
  await expect(page.getByTestId('menu-row-UR')).toContainText('Needs treatment planning access');
  await expect(page.getByTestId('menu-row-UL')).toContainText('UL · D4341 · 4 teeth');
  await expect(page.getByTestId('menu-row-LL')).toContainText('LL · D4341 · 4 teeth');
  await expect(page.getByTestId('menu-row-LR')).toHaveCount(0);
  await page.press('Escape');

  await openChartFor(DEMO_USERS.clinician, patient.chart_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'v', 's']);
  await expect(page.getByTestId('menu-title')).toContainText('SRP recommendations');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('UR · D4341 · SRP recommendation action');
  await page.press('a');
  await confirmWithY(
    page,
    'Add D4341 (UR) to treatment plan',
    'Add D4341 (UR) to the treatment plan?',
  );
  await untilRequestsSettle(page);
  await expect(page.getByTestId('chart-toast')).toContainText('Added D4341 (UR) to treatment plan');
  await expect(page.getByTestId('plan-item')).toHaveCount(1);
  await expect(page.getByTestId('plan-card')).toContainText('D4341');

  await pressSequence(page, ['Control+Space', 'v', 's']);
  await expect(page.getByTestId('menu-row-UR')).toContainText('Accepted');
  await page.press('2');
  await expect(page.getByTestId('menu-title')).toHaveText('UL · D4341 · SRP recommendation action');
  await page.press('o');
  await answer(page, 'Override reason', OVERRIDE_REASON);
  await confirmWithY(
    page,
    'Override D4341 (UL)',
    `Override D4341 (UL): ${OVERRIDE_REASON}?`,
  );
  await untilRequestsSettle(page);
  await expect(page.getByTestId('chart-toast')).toContainText('Overrode D4341 (UL) recommendation');
  await expect(page.getByTestId('plan-item')).toHaveCount(1);

  const examResponse = await pageJson(page, `/api/charts/${patient.chart_id}/perio`);
  assert.equal(examResponse.status, 200);
  const exam = examResponse.body as PerioExamPayload;
  assert.deepEqual(
    exam.srp_recommendations.map((row) => row.quadrant),
    ['UR', 'UL', 'LL'],
  );
  assert.equal(exam.srp_recommendations[0].decision?.decision, 'accepted');
  assert.equal(exam.srp_recommendations[1].decision?.decision, 'overridden');
  assert.equal(exam.srp_recommendations[1].decision?.override_reason, OVERRIDE_REASON);
  assert.equal(exam.srp_recommendations[2].decision, null);
});

test('W13-03: creating and submitting a four-quadrant D4341 claim auto-attaches a dated tooth-specific perio chart and records sent', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  const today = await shownDate();
  const { patient, officeId } = await registerInsuredPatient(today, true);
  const hygienist = await sessionFor(DEMO_USERS.hygienist);
  const dentist = await sessionFor(DEMO_USERS.clinician);

  await recordPerioExam(hygienist, patient.chart_id, today, [
    calRange(1, 4, 5, 1),
    calRange(9, 12, 5, 1),
    calRange(17, 20, 4, 1),
    calRange(25, 28, 4, 2),
  ]);
  await completeSrpQuadrants(dentist, patient.chart_id, officeId, today, [
    'upper_right',
    'upper_left',
    'lower_left',
    'lower_right',
  ]);

  await openClaimsCardFor(DEMO_USERS.billing, patient.patient_id);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('4 procedures');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');

  await expect(page.getByTestId('claim-problem')).toHaveCount(0);
  await expect(page.getByTestId('claim-attachments')).toContainText('Periodontal chart');
  await expect(page.getByTestId('claim-attachments')).toContainText(monthAndDay(today));

  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO on paper?');
  await page.press('Enter');
  await untilRequestsSettle(page);
  await expect(page.getByTestId('claim-attachments')).toContainText('(sent)');

  const claimsResponse = await pageJson(page, `/api/patients/${patient.patient_id}/claims`);
  assert.equal(claimsResponse.status, 200);
  const claims = claimsResponse.body as PatientClaimsPayload;
  assert.equal(claims.claims.length, 1);
  const attachment = claims.claims[0].attachments[0];
  assert.ok(attachment, 'expected auto-attached perio chart');
  assert.equal(attachment.kind, 'perio_chart');
  assert.equal(attachment.acquired_on, today);
  assert.equal(attachment.sent, true);
  assert.equal(attachment.teeth.length, 16);

  const fileResponse = await page.request(`/api/documents/${attachment.document_id}/file`, {
    headers: { cookie: dentist },
  });
  assert.equal(fileResponse.status, 200);
  const chartText = await fileResponse.text();
  assert.ok(chartText.includes('PERIODONTAL CHART'), chartText);
  assert.ok(chartText.includes(`Exam Date: ${today}`), chartText);
  assert.ok(chartText.includes('Tooth #1 (UR):'), chartText);
  assert.ok(chartText.includes('Tooth #28 (LR):'), chartText);
});

test('W13-05: patient with SRP 10 weeks ago is offered D4910, warned on prophy, and gets 3-month perio maintenance recall', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  const today = await shownDate();
  const tenWeeksAgo = shiftDate(today, -70);
  const { patient, officeId } = await registerInsuredPatient(today, true);
  const dentist = await sessionFor(DEMO_USERS.clinician);

  await completeSrpQuadrants(dentist, patient.chart_id, officeId, tenWeeksAgo, ['upper_right']);

  await openChartFor(DEMO_USERS.hygienist, patient.chart_id);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('perio-maintenance-offer')).toHaveText(
    'Maintenance: offer D4910 · 3-month recall',
  );

  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), 'd prophy');
  await expect(page.getByTestId('quick-line-warning')).toContainText('D4910');
  await page.press('Escape');

  await typeIntoFocused(page, page.getByTestId('quick-line'), 'd maintenance');
  await expect(page.getByTestId('quick-line-preview')).toContainText('perio maintenance');
  await expect(page.getByTestId('quick-line-warning')).toHaveCount(0);
  await page.press('Enter');
  await untilRequestsSettle(page);
  await expect(page.getByTestId('chart-toast')).toContainText('perio maintenance');

  const regResponse = await pageJson(page, `/api/patients/${patient.patient_id}/registration`);
  assert.equal(regResponse.status, 200);
  const registration = regResponse.body as RegistrationPayload;
  assert.equal(registration.recall_plan.kind, 'perio_maintenance');
  assert.equal(registration.recall_plan.interval_months, 3);
});

test('W13-06: posting D4910 5 weeks after SRP warns with 8-week payer interval and payable date and records the warning on the claim', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  const today = await shownDate();
  const fiveWeeksAgo = shiftDate(today, -35);
  const payableOn = shiftDate(fiveWeeksAgo, 56);
  const { patient, officeId } = await registerInsuredPatient(today, true);
  const dentist = await sessionFor(DEMO_USERS.clinician);

  await completeSrpQuadrants(dentist, patient.chart_id, officeId, fiveWeeksAgo, ['upper_right']);

  await openChartFor(DEMO_USERS.hygienist, patient.chart_id);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('perio-maintenance-offer')).toContainText(
    `payable ${shortDate(payableOn)}`,
  );

  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), 'd D4910');
  await expect(page.getByTestId('quick-line-warning')).toContainText('8 weeks');
  await expect(page.getByTestId('quick-line-warning')).toContainText(`payable on ${payableOn}`);
  await page.press('Enter');
  await untilRequestsSettle(page);
  await expect(page.getByTestId('chart-toast')).toContainText('Periodontal maintenance');

  await openClaimsCardFor(DEMO_USERS.billing, patient.patient_id);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), shortDate(today));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText(shortDate(today));
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText('Claim created.');

  await expect(page.getByTestId('claim-line-warning')).toContainText('8 weeks');
  await expect(page.getByTestId('claim-line-warning')).toContainText(`payable on ${payableOn}`);

  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Submit to Delta · PPO on paper?');
  await page.press('Enter');
  await untilRequestsSettle(page);
  await expect(page.getByTestId('claim-line-warning')).toContainText(`payable on ${payableOn}`);
});

test('W13-07: staging Stage III Grade B is visible on chart, treatment plan, and referral letter and stage changes are reportable', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  const today = await shownDate();
  const earlier = shiftDate(today, -90);
  const { patient, fullName, lastName } = await registerInsuredPatient(today, false);
  const hygienist = await sessionFor(DEMO_USERS.hygienist);

  await recordPerioExam(hygienist, patient.chart_id, earlier, [calRange(3, 5, 6, 1)]);

  await openChartFor(DEMO_USERS.clinician, patient.chart_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'r', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Stage');
  await page.press('3');
  await expect(page.getByTestId('menu-title')).toHaveText('Grade');
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Stage and grade');
  await page.press('y');
  await untilRequestsSettle(page);

  await expect(page.getByTestId('perio-card-facts')).toHaveText('Stage III · Grade B');
  await expect(page.getByTestId('plan-perio-diagnosis')).toContainText('Periodontitis Stage III Grade B');
  await expect(page.getByTestId('plan-perio-diagnosis')).toContainText(shortDate(earlier));

  const referralReason = `Perio surgery eval ${letters(4)}`;
  await pressSequence(page, ['Control+Space', 'r', 'q', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Recipient specialist');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), SPECIALIST_NAME);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Referring dentist');
  await page.press('Enter');
  await answer(page, 'Tooth (optional)', '3');
  await answer(page, 'Reason for referral', referralReason);
  await expect(page.getByTestId('menu-title')).toHaveText('Urgency');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Send referral');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toContainText(
    'Periodontitis Stage III Grade B',
  );
  await page.press('y');
  await untilRequestsSettle(page);

  await expect(page.getByTestId('plan-referral')).toContainText('Periodontitis Stage III Grade B');
  const referralsResponse = await pageJson(page, `/api/charts/${patient.chart_id}/referrals`);
  assert.equal(referralsResponse.status, 200);
  const referrals = referralsResponse.body as OutgoingReferralPayload[];
  assert.equal(referrals.length, 1);
  assert.equal(
    referrals[0].perio_diagnosis_summary,
    `Periodontitis Stage III Grade B · diagnosed ${earlier}`,
  );

  await recordPerioExam(hygienist, patient.chart_id, today, [calRange(3, 5, 7, 2)]);
  await openChartFor(DEMO_USERS.clinician, patient.chart_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'r', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Stage');
  await page.press('4');
  await expect(page.getByTestId('menu-title')).toHaveText('Grade');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Stage and grade');
  await page.press('y');
  await untilRequestsSettle(page);

  await pressSequence(page, ['Control+Space', 't', 'g']);
  await expect(page.getByTestId('report-title')).toHaveText('Perio stage changes');
  await expect(page.getByTestId('report-card')).toContainText(lastName);
  const rows = await page.getByTestId('report-row').allTextContents();
  const matchingRow = rows.find((text) => text.includes(lastName));
  assert.ok(matchingRow, `expected report row for ${lastName} in ${JSON.stringify(rows)}`);
  assert.ok(matchingRow.includes('Stage III grade B'), matchingRow);
  assert.ok(matchingRow.includes('Stage IV grade C'), matchingRow);
  assert.ok(fullName.includes(lastName));
});
