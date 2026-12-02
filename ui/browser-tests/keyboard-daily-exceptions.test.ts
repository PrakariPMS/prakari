import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { StaffTaskDetailPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { officeLocal, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence } from './keyboard.ts';

const page = new Browser('prakari-keyboard-daily-exceptions', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

function shiftIsoDate(isoDate: string, days: number): string {
  const [year, month, day] = isoDate.split('-').map(Number);
  const dt = new Date(Date.UTC(year, month - 1, day + days));
  const y = String(dt.getUTCFullYear()).padStart(4, '0');
  const m = String(dt.getUTCMonth() + 1).padStart(2, '0');
  const d = String(dt.getUTCDate()).padStart(2, '0');
  return `${y}-${m}-${d}`;
}

async function seedOverdueTask(
  officeId: string,
  title: string,
  dueOn: string,
): Promise<StaffTaskDetailPayload> {
  const res = await pageJson(page, '/api/tasks', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      office_id: officeId,
      patient_id: null,
      entity_kind: 'none',
      entity_id: null,
      title,
      notes: 'Seeded for daily exceptions test',
      priority: 'important',
      assigned_user_id: null,
      assigned_role_id: null,
      due_on: dueOn,
    },
  });
  assert.equal(res.status, 201, JSON.stringify(res.body));
  return res.body as StaffTaskDetailPayload;
}

test('W23-01: front desk opens Daily Exceptions, filters by category, and clears an unconfirmed visit and overdue task via Take Action', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  const today = (await officeLocal(page, (session.body as { server_now: string }).server_now)).slice(0, 10);

  const overdueTitle = `Confirm lab delivery ${crypto.randomUUID().slice(0, 6)}`;
  const seededTask = await seedOverdueTask(book.office_id, overdueTitle, shiftIsoDate(today, -4));

  const railBtn = page.getByTestId('daily-exceptions-open');
  await expect(railBtn).toBeVisible();
  await railBtn.click();

  const card = page.getByTestId('daily-exceptions-card');
  await expect(card).toBeVisible();
  await expect(card).toHaveAttribute('data-phase', 'ready');

  await expect(page.getByTestId('exceptions-section-urgent')).toBeVisible();
  await expect(page.getByTestId('exceptions-section-important')).toBeVisible();
  await expect(page.getByTestId('exceptions-section-fyi')).toBeVisible();

  const taskChip = page.getByTestId('exceptions-chip-overdue_staff_tasks');
  await expect(taskChip).toBeVisible();
  await taskChip.click();

  const taskRow = page.locator(
    `[data-testid="exception-row"][data-kind="overdue_staff_tasks"][data-target-id="${seededTask.task.id}"]`,
  );
  await expect(taskRow).toBeVisible();
  await expect(taskRow).toContainText(overdueTitle);

  const completeBtn = taskRow.locator('[data-testid="exception-take-action"][data-action="complete_task"]');
  await expect(completeBtn).toBeVisible();
  await completeBtn.click();

  await expect(card).toHaveAttribute('data-phase', 'ready');
  await expect(taskRow).toHaveCount(0);

  const visitChip = page.getByTestId('exceptions-chip-unconfirmed_visits');
  await expect(visitChip).toBeVisible();
  await visitChip.click();

  const firstVisitRow = page.locator('[data-testid="exception-row"][data-kind="unconfirmed_visits"]').first();
  await expect(firstVisitRow).toBeVisible();
  const visitId = await firstVisitRow.attribute('data-target-id');
  assert.ok(visitId, 'expected unconfirmed visit exception row to have target id');

  const confirmBtn = page.locator(
    `[data-testid="exception-row"][data-kind="unconfirmed_visits"][data-target-id="${visitId}"] [data-testid="exception-take-action"][data-action="confirm_visit"]`,
  );
  await expect(confirmBtn).toBeVisible();
  await confirmBtn.click();

  await expect(card).toHaveAttribute('data-phase', 'ready');
  await expect(
    page.locator(`[data-testid="exception-row"][data-kind="unconfirmed_visits"][data-target-id="${visitId}"]`),
  ).toHaveCount(0);

  await page.press('Escape');
  await expect(card).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 'y']);
  await expect(card).toBeVisible();
  await expect(card).toHaveAttribute('data-phase', 'ready');
  await expect(
    page.locator(`[data-testid="exception-row"][data-target-id="${seededTask.task.id}"]`),
  ).toHaveCount(0);
  await expect(
    page.locator(`[data-testid="exception-row"][data-kind="unconfirmed_visits"][data-target-id="${visitId}"]`),
  ).toHaveCount(0);
});

test('W23-02: clinical hygienist sees no billing exceptions or threshold controls, while owner threshold edits reclassify live', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  const today = (await officeLocal(page, (session.body as { server_now: string }).server_now)).slice(0, 10);

  const taskTitle = `Follow up post-op ${crypto.randomUUID().slice(0, 6)}`;
  const seededTask = await seedOverdueTask(book.office_id, taskTitle, shiftIsoDate(today, -2));

  await openDayBook(page, DEMO_USERS.hygienist);
  await pressSequence(page, ['Control+Space', 'g', 'y']);

  const card = page.getByTestId('daily-exceptions-card');
  await expect(card).toBeVisible();
  await expect(card).toHaveAttribute('data-phase', 'ready');

  await expect(page.getByTestId('exceptions-thresholds-toggle')).toHaveCount(0);
  await expect(page.getByTestId('exceptions-chip-aged_or_denied_claims')).toHaveCount(0);
  await expect(page.getByTestId('exceptions-chip-overdue_payment_plans')).toHaveCount(0);
  await expect(page.getByTestId('exceptions-chip-eligibility_reverification')).toHaveCount(0);
  await expect(page.getByTestId('exceptions-chip-integration_sync_failures')).toHaveCount(0);
  await expect(
    page.locator('[data-testid="exception-row"][data-kind="aged_or_denied_claims"]'),
  ).toHaveCount(0);
  await expect(
    page.locator('[data-testid="exception-row"][data-kind="overdue_payment_plans"]'),
  ).toHaveCount(0);
  await expect(
    page.locator(`[data-testid="exception-row"][data-target-id="${seededTask.task.id}"]`),
  ).toBeVisible();

  await openDayBook(page, DEMO_USERS.owner);
  await pressSequence(page, ['Control+Space', 'g', 'y']);
  await expect(card).toBeVisible();
  await expect(card).toHaveAttribute('data-phase', 'ready');

  const importantTaskRow = page
    .getByTestId('exceptions-section-important')
    .locator(`[data-testid="exception-row"][data-target-id="${seededTask.task.id}"]`);
  await expect(importantTaskRow).toBeVisible();

  const toggleBtn = page.getByTestId('exceptions-thresholds-toggle');
  await expect(toggleBtn).toBeVisible();
  await toggleBtn.click();

  const panel = page.getByTestId('exceptions-thresholds-panel');
  await expect(panel).toBeVisible();

  const urgentInput = page.getByTestId('threshold-overdue_staff_tasks-urgent');
  await urgentInput.fill('2');
  const importantInput = page.getByTestId('threshold-overdue_staff_tasks-important');
  await importantInput.fill('1');
  const fyiInput = page.getByTestId('threshold-overdue_staff_tasks-fyi');
  await fyiInput.fill('0');

  await page.getByTestId('exceptions-thresholds-save').click();
  await expect(card).toHaveAttribute('data-phase', 'ready');

  const urgentTaskRow = page
    .getByTestId('exceptions-section-urgent')
    .locator(`[data-testid="exception-row"][data-target-id="${seededTask.task.id}"]`);
  await expect(urgentTaskRow).toBeVisible();
  await expect(importantTaskRow).toHaveCount(0);
});
