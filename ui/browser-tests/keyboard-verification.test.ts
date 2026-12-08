import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AddCoverageRequest,
  ChartCommandResult,
  ChartEstimatePayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  ProcedureCodeCatalogPayload,
  RecordVerificationRequest,
  RegisterPatientRequest,
  RegisteredPatientPayload,
  RegistrationPayload,
} from '../src/lib/api/types.ts';
import {
  ESTIMATE_DISCLAIMER,
  PROMPT_PRINT_ESTIMATE,
  UNCONFIRMED_BENEFITS_WARNING,
  UNCONFIRMED_PRINT_CONFIRM,
} from '../src/lib/menu/estimate.ts';
import {
  NO_COVERAGE_ON_FILE,
  PROMPT_CONFIRM,
  PROMPT_COVERAGE,
  PROMPT_DEDUCTIBLE_REMAINING,
  PROMPT_MAX_REMAINING,
  PROMPT_OUTCOME,
  PROMPT_REFERENCE,
  PROMPT_SOURCE,
  PROMPT_TERMINATED_ON,
  PROMPT_VERIFIED_ON,
} from '../src/lib/menu/verification.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openChartAsClinician, openDayBook, pageJson, signIn } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { confirmWithY } from './notes.ts';
import { COUNT_PRINTS } from './print.ts';

const page = new Browser('prakari-keyboard-verification', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser } = ledgerKit(page);

const DAY_MS = 86_400_000;
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const CROWN = 'DEMO-CRN';
const BUILDUP = 'DEMO-BLD';
const MONTH_NAMES = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
function estimateBasisNote(today: string): string {
  return `Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year from Jan 1, ${today.slice(0, 4)}. The payer's EOB decides.`;
}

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

function shifted(date: string, days: number): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, day) + days * DAY_MS).toISOString().slice(0, 10);
}

async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<{ status: number; body: T }> {
  const response = await pageJson(page, path, init);
  return { status: response.status, body: response.body as T };
}

async function shownDate(): Promise<string> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  return shown;
}

async function registerAdult(): Promise<{ patient: RegisteredPatientPayload; first: string; last: string; fullName: string }> {
  const first = letters(8);
  const last = letters(8);
  const body: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: (await liveBook(page)).office_id,
    person: { first_name: first, last_name: last, birth_date: '1986-07-14', mobile_phone: `555${digits(7)}` },
    responsible_person_id: null,
  };
  const response = await api<RegisteredPatientPayload>('/api/patients', { method: 'POST', body });
  assert.equal(response.status, 201);
  return { patient: response.body, first, last, fullName: `${first} ${last}` };
}

async function catalogPlans(): Promise<InsurancePlanPayload[]> {
  const response = await api<InsurancePlanPayload[]>('/api/insurance-plans');
  assert.equal(response.status, 200);
  return response.body;
}

function planByCarrier(plans: InsurancePlanPayload[], carrier: string, planName?: string): InsurancePlanPayload {
  const found = plans.find((entry) => entry.carrier_name === carrier && (planName === undefined || entry.name === planName));
  assert.ok(found, `missing plan for ${carrier} ${planName ?? ''}`);
  return found;
}

async function makeCurrent(patientId: string): Promise<void> {
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function chooseStep(title: string, key: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await page.press(key);
}

async function openPatientCard(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
}

async function closePatientCard(): Promise<void> {
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
}

async function coverageCardRows(): Promise<Array<{ plan: string; from: string; to: string; verified: string }>> {
  const column = (field: string) =>
    page.locator(`[data-testid="coverage-row"] [data-field="${field}"]`).allTextContents();
  const [plan, from, to, verified] = await Promise.all(['plan', 'from', 'to', 'verified'].map(column));
  return plan.map((_, index) => ({
    plan: plan[index],
    from: from[index],
    to: to[index],
    verified: verified[index],
  }));
}

async function verificationCardRows(): Promise<
  Array<{ plan: string; outcome: string; verified: string; terminated: string; source: string; reference: string }>
> {
  const column = (field: string) =>
    page.locator(`[data-testid="verification-row"] [data-field="${field}"]`).allTextContents();
  const [plan, outcome, verified, terminated, source, reference] = await Promise.all(
    ['plan', 'outcome', 'verified', 'terminated', 'source', 'reference'].map(column),
  );
  return plan.map((_, index) => ({
    plan: plan[index],
    outcome: outcome[index],
    verified: verified[index],
    terminated: terminated[index],
    source: source[index],
    reference: reference[index],
  }));
}

async function verifyByKeys(input: {
  coverageKey: string;
  outcomeKey: 'c' | 'u' | 't';
  verifiedOn: string;
  terminatedOn?: string;
  sourceKey: 'p' | 'o';
  reference: string;
  annualMaxRemaining?: string;
  deductibleRemaining?: string;
  expectedConfirm?: string;
}): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'y']);
  await chooseStep(PROMPT_COVERAGE, input.coverageKey);
  await chooseStep(PROMPT_OUTCOME, input.outcomeKey);
  await typeStep(PROMPT_VERIFIED_ON, input.verifiedOn);
  if (input.outcomeKey === 't') {
    await typeStep(PROMPT_TERMINATED_ON, input.terminatedOn ?? '');
  }
  if (input.outcomeKey === 'c') {
    await typeStep(PROMPT_MAX_REMAINING, input.annualMaxRemaining ?? '');
    await typeStep(PROMPT_DEDUCTIBLE_REMAINING, input.deductibleRemaining ?? '');
  }
  await chooseStep(PROMPT_SOURCE, input.sourceKey);
  await typeStep(PROMPT_REFERENCE, input.reference);
  await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_CONFIRM);
  if (input.expectedConfirm !== undefined) {
    await expect(page.locator('[data-testid="command-menu"] .row').first()).toContainText(input.expectedConfirm);
  }
  await page.press('Enter');
}

async function postedVerifications(
  cursor: number,
): Promise<Array<{ status: number; url: string; request: RecordVerificationRequest }>> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && /\/verifications$/.test(entry.url) && entry.done)
    .map((entry) => ({
      status: entry.status,
      url: entry.url,
      request: JSON.parse(entry.requestBody ?? '{}') as RecordVerificationRequest,
    }));
}

async function waitForVerificationPosts(cursor: number, expectedCount: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await postedVerifications(cursor)).length >= expectedCount) return;
    await delay(50);
  }
  throw new Error(`expected ${expectedCount} verification posts`);
}

type SeededEstimatePatient = {
  firstName: string;
  fullName: string;
  patientId: string;
  chartId: string;
  today: string;
};

async function seedPpoPatientForEstimate(
  memberId: string,
  planItems: Array<{ code: string; tooth: string; phase: number }>,
  planName: { carrier: string; name: string } = { carrier: 'Delta', name: 'PPO 50' },
): Promise<SeededEstimatePatient> {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const today = book.date;
  const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const firstName = letters(9);
  const lastName = letters(8);
  const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: { first_name: firstName, last_name: lastName, birth_date: '1984-03-09', mobile_phone: `555${digits(7)}` },
      responsible_person_id: null,
    },
  });
  assert.equal(registered.status, 201, JSON.stringify(registered.body));
  const plans = await asUser<InsurancePlanPayload[]>(frontDesk, '/api/insurance-plans');
  const plan = planByCarrier(plans.body, planName.carrier, planName.name);
  const coverageBody: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plan.insurance_plan_id,
    subscriber_person_id: registered.body.person_id,
    subscriber_relationship: 'self',
    member_id: memberId,
    group_number: 'GRP-VER',
    ordinal: 'primary',
    effective_from: '2020-01-01',
  };
  const added = await asUser<CoverageAddedPayload>(frontDesk, `/api/patients/${registered.body.patient_id}/coverage`, {
    method: 'POST',
    body: coverageBody,
  });
  assert.equal(added.status, 200, JSON.stringify(added.body));
  const catalog = await asUser<ProcedureCodeCatalogPayload>(
    clinician,
    `/api/charts/${encodeURIComponent(registered.body.chart_id)}/procedure-codes`,
  );
  const items = planItems.map((item) => {
    const found = catalog.body.codes.find((entry) => entry.code === item.code);
    assert.ok(found, `missing code ${item.code}`);
    return {
      procedure_code_id: found.id,
      phase: item.phase,
      target: { numbering_system: 'universal', tooth: item.tooth, surfaces: null, region_kind: null, region: null },
      material: null,
      alloy: null,
    };
  });
  const planned = await asUser<ChartCommandResult>(
    clinician,
    `/api/charts/${encodeURIComponent(registered.body.chart_id)}/commands`,
    {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [{ command: 'plan_items', items }] },
    },
  );
  assert.equal(planned.status, 200, JSON.stringify(planned.body));
  return {
    firstName,
    fullName: `${firstName} ${lastName}`,
    patientId: registered.body.patient_id,
    chartId: registered.body.chart_id,
    today,
  };
}

async function shownEstimateLines(): Promise<string[][]> {
  return (
    await page.evalScript(
      `Array.from(document.querySelectorAll('[data-testid="estimate-line"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    )
  ).result as string[][];
}

test('W5-04: p y records an earlier phone verification and a newer portal verification shown newest-first on Patient details without overwriting history, and a terminated verification ends coverage the day after terminated_on', async () => {
  await signIn(page);
  const { patient, fullName } = await registerAdult();
  const plans = await catalogPlans();
  const plan = planByCarrier(plans, 'Delta', 'PPO 50');
  const today = await shownDate();
  const effectiveFrom = shifted(today, -120);
  const earlierDate = shifted(today, -60);
  const terminatedDate = shifted(today, -10);
  const endedOn = shifted(today, -9);

  const added = await api<CoverageAddedPayload>(`/api/patients/${patient.patient_id}/coverage`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      insurance_plan_id: plan.insurance_plan_id,
      subscriber_person_id: patient.person_id,
      subscriber_relationship: 'self',
      member_id: 'MB-W504',
      group_number: 'GRP-504',
      ordinal: 'primary',
      effective_from: effectiveFrom,
    } satisfies AddCoverageRequest,
  });
  assert.equal(added.status, 200);

  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 'c',
    verifiedOn: earlierDate,
    sourceKey: 'p',
    reference: 'CALL-501',
    expectedConfirm: `Record benefits confirmed for ${fullName} · Delta · PPO 50 · verified ${earlierDate} · phone · ref CALL-501?`,
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${fullName}.`);

  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 'c',
    verifiedOn: '',
    sourceKey: 'o',
    reference: 'PORTAL-802',
    expectedConfirm: `Record benefits confirmed for ${fullName} · Delta · PPO 50 · verified ${today} · portal · ref PORTAL-802?`,
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${fullName}.`);

  await openPatientCard();
  assert.deepEqual(await coverageCardRows(), [
    {
      plan: 'Delta · PPO 50',
      from: effectiveFrom,
      to: '—',
      verified: `Verified ${today}`,
    },
  ]);
  await expect(page.getByTestId('patient-card-verifications')).toBeVisible();
  assert.deepEqual(await verificationCardRows(), [
    {
      plan: 'Delta · PPO 50',
      outcome: 'Benefits confirmed',
      verified: today,
      terminated: '—',
      source: 'Portal',
      reference: 'PORTAL-802',
    },
    {
      plan: 'Delta · PPO 50',
      outcome: 'Benefits confirmed',
      verified: earlierDate,
      terminated: '—',
      source: 'Phone',
      reference: 'CALL-501',
    },
  ]);
  await closePatientCard();

  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 't',
    verifiedOn: '',
    terminatedOn: terminatedDate,
    sourceKey: 'o',
    reference: 'TERM-903',
    expectedConfirm: `Record terminated for ${fullName} · Delta · PPO 50 · verified ${today} · terminated ${terminatedDate} (coverage ends next day) · portal · ref TERM-903?`,
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${fullName}.`);
  await waitForVerificationPosts(cursor, 3);

  const posts = await postedVerifications(cursor);
  assert.deepEqual(
    posts.map((post) => [post.status, post.request.outcome, post.request.verified_on, post.request.terminated_on, post.request.source, post.request.reference]),
    [
      [200, 'benefits_confirmed', earlierDate, null, 'phone', 'CALL-501'],
      [200, 'benefits_confirmed', today, null, 'portal', 'PORTAL-802'],
      [200, 'terminated', today, terminatedDate, 'portal', 'TERM-903'],
    ],
  );

  await openPatientCard();
  assert.deepEqual(await coverageCardRows(), [
    {
      plan: 'Delta · PPO 50',
      from: effectiveFrom,
      to: endedOn,
      verified: `Terminated ${terminatedDate}`,
    },
  ]);
  assert.deepEqual(await verificationCardRows(), [
    {
      plan: 'Delta · PPO 50',
      outcome: 'Terminated',
      verified: today,
      terminated: terminatedDate,
      source: 'Portal',
      reference: 'TERM-903',
    },
    {
      plan: 'Delta · PPO 50',
      outcome: 'Benefits confirmed',
      verified: today,
      terminated: '—',
      source: 'Portal',
      reference: 'PORTAL-802',
    },
    {
      plan: 'Delta · PPO 50',
      outcome: 'Benefits confirmed',
      verified: earlierDate,
      terminated: '—',
      source: 'Phone',
      reference: 'CALL-501',
    },
  ]);
  await closePatientCard();
});

test('W5-02: unverified and benefits-not-confirmed coverage warns on EstimateCard and gates p Print behind confirmation, while confirming benefits via p y clears the warning and prints directly', async () => {
  const patient = await seedPpoPatientForEstimate('MB-W502', [{ code: CROWN, tooth: '14', phase: 1 }]);
  await openChartAsClinician(page, patient.firstName);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-coverage')).toHaveText('Primary · Delta · PPO 50 · Member MB-W502 · Not verified');
  await expect(page.getByTestId('estimate-unconfirmed-warning')).toHaveText(UNCONFIRMED_BENEFITS_WARNING);

  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_PRINT_ESTIMATE);
  await expect(page.locator('[data-testid="command-menu"] .row').first()).toContainText(UNCONFIRMED_PRINT_CONFIRM);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await page.evalScript('globalThis.__printed')).result, 0);

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 'u',
    verifiedOn: '',
    sourceKey: 'p',
    reference: 'GAP-502',
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${patient.fullName}.`);

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-coverage')).toHaveText(
    `Primary · Delta · PPO 50 · Member MB-W502 · Benefits not confirmed (${patient.today})`,
  );
  await expect(page.getByTestId('estimate-unconfirmed-warning')).toHaveText(UNCONFIRMED_BENEFITS_WARNING);

  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_PRINT_ESTIMATE);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await page.evalScript('globalThis.__printed')).result, 0);

  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_PRINT_ESTIMATE);
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);

  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 'c',
    verifiedOn: '',
    sourceKey: 'o',
    reference: 'CONF-502',
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${patient.fullName}.`);

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-coverage')).toHaveText(
    `Primary · Delta · PPO 50 · Member MB-W502 · Verified ${patient.today}`,
  );
  await expect(page.getByTestId('estimate-unconfirmed-warning')).toHaveCount(0);

  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);
});

test('W1-09: adding a new primary plan via p i ends the prior plan and verifying the new plan via p y records verification on the new plan while keeping the ended plan intact', async () => {
  await signIn(page);
  const { patient, fullName } = await registerAdult();
  const plans = await catalogPlans();
  const earlierPlan = planByCarrier(plans, 'MetLife');
  const laterPlan = planByCarrier(plans, 'Guardian');
  await makeCurrent(patient.patient_id);
  const today = await shownDate();
  const earlierFrom = shifted(today, -90);
  const laterFrom = shifted(today, -30);
  await page.startKeyboardOnly();

  const addPlan = async (plan: InsurancePlanPayload, member: string, fromInput: string) => {
    await pressSequence(page, ['Control+Space', 'p', 'i']);
    await typeStep('Insurance plan', `${plan.carrier_name} · ${plan.name}`);
    await chooseStep('Subscriber', 's');
    await typeStep('Member id (Enter to skip)', member);
    await typeStep('Group number (Enter to skip)', '');
    await typeStep('Effective from', fromInput);
    await chooseStep('Order', 'p');
    await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');
  };

  await addPlan(earlierPlan, 'MET-OLD', '-90d');
  await addPlan(laterPlan, 'GRD-NEW', '-30d');

  await pressSequence(page, ['Control+Space', 'p', 'y']);
  await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_COVERAGE);
  const options = await page.locator('[data-testid="command-menu"] .row').allTextContents();
  assert.equal(options.length, 2);
  assert.ok(options[0].includes(`${laterPlan.carrier_name} · ${laterPlan.name}`), options[0]);
  assert.ok(options[0].includes(`active from ${laterFrom}`), options[0]);
  assert.ok(options[1].includes(`${earlierPlan.carrier_name} · ${earlierPlan.name}`), options[1]);
  assert.ok(options[1].includes(`ended ${laterFrom}`), options[1]);

  await page.press('1');
  await chooseStep(PROMPT_OUTCOME, 'c');
  await typeStep(PROMPT_VERIFIED_ON, '');
  await typeStep(PROMPT_MAX_REMAINING, '');
  await typeStep(PROMPT_DEDUCTIBLE_REMAINING, '');
  await chooseStep(PROMPT_SOURCE, 'o');
  await typeStep(PROMPT_REFERENCE, 'GRD-CHECK-1');
  await expect(page.getByTestId('menu-title')).toHaveText(PROMPT_CONFIRM);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${fullName}.`);

  await openPatientCard();
  assert.deepEqual(await coverageCardRows(), [
    {
      plan: `${earlierPlan.carrier_name} · ${earlierPlan.name}`,
      from: earlierFrom,
      to: laterFrom,
      verified: 'Not verified',
    },
    {
      plan: `${laterPlan.carrier_name} · ${laterPlan.name}`,
      from: laterFrom,
      to: '—',
      verified: `Verified ${today}`,
    },
  ]);
  assert.deepEqual(await verificationCardRows(), [
    {
      plan: `${laterPlan.carrier_name} · ${laterPlan.name}`,
      outcome: 'Benefits confirmed',
      verified: today,
      terminated: '—',
      source: 'Portal',
      reference: 'GRD-CHECK-1',
    },
  ]);

  const stored = (await api<RegistrationPayload>(`/api/patients/${patient.patient_id}/registration`)).body;
  assert.equal(stored.coverage[0].verifications.length, 0);
  assert.equal(stored.coverage[1].verifications.length, 1);
  assert.equal(stored.coverage[1].verifications[0].reference, 'GRD-CHECK-1');
  await closePatientCard();
});

test('W10-01: EstimateCard shows practice fee, write-off, insurance estimate, patient portion, basis, and when benefits were verified', async () => {
  const patient = await seedPpoPatientForEstimate('MB-W1001', [
    { code: BUILDUP, tooth: '14', phase: 2 },
    { code: CROWN, tooth: '14', phase: 1 },
  ]);
  await openChartAsClinician(page, patient.firstName);
  await page.startKeyboardOnly();

  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 'c',
    verifiedOn: '',
    sourceKey: 'o',
    reference: 'W1001-PORTAL',
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${patient.fullName}.`);

  const live = (await pageJson(page, `/api/charts/${encodeURIComponent(patient.chartId)}/estimate`)).body as ChartEstimatePayload;
  assert.equal(live.coverages[0].verified_on, patient.today);
  assert.equal(live.coverages[0].verification_outcome, 'benefits_confirmed');

  await pressSequence(page, ['Control+Space', 'p', 't']);
  await expect(page.getByTestId('estimate-card')).toBeVisible();
  await expect(page.getByTestId('estimate-coverage')).toHaveText(
    `Primary · Delta · PPO 50 · Member MB-W1001 · Verified ${patient.today}`,
  );
  await expect(page.getByTestId('estimate-unconfirmed-warning')).toHaveCount(0);
  assert.deepEqual(await shownEstimateLines(), [
    ['DEMO-CRN · #14 · Crown', '$1450.00', '$1180.00', '$270.00', '$590.00', '$590.00'],
    ['DEMO-BLD · #14 · Core buildup', '$350.00', '$285.00', '$65.00', '$142.50', '$142.50'],
  ]);
  assert.deepEqual(await page.locator('[data-testid="estimate-totals"] td').allTextContents(), [
    'Total',
    '$1800.00',
    '$1465.00',
    '$335.00',
    '$732.50',
    '$732.50',
  ]);
  await expect(page.getByTestId('estimate-basis')).toHaveText(estimateBasisNote(patient.today));
  await expect(page.getByTestId('estimate-disclaimer')).toHaveText(ESTIMATE_DISCLAIMER);

  await page.press('Escape');
  await expect(page.getByTestId('estimate-card')).toHaveCount(0);
});

async function phaseEstimates(): Promise<string[]> {
  return page.locator('[data-testid="plan-phase-estimate"]').allTextContents();
}

test('W11-02: p y records what is left of the annual maximum, r w dates phase 3 after the benefit year renews, and the plan card shows insurance, write-off and patient per phase with what happens to the later phases', async () => {
  const patient = await seedPpoPatientForEstimate(
    'MB-W1102',
    [
      { code: CROWN, tooth: '3', phase: 1 },
      { code: BUILDUP, tooth: '3', phase: 2 },
      { code: CROWN, tooth: '14', phase: 3 },
      { code: CROWN, tooth: '15', phase: 3 },
      { code: BUILDUP, tooth: '14', phase: 3 },
    ],
    { carrier: 'Delta', name: 'PPO 80 Max' },
  );
  const year = Number(patient.today.slice(0, 4));
  const renews = `Jan 1, ${year + 1}`;
  await openChartAsClinician(page, patient.firstName);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('plan-phase')).toHaveCount(3);

  assert.deepEqual(await phaseEstimates(), [
    'Insurance $904 · Write-off $270 · Patient $276',
    'Insurance $228 · Write-off $65 · Patient $57',
    'Insurance $368 · Write-off $605 · Patient $2,277',
  ]);
  await expect(page.getByTestId('plan-max-note')).toHaveText('The annual maximum runs out in phase 3.');

  const verifyCursor = await page.fetchCursor();
  await verifyByKeys({
    coverageKey: '1',
    outcomeKey: 'c',
    verifiedOn: '',
    annualMaxRemaining: '150',
    deductibleRemaining: '0',
    sourceKey: 'p',
    reference: 'W1102-CALL',
    expectedConfirm: `Record benefits confirmed for ${patient.fullName} · Delta · PPO 80 Max · verified ${patient.today} · annual maximum remaining $150.00 · deductible remaining $0.00 · phone · ref W1102-CALL?`,
  });
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded verification for ${patient.fullName}.`);
  await waitForVerificationPosts(verifyCursor, 1);
  const [posted] = await postedVerifications(verifyCursor);
  assert.equal(posted.request.annual_max_remaining_cents, 15000);
  assert.equal(posted.request.deductible_remaining_cents, 0);

  await expect(page.getByTestId('plan-phase-estimate').nth(0)).toHaveText('Insurance $150 · Write-off $270 · Patient $1,030');
  assert.deepEqual(await phaseEstimates(), [
    'Insurance $150 · Write-off $270 · Patient $1,030',
    'Insurance $0 · Write-off $65 · Patient $285',
    'Insurance $0 · Write-off $605 · Patient $2,645',
  ]);
  await expect(page.getByTestId('plan-max-note')).toHaveText(
    `The annual maximum runs out in phase 1. Phases 2 and 3 are estimated with no insurance payment until the benefit year renews on ${renews}.`,
  );

  await pressSequence(page, ['Control+k', 'r', 'w']);
  await chooseStep('Phase for target date', '3');
  await typeStep('Target date (Enter to clear)', `${year + 1}-01-15`);
  await confirmWithY(page, 'Phase date', `Set the phase 3 target to ${MONTH_NAMES[0]} 15, ${year + 1} for ${patient.fullName}?`);
  await expect(page.getByTestId('plan-phase').nth(2)).toHaveText(`Phase 3 · $3,250 · target Jan 15, ${year + 1}`);
  await expect(page.getByTestId('plan-phase-estimate').nth(2)).toHaveText('Insurance $1,500 · Write-off $605 · Patient $1,145');
  assert.deepEqual(await phaseEstimates(), [
    'Insurance $150 · Write-off $270 · Patient $1,030',
    'Insurance $0 · Write-off $65 · Patient $285',
    'Insurance $1,500 · Write-off $605 · Patient $1,145',
  ]);
  await expect(page.getByTestId('plan-max-note')).toHaveText(
    `The annual maximum runs out in phase 1. Phase 2 is estimated with no insurance payment until the benefit year renews on ${renews}. Phase 3 is targeted after ${renews} and is estimated against that benefit year's maximum.`,
  );
});

test('p y refuses cleanly with no coverage on file and is dimmed naming patient.edit without the permission', async () => {
  await signIn(page);
  const { patient } = await registerAdult();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await pressSequence(page, ['Control+Space', 'p', 'y']);
  await expect(page.getByTestId('registration-toast')).toHaveText(NO_COVERAGE_ON_FILE);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.deepEqual(await postedVerifications(cursor), []);

  await page.reset();
  await page.signInAs(DEMO_USERS.owner);
  await page.open('/');
  await page.startKeyboardOnly();
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'Marisol');
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');

  const row = page.getByTestId('menu-row-patient.verify_coverage');
  await expect(row).toBeVisible();
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs patient editing access');
  const deniedCursor = await page.fetchCursor();
  await page.press('y');
  await untilRequestsSettle(page);
  assert.deepEqual(
    (await page.fetchLog()).slice(deniedCursor).filter((entry) => /registration|verifications/.test(entry.url)),
    [],
  );
});
