import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AddCoverageRequest,
  ChartSummaryPayload,
  CoverageAddedPayload,
  InsurancePlanPayload,
  OpenPlannedItemPayload,
  PatientClaimsPayload,
  RecordPredeterminationRequest,
  RegisterPatientRequest,
  RegisteredPatientPayload,
  RegistrationPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, differentId, openChartAsClinician, openMarisolAsClinician, pageJson, signIn, signInClinician } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-keyboard-insurance', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const ADULT_BIRTH = '1984-03-09';
const MINOR_AGE_YEARS = 9;
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const GUARDIAN_LABEL = 'Guardian — signs consent, gets reminders';
const DAY_MS = 86_400_000;
const COVERAGE_POST_WAIT_MS = waitDeadline();
const POLL_MS = 50;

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

async function registerThroughApi(input: {
  first: string;
  last: string;
  birth: string;
  responsible?: string | null;
}): Promise<RegisteredPatientPayload> {
  const body: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: (await liveBook(page)).office_id,
    person: { first_name: input.first, last_name: input.last, birth_date: input.birth, mobile_phone: `555${digits(7)}` },
    responsible_person_id: input.responsible ?? null,
  };
  const response = await api<RegisteredPatientPayload>('/api/patients', { method: 'POST', body });
  assert.equal(response.status, 201);
  return response.body;
}

async function registrationOf(patientId: string): Promise<RegistrationPayload> {
  const response = await api<RegistrationPayload>(`/api/patients/${patientId}/registration`);
  assert.equal(response.status, 200);
  return response.body;
}

async function plans(): Promise<InsurancePlanPayload[]> {
  const response = await api<InsurancePlanPayload[]>('/api/insurance-plans');
  assert.equal(response.status, 200);
  assert.ok(response.body.length >= 2);
  return response.body;
}

function planOf(catalog: InsurancePlanPayload[], carrier: string): InsurancePlanPayload {
  const plan = catalog.find((entry) => entry.carrier_name === carrier);
  assert.ok(plan, `no ${carrier} plan in the demo`);
  return plan;
}

function labelOf(plan: InsurancePlanPayload): string {
  return `${plan.carrier_name} · ${plan.name}`;
}

async function makeCurrent(patientId: string): Promise<void> {
  await page.open(`/#patient=${patientId}`);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
}

async function registeredAdult(): Promise<{ patient: RegisteredPatientPayload; first: string; last: string }> {
  const first = letters(7);
  const last = letters(8);
  const patient = await registerThroughApi({ first, last, birth: ADULT_BIRTH });
  return { patient, first, last };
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

type PlanAnswers = {
  plan: InsurancePlanPayload;
  order: 'p' | 's';
  member: string;
  group: string;
  from: string;
};

async function startInsurance(): Promise<void> {
  await page.press('Control+Space');
  await page.press('p');
  await page.press('i');
}

async function pickPlan(answers: PlanAnswers): Promise<void> {
  await startInsurance();
  await typeStep('Insurance plan', labelOf(answers.plan));
}

async function finishCoverage(answers: PlanAnswers): Promise<void> {
  await typeStep('Member id (Enter to skip)', answers.member);
  await typeStep('Group number (Enter to skip)', answers.group);
  await typeStep('Effective from', answers.from);
  await chooseStep('Order', answers.order);
}

async function addForSelf(answers: PlanAnswers): Promise<void> {
  await pickPlan(answers);
  await chooseStep('Subscriber', 's');
  await finishCoverage(answers);
}

async function addForNewSpouse(answers: PlanAnswers, spouseFirst: string, last: string): Promise<void> {
  await pickPlan(answers);
  await chooseStep('Subscriber', 'n');
  await typeStep('New person name', `${spouseFirst} ${last}`);
  await typeStep('New person mobile', '');
  await chooseStep('Relationship to the subscriber', 's');
  await finishCoverage(answers);
}

async function postedCoverage(cursor: number): Promise<Array<{ status: number; request: AddCoverageRequest; response: unknown }>> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && /\/api\/patients\/[^/]+\/coverage$/.test(entry.url) && entry.done)
    .map((entry) => ({
      status: entry.status,
      request: JSON.parse(entry.requestBody ?? '{}') as AddCoverageRequest,
      response: JSON.parse(entry.responseBody) as unknown,
    }));
}

async function postedCoverageCount(cursor: number, count: number): Promise<Awaited<ReturnType<typeof postedCoverage>>> {
  const deadline = Date.now() + COVERAGE_POST_WAIT_MS;
  while (Date.now() < deadline) {
    const posts = await postedCoverage(cursor);
    if (posts.length >= count) return posts;
    await delay(POLL_MS);
  }
  return postedCoverage(cursor);
}

async function openCard(): Promise<void> {
  await page.press('Control+Space');
  await page.press('p');
  await page.press('d');
  await expect(page.getByTestId('patient-card')).toBeVisible();
}

async function closeCard(): Promise<void> {
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
}

type CardRow = {
  plan: string;
  order: string;
  subscriber: string;
  relationship: string;
  member: string;
  group: string;
  from: string;
  to: string;
};

async function cardRows(): Promise<CardRow[]> {
  const column = (field: string) =>
    page.locator(`[data-testid="coverage-row"] [data-field="${field}"]`).allTextContents();
  const [plan, order, subscriber, relationship, member, group, from, to] = await Promise.all(
    ['plan', 'order', 'subscriber', 'relationship', 'member', 'group', 'from', 'to'].map(column),
  );
  return plan.map((_, index) => ({
    plan: plan[index],
    order: order[index],
    subscriber: subscriber[index],
    relationship: relationship[index],
    member: member[index],
    group: group[index],
    from: from[index],
    to: to[index],
  }));
}

test('the front desk adds a primary and a secondary plan by keys, is asked the order both times, and the card shows member, group and relationship', async () => {
  await signIn(page);
  const { patient, first, last } = await registeredAdult();
  const catalog = await plans();
  const primaryPlan = planOf(catalog, 'Delta');
  const secondaryPlan = planOf(catalog, 'Aetna');
  const spouseFirst = letters(6);
  const primaryMember = `M${digits(6)}`;
  const primaryGroup = `G${digits(4)}`;
  const secondaryMember = `S${digits(6)}`;
  await makeCurrent(patient.patient_id);
  const today = await shownDate();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await pickPlan({ plan: primaryPlan, order: 'p', member: '', group: '', from: '' });
  await chooseStep('Subscriber', 's');
  await expect(page.getByTestId('menu-title')).toHaveText('Member id (Enter to skip)');
  await typeStep('Member id (Enter to skip)', primaryMember);
  await typeStep('Group number (Enter to skip)', primaryGroup);
  await typeStep('Effective from', 'today');
  await chooseStep('Order', 'p');
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');

  await addForNewSpouse(
    { plan: secondaryPlan, order: 's', member: secondaryMember, group: '', from: 'today' },
    spouseFirst,
    last,
  );
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');

  const posts = await postedCoverage(cursor);
  assert.deepEqual(posts.map((post) => post.status), [200, 200]);
  assert.deepEqual(posts.map((post) => post.request.ordinal), ['primary', 'secondary']);
  assert.deepEqual(posts.map((post) => post.request.subscriber_relationship), ['self', 'spouse']);
  assert.equal(posts[0].request.subscriber_person_id, patient.person_id);
  assert.notEqual(posts[1].request.subscriber_person_id, patient.person_id);
  assert.deepEqual(posts.map((post) => post.request.effective_from), [today, today]);
  assert.notEqual((posts[0].response as CoverageAddedPayload).coverage_id, (posts[1].response as CoverageAddedPayload).coverage_id);

  await openCard();
  await expect(page.getByTestId('patient-card-name')).toHaveText(`${first} ${last}`);
  assert.deepEqual(await cardRows(), [
    {
      plan: labelOf(primaryPlan),
      order: 'Primary',
      subscriber: `${first} ${last}`,
      relationship: 'Self',
      member: primaryMember,
      group: primaryGroup,
      from: today,
      to: '—',
    },
    {
      plan: labelOf(secondaryPlan),
      order: 'Secondary',
      subscriber: `${spouseFirst} ${last}`,
      relationship: 'Spouse',
      member: secondaryMember,
      group: '—',
      from: today,
      to: '—',
    },
  ]);
  const stored = await registrationOf(patient.patient_id);
  assert.deepEqual(
    stored.coverage.map((row) => [row.ordinal, row.member_id, row.group_number, row.subscriber_relationship]),
    [
      ['primary', primaryMember, primaryGroup, 'self'],
      ['secondary', secondaryMember, null, 'spouse'],
    ],
  );
  await closeCard();
});

test('a new primary plan with a later effective date ends the earlier row at the new start and the card shows both with their dates', async () => {
  await signIn(page);
  const { patient, first, last } = await registeredAdult();
  const catalog = await plans();
  const earlier = planOf(catalog, 'MetLife');
  const later = planOf(catalog, 'Guardian');
  await makeCurrent(patient.patient_id);
  const today = await shownDate();
  const earlierFrom = shifted(today, -90);
  const laterFrom = shifted(today, -30);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await addForSelf({ plan: earlier, order: 'p', member: 'OLD1', group: 'OG1', from: '-90d' });
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');
  await addForSelf({ plan: later, order: 'p', member: 'NEW2', group: 'NG2', from: '-30d' });
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');

  const posts = await postedCoverage(cursor);
  assert.deepEqual(posts.map((post) => post.status), [200, 200]);
  assert.deepEqual(posts.map((post) => post.request.effective_from), [earlierFrom, laterFrom]);
  assert.deepEqual(posts.map((post) => post.request.ordinal), ['primary', 'primary']);
  const earlierCoverageId = (posts[0].response as CoverageAddedPayload).coverage_id;

  await openCard();
  assert.equal(await page.locator('[data-testid="coverage-row"]').first().attribute('data-coverage-id'), earlierCoverageId);
  assert.deepEqual(await cardRows(), [
    {
      plan: labelOf(earlier),
      order: 'Primary',
      subscriber: `${first} ${last}`,
      relationship: 'Self',
      member: 'OLD1',
      group: 'OG1',
      from: earlierFrom,
      to: laterFrom,
    },
    {
      plan: labelOf(later),
      order: 'Primary',
      subscriber: `${first} ${last}`,
      relationship: 'Self',
      member: 'NEW2',
      group: 'NG2',
      from: laterFrom,
      to: '—',
    },
  ]);
  await closeCard();
});

test('a primary plan dated before the open primary row is refused with the server message and the card is unchanged', async () => {
  await signIn(page);
  const { patient } = await registeredAdult();
  const catalog = await plans();
  const first = planOf(catalog, 'Delta');
  const second = planOf(catalog, 'Cigna');
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();

  await addForSelf({ plan: first, order: 'p', member: '', group: '', from: '-30d' });
  await expect(page.getByTestId('registration-toast')).toHaveText('Added insurance coverage.');
  await addForSelf({ plan: second, order: 'p', member: '', group: '', from: '-90d' });

  const posts = await postedCoverageCount(cursor, 2);
  assert.deepEqual(posts.map((post) => post.status), [200, 409]);
  const refusal = posts[1].response as { error: string; message: string };
  assert.equal(refusal.error, 'coverage_overlaps');
  await expect(page.getByTestId('registration-toast')).toHaveText(refusal.message);
  await openCard();
  assert.equal((await cardRows()).length, 1);
  await closeCard();
});

test('the card for a minor registered under a guardian labels the guardian as signing consent and getting reminders', async () => {
  await signIn(page);
  const guardian = await registeredAdult();
  const first = letters(7);
  const shown = await shownDate();
  const birth = `${Number(shown.slice(0, 4)) - MINOR_AGE_YEARS}-06-15`;
  const minor = await registerThroughApi({ first, last: guardian.last, birth, responsible: guardian.patient.person_id });
  await makeCurrent(minor.patient_id);
  await page.startKeyboardOnly();

  await openCard();
  await expect(page.getByTestId('patient-card-name')).toHaveText(`${first} ${guardian.last}`);
  await expect(page.getByTestId('patient-card-birth')).toHaveText(birth);
  await expect(page.getByTestId('patient-card-responsible-name')).toHaveText(`${guardian.first} ${guardian.last}`);
  await expect(page.getByTestId('patient-card-responsible-role')).toHaveText(GUARDIAN_LABEL);
  const guardianMobile = (await registrationOf(guardian.patient.patient_id)).mobile_phone;
  assert.ok(guardianMobile);
  await expect(page.getByTestId('patient-card-responsible-mobile')).toHaveText(
    `${guardianMobile.slice(0, 3)}-${guardianMobile.slice(3, 6)}-${guardianMobile.slice(6)}`,
  );
  await expect(page.getByTestId('patient-card-no-coverage')).toHaveText('No coverage on file.');
  await closeCard();
});

test('the card for an adult labels the patient as their own responsible party', async () => {
  await signIn(page);
  const { patient, first, last } = await registeredAdult();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();

  await openCard();
  await expect(page.getByTestId('patient-card-responsible-name')).toHaveText(`${first} ${last}`);
  await expect(page.getByTestId('patient-card-responsible-role')).toHaveText('Self');
  await closeCard();
});

test('insurance and details are disabled with the reason until a patient is current', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await page.press('p');
  await expect(page.getByTestId('menu-reason-patient.insurance')).toHaveText('Find a patient first');
  await expect(page.getByTestId('menu-reason-patient.details')).toHaveText('Find a patient first');
  const cursor = await page.fetchCursor();
  await page.press('i');
  await page.press('d');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => /insurance-plans|registration/.test(entry.url)),
    [],
  );
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
});

test('billing, which holds no chart permission, opens the card from the registration alone and the chart is never read', async () => {
  await page.signInAs(DEMO_USERS.billing);
  await page.open('/');
  await expect(page.getByTestId('date-label')).toBeVisible();
  const permissions = await api<{ held: string[] }>(`/api/permissions?office_id=${(await liveBook(page)).office_id}`);
  assert.equal(permissions.status, 200);
  assert.equal(permissions.body.held.includes('patient.view'), true);
  assert.equal(permissions.body.held.includes('chart.view'), false);
  const { patient, first, last } = await registeredAdult();
  await makeCurrent(patient.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await openCard();
  await expect(page.getByTestId('patient-card-name')).toHaveText(`${first} ${last}`);
  const urls = (await page.fetchLog()).slice(cursor).map((entry) => entry.url);
  assert.deepEqual([...urls].sort(), [
    `/api/patients/${patient.patient_id}/forms`,
    `/api/patients/${patient.patient_id}/registration`,
    `/api/patients/${patient.patient_id}/tasks`,
  ]);
  assert.equal(urls.some((url) => url.startsWith('/api/charts/')), false);
  await closeCard();
});

const MARISOL = 'Marisol Vega';
const NO_COVERAGE_PATIENT = 'Owen Mbeki';
const NO_COVERAGE_SENTENCE = 'No insurance coverage is in force.';
const NUMBER_REQUIRED_SENTENCE = 'Enter the number the carrier gave this predetermination.';
const FAR_EXPIRY = '2099-05-11';
const FAR_EXPIRY_TEXT = 'May 11, 2099';
const LONG_PAST_EXPIRY = '2020-01-02';
const LONG_PAST_EXPIRY_TEXT = 'Jan 2, 2020';

function numberOf(): string {
  return `PD${digits(6)}`;
}

async function personNamed(query: string): Promise<{ patient_id: string; chart_id: string }> {
  const response = await api<Array<{ display_name: string; patient_id: string | null; chart_id: string | null }>>(
    `/api/people?q=${encodeURIComponent(query)}`,
  );
  const match = response.body.find((person) => person.display_name.startsWith(query));
  assert.ok(match?.patient_id);
  assert.ok(match.chart_id);
  return { patient_id: match.patient_id, chart_id: match.chart_id };
}

async function openItems(chartId: string): Promise<OpenPlannedItemPayload[]> {
  const response = await api<OpenPlannedItemPayload[]>(`/api/charts/${chartId}/planned-items`);
  assert.equal(response.status, 200);
  return response.body;
}

async function summaryOf(chartId: string): Promise<ChartSummaryPayload> {
  const response = await api<ChartSummaryPayload>(`/api/charts/${chartId}/summary`);
  assert.equal(response.status, 200);
  return response.body;
}

async function coverageIdOf(patientId: string): Promise<string> {
  const response = await api<PatientClaimsPayload>(`/api/patients/${patientId}/claims`);
  assert.equal(response.status, 200);
  assert.ok(response.body.coverages.length > 0);
  return response.body.coverages[0].coverage_id;
}

async function recordBySideDoor(patientId: string, body: Omit<RecordPredeterminationRequest, 'idempotency_key'>): Promise<void> {
  const response = await api(`/api/patients/${patientId}/predeterminations`, {
    method: 'POST',
    body: { ...body, idempotency_key: crypto.randomUUID() },
  });
  assert.equal(response.status, 200);
}

type PostedPredetermination = { status: number; request: RecordPredeterminationRequest };

async function postedPredeterminations(cursor: number): Promise<PostedPredetermination[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && /\/predeterminations$/.test(entry.url) && entry.done)
    .map((entry) => ({
      status: entry.status,
      request: JSON.parse(entry.requestBody ?? '{}') as RecordPredeterminationRequest,
    }));
}

async function predeterminationKeys(positions: number[], number: string, approved: string, expires: string, sentence: string): Promise<void> {
  await pressSequence(page, ['Control+k', 'p', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveText('Items covered');
  for (const position of positions) await page.press(String(position));
  await page.press('Enter');
  await answer(page, 'Predetermination number', number);
  await answer(page, 'Approved amount', approved);
  await answer(page, 'Expires on', expires);
  await confirmWithY(page, 'Record predetermination', sentence);
}

test('a dentist records a predetermination for two plan items by keys and the Plan card shows its number, item count, approved amount and expiry without a reload', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const { patient_id: patientId, chart_id: chartId } = await personNamed(MARISOL);
  const items = await openItems(chartId);
  assert.ok(items.length >= 2);
  const number = numberOf();
  const coverageId = await coverageIdOf(patientId);
  const cursor = await page.fetchCursor();
  await predeterminationKeys(
    [1, 2],
    number,
    '944',
    FAR_EXPIRY,
    `Record predetermination ${number} for ${MARISOL}: 2 items, approved $944, expires ${FAR_EXPIRY_TEXT}?`,
  );
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded predetermination ${number} for ${MARISOL}.`);
  await expect(page.getByTestId('plan-footer')).toContainText(
    `Predetermination ${number} · 2 items · approved $944 · expires ${FAR_EXPIRY_TEXT}`,
  );
  const posts = await postedPredeterminations(cursor);
  assert.deepEqual(posts.map((post) => post.status), [200]);
  assert.deepEqual(
    { ...posts[0].request, idempotency_key: '' },
    {
      idempotency_key: '',
      coverage_id: coverageId,
      plan_item_ids: [items[0].plan_item_id, items[1].plan_item_id],
      number,
      approved_cents: 94400,
      expires_on: FAR_EXPIRY,
    },
  );
  const stored = (await summaryOf(chartId)).predeterminations.find((row) => row.number === number);
  assert.deepEqual([stored?.approved_cents, stored?.expires_on, stored?.expired], [94400, FAR_EXPIRY, false]);
});

test('a predetermination recorded with a past expiry shows as a warning line without the amount', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const { chart_id: chartId } = await personNamed(MARISOL);
  const items = await openItems(chartId);
  assert.ok(items.length >= 3);
  const number = numberOf();
  await predeterminationKeys(
    [3],
    number,
    '500',
    LONG_PAST_EXPIRY,
    `Record predetermination ${number} for ${MARISOL}: 1 item, approved $500, expires ${LONG_PAST_EXPIRY_TEXT}?`,
  );
  await expect(page.getByTestId('registration-toast')).toHaveText(`Recorded predetermination ${number} for ${MARISOL}.`);
  const stored = (await summaryOf(chartId)).predeterminations.find((row) => row.number === number);
  assert.ok(stored);
  const line = page.locator(`[data-testid="plan-footer"] li[data-key="predetermination-${stored.id}"]`);
  await expect(line).toHaveText(`Predetermination ${number} expired ${LONG_PAST_EXPIRY_TEXT}`);
  await expect(line).toHaveAttribute('data-warning', 'true');
  assert.deepEqual([stored?.expired, stored?.expires_on], [true, LONG_PAST_EXPIRY]);
});

test('a later predetermination for the same item replaces the earlier one on the card', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const { patient_id: patientId, chart_id: chartId } = await personNamed(MARISOL);
  const items = await openItems(chartId);
  assert.ok(items.length >= 1);
  const coverageId = await coverageIdOf(patientId);
  const earlier = numberOf();
  const later = numberOf();
  await recordBySideDoor(patientId, {
    coverage_id: coverageId,
    plan_item_ids: [items[0].plan_item_id],
    number: earlier,
    approved_cents: 10000,
    expires_on: FAR_EXPIRY,
  });
  await page.reload();
  await expect(page.getByTestId('plan-footer')).toContainText(`Predetermination ${earlier} · 1 item · approved $100`);
  await predeterminationKeys(
    [1],
    later,
    '120',
    FAR_EXPIRY,
    `Record predetermination ${later} for ${MARISOL}: 1 item, approved $120, expires ${FAR_EXPIRY_TEXT}?`,
  );
  await expect(page.getByTestId('plan-footer')).toContainText(`Predetermination ${later} · 1 item · approved $120`);
  await expect(page.getByTestId('plan-footer')).not.toContainText(earlier);
  const numbers = (await summaryOf(chartId)).predeterminations.map((row) => row.number);
  assert.equal(numbers.includes(later), true);
  assert.equal(numbers.includes(earlier), false);
});

test('an empty predetermination number shows the server sentence and the card is unchanged', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const { chart_id: chartId } = await personNamed(MARISOL);
  const before = (await summaryOf(chartId)).predeterminations;
  const cursor = await page.fetchCursor();
  await predeterminationKeys(
    [1],
    '',
    '100',
    FAR_EXPIRY,
    `Record predetermination with no number for ${MARISOL}: 1 item, approved $100, expires ${FAR_EXPIRY_TEXT}?`,
  );
  await expect(page.getByTestId('registration-toast')).toHaveText(NUMBER_REQUIRED_SENTENCE);
  const posts = await postedPredeterminations(cursor);
  assert.deepEqual(posts.map((post) => [post.status, post.request.number]), [[409, '']]);
  assert.deepEqual((await summaryOf(chartId)).predeterminations, before);
});

test('a user without patient.edit sees the predetermination row dimmed naming the permission and nothing is read or posted', async () => {
  await signInClinician(page);
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'patient.edit' }]);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p']);
  await expect(page.getByTestId('menu-row-patient.predetermination')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.predetermination')).toContainText('Needs patient editing access');
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient');
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /predeterminations|planned-items|\/claims$/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('a user who holds patient.edit only at a second office is not dimmed on the predetermination row', async () => {
  await signInClinician(page);
  const offices = (await pageJson(page, '/api/offices')).body as Array<{ id: string; name: string; timezone: string }>;
  const here = offices[0];
  const permissions = await pageJson(page, `/api/permissions?office_id=${here.id}`);
  assert.equal((permissions.body as { held: string[] }).held.includes('patient.edit'), true);
  const second = { ...here, id: differentId(here.id), name: 'Second office' };
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { status: 200, body: [here, second] } },
    { urlIncludes: `/api/permissions?office_id=${here.id}`, method: 'GET', dropHeldPermission: 'patient.edit' },
    { urlIncludes: `/api/permissions?office_id=${second.id}`, method: 'GET', respond: { status: 200, body: permissions.body } },
  ]);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'p']);
  await expect(page.getByTestId('menu-row-patient.predetermination')).not.toHaveClass(/dimmed/);
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
});

test('a patient with no coverage in force is told so and no plan item is read or posted', async () => {
  await openChartAsClinician(page, NO_COVERAGE_PATIENT);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p', 'e']);
  await expect(page.getByTestId('registration-toast')).toHaveText(NO_COVERAGE_SENTENCE);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /predeterminations|planned-items/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('a user without chart.view sees the predetermination row dimmed naming chart.view and nothing is read or posted', async () => {
  await signInClinician(page);
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'chart.view' }]);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p']);
  await expect(page.getByTestId('menu-row-patient.predetermination')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.predetermination')).toContainText('Needs chart access');
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient');
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /predeterminations|planned-items|\/claims$/.test(entry.url));
  assert.deepEqual(touched, []);
});
