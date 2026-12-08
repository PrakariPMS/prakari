import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { RegisteredPatientPayload, StaffTaskDetailPayload, StaffTaskPayload } from '../src/lib/api/types.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-tasks', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

function shiftIsoDate(isoDate: string, days: number): string {
  const [year, month, day] = isoDate.split('-').map(Number);
  const dt = new Date(Date.UTC(year, month - 1, day + days));
  const y = String(dt.getUTCFullYear()).padStart(4, '0');
  const m = String(dt.getUTCMonth() + 1).padStart(2, '0');
  const d = String(dt.getUTCDate()).padStart(2, '0');
  return `${y}-${m}-${d}`;
}

async function seedPatient(prefix: string, phoneSuffix: string): Promise<{
  officeId: string;
  today: string;
  userId: string;
  fullName: string;
  patient: RegisteredPatientPayload;
}> {
  const tag = crypto.randomUUID().slice(0, 8);
  const firstName = 'Maren';
  const lastName = `${prefix}${tag}`;
  const fullName = `${firstName} ${lastName}`;

  const book = await liveBook(page);
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  const sessionBody = session.body as { server_now: string; user_id: string };
  const today = (await officeLocal(page, sessionBody.server_now)).slice(0, 10);

  const res = await pageJson(page, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: {
        first_name: firstName,
        last_name: lastName,
        birth_date: '1988-06-14',
        mobile_phone: `+1555018${phoneSuffix}01`,
      },
    },
  });
  assert.equal(res.status, 201, JSON.stringify(res.body));
  return {
    officeId: book.office_id,
    today,
    userId: sessionBody.user_id,
    fullName,
    patient: res.body as RegisteredPatientPayload,
  };
}

async function seedTask(body: Record<string, unknown>): Promise<StaffTaskDetailPayload> {
  const res = await pageJson(page, '/api/tasks', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      ...body,
    },
  });
  assert.equal(res.status, 201, JSON.stringify(res.body));
  return res.body as StaffTaskDetailPayload;
}

async function findPatientByKeys(query: string, expectedTitle: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, query);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toBeVisible();
  await expect(firstMatch).toContainText(expectedTitle);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(expectedTitle);
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

test('W22-01: front desk creates a patient-linked task by keyboard, sees it in My Tasks and on the Patient card, and navigates to the patient', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const seeded = await seedPatient('TaskCreate', '21');
  const title = `Verify pre-op clearance ${crypto.randomUUID().slice(0, 6)}`;

  await page.startKeyboardOnly();
  await findPatientByKeys(seeded.fullName, seeded.fullName);

  const createCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'w', 'n']);
  await expect(page.getByTestId('menu-title')).toHaveText('New task · Link to');
  await page.press('c');

  await expect(page.getByTestId('menu-title')).toHaveText('New task · Title');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), title);
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('New task · Priority');
  await page.press('u');

  await expect(page.getByTestId('menu-title')).toHaveText('New task · Assign to');
  await page.press('m');

  await expect(page.getByTestId('menu-title')).toContainText('New task · Due date');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), seeded.today);
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toContainText('New task · Notes');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Call cardiologist office');
  await page.press('Enter');

  const created = await waitForFetch(page, createCursor, '/api/tasks', 'POST');
  assert.equal(created.status, 201);

  const patientTasksRes = await pageJson(page, `/api/patients/${seeded.patient.patient_id}/tasks`);
  assert.equal(patientTasksRes.status, 200);
  const createdTask = (patientTasksRes.body as StaffTaskPayload[]).find((item) => item.title === title);
  assert.ok(createdTask !== undefined);

  await pressSequence(page, ['Control+Space', 'g', 'f']);
  await expect(page.getByTestId('tasks-card')).toBeVisible();
  await expect(page.getByTestId('tasks-tab-mine')).toHaveAttribute('aria-selected', 'true');
  const createdRow = page.locator(`[data-testid="task-row"][data-task-id="${createdTask.id}"]`);
  await expect(createdRow).toBeVisible();
  await expect(createdRow).toContainText('Urgent');
  await expect(createdRow).toContainText(seeded.fullName);
  await expect(createdRow).toContainText(seeded.today);

  let steps = 0;
  while ((await createdRow.attribute('data-highlighted')) !== 'true' && steps < 30) {
    await page.press('j');
    steps += 1;
  }
  await expect(createdRow).toHaveAttribute('data-highlighted', 'true');

  await page.press('o');
  await expect(page.getByTestId('tasks-card')).toHaveCount(0);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('patient-card-name')).toHaveText(seeded.fullName);
  const patientTaskRow = page.locator(`[data-testid="patient-task-row"][data-task-id="${createdTask.id}"]`);
  await expect(patientTaskRow).toBeVisible();
  await expect(patientTaskRow).toContainText('Urgent');
  await expect(patientTaskRow.getByTestId('patient-task-complete')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
});

test('W22-02: front desk reassigns a task, snoozes an overdue task, views Snoozed and Overdue tabs, and runs the Overdue tasks worklist report', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const seeded = await seedPatient('TaskFlow', '22');
  const yesterday = shiftIsoDate(seeded.today, -1);
  const tomorrow = shiftIsoDate(seeded.today, 1);
  const tag = crypto.randomUUID().slice(0, 6);
  const reassignTitle = `Confirm insurance ${tag}`;
  const snoozeTitle = `Chase lab crown ${tag}`;
  const reportTitle = `Overdue callback ${tag}`;

  const reassignTask = await seedTask({
    office_id: seeded.officeId,
    patient_id: seeded.patient.patient_id,
    entity_kind: 'patient',
    entity_id: seeded.patient.patient_id,
    title: reassignTitle,
    notes: null,
    priority: 'important',
    assigned_user_id: seeded.userId,
    assigned_role_id: null,
    due_on: tomorrow,
  });

  const snoozeTask = await seedTask({
    office_id: seeded.officeId,
    patient_id: seeded.patient.patient_id,
    entity_kind: 'patient',
    entity_id: seeded.patient.patient_id,
    title: snoozeTitle,
    notes: null,
    priority: 'urgent',
    assigned_user_id: seeded.userId,
    assigned_role_id: null,
    due_on: yesterday,
  });

  await seedTask({
    office_id: seeded.officeId,
    patient_id: seeded.patient.patient_id,
    entity_kind: 'patient',
    entity_id: seeded.patient.patient_id,
    title: reportTitle,
    notes: null,
    priority: 'urgent',
    assigned_user_id: seeded.userId,
    assigned_role_id: null,
    due_on: yesterday,
  });

  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'g', 'f']);
  await expect(page.getByTestId('tasks-card')).toBeVisible();

  const reassignRow = page.locator(`[data-task-id="${reassignTask.task.id}"]`);
  await expect(reassignRow).toBeVisible();
  let steps = 0;
  while ((await reassignRow.attribute('data-highlighted')) !== 'true' && steps < 30) {
    await page.press('j');
    steps += 1;
  }
  await expect(reassignRow).toHaveAttribute('data-highlighted', 'true');

  const assignCursor = await page.fetchCursor();
  await page.press('r');
  await expect(page.getByTestId('menu-title')).toContainText('Reassign');
  await page.press('1');
  const assigned = await waitForFetch(page, assignCursor, `/api/tasks/${reassignTask.task.id}/assign`, 'POST');
  assert.equal(assigned.status, 200);

  await expect(page.locator(`[data-task-id="${reassignTask.task.id}"]`)).toHaveCount(0);

  await page.press('4');
  await expect(page.getByTestId('tasks-tab-all')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('tasks-card')).toHaveAttribute('data-phase', 'ready');
  await expect(page.locator(`[data-task-id="${reassignTask.task.id}"]`)).toBeVisible();

  await page.press('3');
  await expect(page.getByTestId('tasks-tab-overdue')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('tasks-card')).toHaveAttribute('data-phase', 'ready');
  const snoozeRow = page.locator(`[data-task-id="${snoozeTask.task.id}"]`);
  await expect(snoozeRow).toBeVisible();
  await expect(snoozeRow.getByTestId('task-overdue-badge')).toHaveText('Overdue');
  steps = 0;
  while ((await snoozeRow.attribute('data-highlighted')) !== 'true' && steps < 30) {
    await page.press('j');
    steps += 1;
  }
  await expect(snoozeRow).toHaveAttribute('data-highlighted', 'true');

  const snoozeCursor = await page.fetchCursor();
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toContainText('Snooze until');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('Snooze note');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Waiting on lab callback');
  await page.press('Enter');
  const snoozed = await waitForFetch(page, snoozeCursor, `/api/tasks/${snoozeTask.task.id}/snooze`, 'POST');
  assert.equal(snoozed.status, 200);

  await expect(page.locator(`[data-task-id="${snoozeTask.task.id}"]`)).toHaveCount(0);

  await page.press('5');
  await expect(page.getByTestId('tasks-tab-snoozed')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('tasks-card')).toHaveAttribute('data-phase', 'ready');
  const snoozedRow = page.locator(`[data-task-id="${snoozeTask.task.id}"]`);
  await expect(snoozedRow).toBeVisible();
  await expect(snoozedRow).toContainText(`Snoozed until ${tomorrow}`);

  await page.press('Escape');
  await expect(page.getByTestId('tasks-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 'w']);
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('3');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-card')).toContainText(reportTitle);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('W22-03: front desk completes a task with a note, inspects history on Completed tab and Patient card, reopens it, and read-only role cannot mutate tasks', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const seeded = await seedPatient('TaskDone', '23');
  const yesterday = shiftIsoDate(seeded.today, -1);
  const title = `Send post-op instructions ${crypto.randomUUID().slice(0, 6)}`;

  const created = await seedTask({
    office_id: seeded.officeId,
    patient_id: seeded.patient.patient_id,
    entity_kind: 'patient',
    entity_id: seeded.patient.patient_id,
    title,
    notes: null,
    priority: 'important',
    assigned_user_id: seeded.userId,
    assigned_role_id: null,
    due_on: yesterday,
  });

  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'g', 'f']);
  await expect(page.getByTestId('tasks-card')).toBeVisible();

  const taskRow = page.locator(`[data-task-id="${created.task.id}"]`);
  await expect(taskRow).toBeVisible();
  let steps = 0;
  while ((await taskRow.attribute('data-highlighted')) !== 'true' && steps < 30) {
    await page.press('j');
    steps += 1;
  }
  await expect(taskRow).toHaveAttribute('data-highlighted', 'true');

  const completeCursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toContainText('Completion note');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Confirmed by phone');
  await page.press('Enter');
  const completed = await waitForFetch(page, completeCursor, `/api/tasks/${created.task.id}/complete`, 'POST');
  assert.equal(completed.status, 200);

  await expect(page.locator(`[data-task-id="${created.task.id}"]`)).toHaveCount(0);

  await page.press('3');
  await expect(page.getByTestId('tasks-tab-overdue')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('tasks-card')).toHaveAttribute('data-phase', 'ready');
  await expect(page.locator(`[data-task-id="${created.task.id}"]`)).toHaveCount(0);

  await page.press('6');
  await expect(page.getByTestId('tasks-tab-completed')).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByTestId('tasks-card')).toHaveAttribute('data-phase', 'ready');
  const completedRow = page.locator(`[data-task-id="${created.task.id}"]`);
  await expect(completedRow).toBeVisible();
  await expect(completedRow).toContainText('Confirmed by phone');
  await expect(completedRow.getByTestId('task-complete')).toHaveCount(0);
  await expect(completedRow.getByTestId('task-reopen')).toBeVisible();

  steps = 0;
  while ((await completedRow.attribute('data-highlighted')) !== 'true' && steps < 30) {
    await page.press('j');
    steps += 1;
  }
  await expect(completedRow).toHaveAttribute('data-highlighted', 'true');

  await page.press('o');
  await expect(page.getByTestId('patient-card')).toBeVisible();
  const completedPatientRow = page.locator(`[data-testid="patient-completed-task-row"][data-task-id="${created.task.id}"]`);
  await expect(completedPatientRow).toBeVisible();
  await expect(completedPatientRow).toContainText('Confirmed by phone');
  await expect(completedPatientRow.getByTestId('patient-task-reopen')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 'f']);
  await expect(page.getByTestId('tasks-card')).toBeVisible();
  await page.press('6');
  const completedAgain = page.locator(`[data-task-id="${created.task.id}"]`);
  await expect(completedAgain).toBeVisible();
  steps = 0;
  while ((await completedAgain.attribute('data-highlighted')) !== 'true' && steps < 30) {
    await page.press('j');
    steps += 1;
  }
  const reopenCursor = await page.fetchCursor();
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toContainText('Reopen note');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Needs follow-up call');
  await page.press('Enter');
  const reopened = await waitForFetch(page, reopenCursor, `/api/tasks/${created.task.id}/reopen`, 'POST');
  assert.equal(reopened.status, 200);

  await page.press('1');
  await expect(page.locator(`[data-task-id="${created.task.id}"]`)).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('tasks-card')).toHaveCount(0);

  await openDayBook(page, DEMO_USERS.owner);
  await page.startKeyboardOnly();
  const deniedCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'w']);
  const deniedNew = page.getByTestId('menu-row-tasks.new');
  await expect(deniedNew).toBeVisible();
  await expect(deniedNew).toHaveAttribute('aria-disabled', 'true');
  await expect(deniedNew).toContainText('Needs patient editing access');
  await page.press('Escape');
  await page.press('Escape');

  await pressSequence(page, ['Control+Space', 'g', 'f']);
  await expect(page.getByTestId('tasks-card')).toBeVisible();
  await page.press('4');
  await expect(page.locator(`[data-task-id="${created.task.id}"]`)).toBeVisible();
  await expect(page.getByTestId('tasks-new')).toHaveCount(0);
  await expect(page.getByTestId('task-complete')).toHaveCount(0);
  await expect(page.getByTestId('task-reassign')).toHaveCount(0);
  await expect(page.getByTestId('task-snooze')).toHaveCount(0);
  await page.press('n');
  await page.press('c');
  await page.press('Escape');
  const writeCalls = (await page.fetchLog())
    .slice(deniedCursor)
    .filter((entry) => entry.url.includes('/api/tasks') && entry.method === 'POST');
  assert.deepEqual(writeCalls, []);
});
