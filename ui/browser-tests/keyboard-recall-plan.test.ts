import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { DueRecallPayload, RegistrationPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, type FetchEntry, type Locator } from './browser.ts';
import { openChartAsClinician, openDayBook, pageJson, signIn, signInClinician } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const HEALTHY_ADULT = 'Odette Brandvold';
const PERIO_PATIENT = 'Perrin Kessler';
const BOOKED_PATIENT = 'Tobias Marchetti';
const LOW_RISK_ADULT = 'Lowell Ahern';

const PATIENT_EDIT_REFUSAL =
  'Needs patient editing access. Billing, Dentist, Front desk or Office manager can do this.';

const page = new Browser('prakari-keyboard-recall-plan', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

function addMonths(date: string, months: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const first = new Date(Date.UTC(year, month - 1 + months, 1));
  const lastDay = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0)).getUTCDate();
  return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), Math.min(day, lastDay)))
    .toISOString()
    .slice(0, 10);
}

function recallRow(name: string): Locator {
  return page.locator(`[data-testid="recall-row"][data-patient="${name}"]`);
}

function apiFetchesAfter(log: readonly FetchEntry[], cursor: number): string[] {
  return log
    .slice(cursor)
    .filter((entry) => entry.url.includes('/api/'))
    .map((entry) => `${entry.method} ${entry.url}`);
}

async function recallPlanPostsSince(cursor: number): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/recall-plan')).length;
}

async function patientIdNamed(name: string): Promise<string> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(name)}`);
  assert.equal(response.ok, true);
  const people = response.body as Array<{ display_name: string; patient_id: string | null }>;
  const found = people.find((person) => person.display_name === name)?.patient_id;
  assert.ok(found, `no patient named ${name}`);
  return found;
}

async function readPatientRegistration(patientId: string): Promise<RegistrationPayload> {
  const response = await pageJson(page, `/api/patients/${encodeURIComponent(patientId)}/registration`);
  assert.equal(response.ok, true);
  return response.body as RegistrationPayload;
}

async function restoreRecallPlan(patientId: string, before: RegistrationPayload['recall_plan']): Promise<void> {
  const response = await pageJson(page, `/api/patients/${encodeURIComponent(patientId)}/recall-plan`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      interval_months: before.interval_months,
      kind: before.kind,
      restart: false,
    },
  });
  assert.equal(response.ok, true);
}

async function todayOnSchedule(): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date !== null, 'schedule date is missing');
  return date;
}

async function selectPatientByFind(name: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, name);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toBeVisible();
  await expect(firstMatch).toContainText(name);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(name);
}

async function openRecallListByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'r']);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
}

async function waitRecallRefreshed(): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const busy = await page.getByTestId('recall-list').attribute('aria-busy');
    if (busy === 'false') return;
  }
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
}

test('W3-01: Control+Space p h sets per-patient recall intervals and kinds and the Recall due list shows each patient own interval, kind, due date and overdue status while excluding a patient not yet due', async () => {
  await signIn(page);
  const today = await todayOnSchedule();
  const perioId = await patientIdNamed(PERIO_PATIENT);
  const healthyId = await patientIdNamed(HEALTHY_ADULT);
  const perioBefore = (await readPatientRegistration(perioId)).recall_plan;
  const healthyBefore = (await readPatientRegistration(healthyId)).recall_plan;
  const liveDueBefore = (await pageJson(page, '/api/recall/due')).body as DueRecallPayload[];
  const perioInitialRow = liveDueBefore.find((entry) => entry.patient_name === PERIO_PATIENT);
  const healthyInitialRow = liveDueBefore.find((entry) => entry.patient_name === HEALTHY_ADULT);
  const bookedInitialRow = liveDueBefore.find((entry) => entry.patient_name === BOOKED_PATIENT);
  assert.ok(perioInitialRow && healthyInitialRow && bookedInitialRow);

  await page.startKeyboardOnly();
  try {
    await openRecallListByKeys();
    await expect(recallRow(HEALTHY_ADULT).getByTestId('recall-kind')).toHaveText('Prophy');
    await expect(recallRow(HEALTHY_ADULT).getByTestId('recall-interval')).toHaveText('6 mo');
    await expect(recallRow(HEALTHY_ADULT).getByTestId('recall-due-date')).toHaveText(healthyInitialRow.due_date);
    await expect(recallRow(HEALTHY_ADULT).getByTestId('recall-overdue')).toHaveText('3 months overdue');
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-kind')).toHaveText('Prophy');
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-interval')).toHaveText('6 mo');
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-overdue')).toHaveText('1 month overdue');
    await expect(recallRow(LOW_RISK_ADULT)).toHaveCount(0);

    await selectPatientByFind(PERIO_PATIENT);
    await page.press('h');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
    await page.press('m');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
    await page.press('3');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall start date');
    await page.press('k');
    await confirmWithY(
      page,
      'Set recall plan',
      `Set recall plan for ${PERIO_PATIENT}: Periodontal maintenance · 3 months · keeping last visit date?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(`Updated recall plan for ${PERIO_PATIENT}.`);
    await waitRecallRefreshed();

    const perioDue3 = addMonths(perioInitialRow.last_trigger_date, 3);
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-kind')).toHaveText('Periodontal maintenance');
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-interval')).toHaveText('3 mo');
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-due-date')).toHaveText(perioDue3);
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-overdue')).toHaveText('4 months overdue');

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-recall')).toHaveText('Periodontal maintenance · 3 months');
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    await selectPatientByFind(HEALTHY_ADULT);
    await page.press('h');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall start date');
    await page.press('k');
    await confirmWithY(
      page,
      'Set recall plan',
      `Set recall plan for ${HEALTHY_ADULT}: Prophy · 12 months · keeping last visit date?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(`Updated recall plan for ${HEALTHY_ADULT}.`);
    await waitRecallRefreshed();

    await expect(recallRow(HEALTHY_ADULT)).toHaveCount(0);
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-kind')).toHaveText('Periodontal maintenance');
    await expect(recallRow(PERIO_PATIENT).getByTestId('recall-interval')).toHaveText('3 mo');
    await expect(recallRow(BOOKED_PATIENT).getByTestId('recall-kind')).toHaveText('Prophy');
    await expect(recallRow(BOOKED_PATIENT).getByTestId('recall-interval')).toHaveText('6 mo');
    await expect(recallRow(BOOKED_PATIENT).getByTestId('recall-due-date')).toHaveText(
      addMonths(bookedInitialRow.last_trigger_date, 6),
    );
    await expect(recallRow(BOOKED_PATIENT).getByTestId('recall-overdue')).toHaveText('3 months overdue');

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-recall')).toHaveText('Prophy · 12 months');
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const invalidCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'h']);
    await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall interval (months)');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '0');
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText('Enter the recall interval as 1 to 60 months.');
    assert.equal(await recallPlanPostsSince(invalidCursor), 0);

    assert.equal(addMonths(today, 3) > today, true);
  } finally {
    await restoreRecallPlan(perioId, perioBefore);
    await restoreRecallPlan(healthyId, healthyBefore);
  }
});

test('Control+Space p h posts nothing when Escape cancels any step', async () => {
  await signIn(page);
  const lowRiskId = await patientIdNamed(LOW_RISK_ADULT);
  const before = await readPatientRegistration(lowRiskId);
  await page.startKeyboardOnly();

  await selectPatientByFind(LOW_RISK_ADULT);
  const cursor = await page.fetchCursor();

  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'p', 'h']);
  await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
  await page.press('m');
  await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'p', 'h']);
  await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
  await page.press('m');
  await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
  await page.press('3');
  await expect(page.getByTestId('menu-title')).toHaveText('Recall start date');
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Set recall plan');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  assert.equal(await recallPlanPostsSince(cursor), 0);
  assert.deepEqual((await readPatientRegistration(lowRiskId)).recall_plan, before.recall_plan);
});

test('hygienist without patient.edit sees Recall plan dimmed naming patient.edit and pressing h sends no request', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  await page.startKeyboardOnly();
  await selectPatientByFind(PERIO_PATIENT);

  const row = page.getByTestId('menu-row-patient.recall_plan');
  await expect(row).toBeVisible();
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs patient editing access');

  const cursor = await page.fetchCursor();
  await page.press('h');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole('status')).toHaveText(PATIENT_EDIT_REFUSAL);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
});

test('W3-04: Control+Space p h switches a patient from 6-month prophy to 3-month periodontal maintenance restarting from today, recalculating the due date from today instead of the last prophy', async () => {
  await signInClinician(page);
  const today = await todayOnSchedule();
  const perioId = await patientIdNamed(PERIO_PATIENT);
  const before = (await readPatientRegistration(perioId)).recall_plan;
  const dueBefore = (await pageJson(page, '/api/recall/due')).body as DueRecallPayload[];
  const initialRow = dueBefore.find((entry) => entry.patient_name === PERIO_PATIENT);
  assert.ok(initialRow);
  const recalculatedDue = addMonths(today, 3);
  assert.notEqual(recalculatedDue, addMonths(initialRow.last_trigger_date, 3));

  await openChartAsClinician(page, PERIO_PATIENT);
  await page.startKeyboardOnly();
  try {
    await expect(page.getByTestId('glance-recall')).toHaveAttribute('title', `Recall due ${initialRow.due_date}`);
    await expect(page.getByTestId('glance-recall')).toHaveAttribute('data-warning', 'true');

    await pressSequence(page, ['Control+Space', 'p', 'h']);
    await expect(page.getByTestId('menu-title')).toHaveText('Recall kind');
    await page.press('m');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall interval');
    await page.press('3');
    await expect(page.getByTestId('menu-title')).toHaveText('Recall start date');
    await page.press('r');
    await confirmWithY(
      page,
      'Set recall plan',
      `Set recall plan for ${PERIO_PATIENT}: Periodontal maintenance · 3 months · restarting from today?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(`Updated recall plan for ${PERIO_PATIENT}.`);

    await expect(page.getByTestId('glance-recall')).toHaveAttribute('title', `Recall due ${recalculatedDue}`);
    assert.equal(await page.getByTestId('glance-recall').attribute('data-warning'), null);

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-recall')).toHaveText(
      `Periodontal maintenance · 3 months · from ${today}`,
    );
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const saved = await readPatientRegistration(perioId);
    assert.deepEqual(saved.recall_plan, {
      interval_months: 3,
      kind: 'perio_maintenance',
      from: today,
    });

    await openRecallListByKeys();
    await expect(recallRow(PERIO_PATIENT)).toHaveCount(0);

    const dueAfter = (await pageJson(page, '/api/recall/due')).body as DueRecallPayload[];
    const restartedDueRow: DueRecallPayload = {
      ...initialRow,
      due_date: recalculatedDue,
      months_overdue: 0,
      interval_months: 3,
      recall_kind: 'perio_maintenance',
      counted_from: today,
    };
    await page.setFetchRules([
      { method: 'GET', urlIncludes: '/api/recall/due', respond: { status: 200, body: [restartedDueRow, ...dueAfter] } },
    ]);
    await pressSequence(page, ['Control+Space', 'l', 'u']);
    await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'unbooked');
    await pressSequence(page, ['Control+Space', 'l', 'd']);
    await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
    await waitRecallRefreshed();

    const row = recallRow(PERIO_PATIENT);
    await expect(row.getByTestId('recall-kind')).toHaveText('Periodontal maintenance');
    await expect(row.getByTestId('recall-interval')).toHaveText('3 mo');
    await expect(row.getByTestId('recall-due-date')).toHaveText(recalculatedDue);
    await expect(row.getByTestId('recall-counted-from')).toHaveText(`from ${today}`);
    await expect(row.getByTestId('recall-overdue')).toHaveText('Due now');
  } finally {
    await page.setFetchRules([]);
    await restoreRecallPlan(perioId, before);
  }
});
