import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { DueRecallPayload } from '../src/lib/api/types.ts';
import { undoWrites } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard, type Locator } from './browser.ts';
import { delay, pageJson, signIn } from './chart.ts';
import { pressSequence, typeIntoFocused } from './keyboard.ts';
import { waitDeadline } from './deadline.ts';

const HEALTHY_ADULT = 'Odette Brandvold';
const PERIO_PATIENT = 'Perrin Kessler';
const LOW_RISK_ADULT = 'Lowell Ahern';
const BOOKED_PATIENT = 'Tobias Marchetti';
const USUAL_HYGIENIST = 'Hannah Brooks, RDH';
const OTHER_HYGIENIST = 'Mei Tanaka, RDH';
const PREFERRED_USUAL = `Preferred: ${USUAL_HYGIENIST}`;
const BOOKED_PATIENT_VISIT_TIME = '09:30';
const HEALTHY_MONTHS_SINCE_PROPHY = 9;
const RECALL_INTERVAL_MONTHS = 6;

const page = new Browser('prakari-recall', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: (context: { page: Browser }) => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, () => run({ page }));
  });
}

function addMonths(date: string, months: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const first = new Date(Date.UTC(year, month - 1 + months, 1));
  const lastDay = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0)).getUTCDate();
  return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), Math.min(day, lastDay)))
    .toISOString()
    .slice(0, 10);
}

function addDays(date: string, days: number): string {
  const [year, month, day] = date.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, day + days)).toISOString().slice(0, 10);
}

function row(page: Browser, name: string): Locator {
  return page.locator(`[data-testid="recall-row"][data-patient="${name}"]`);
}

async function todayOnSchedule(page: Browser): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  if (date === null) throw new Error('the schedule shows no date');
  return date;
}

async function openRecallFromMenu(page: Browser): Promise<void> {
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('Control+Space');
  await page.press('g');
  await page.press('r');
  await expect(page.getByTestId('recall-list')).toBeVisible();
}

async function showUnbooked(page: Browser): Promise<void> {
  await page.getByTestId('recall-view-unbooked').click();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'unbooked');
}

async function showAllDue(page: Browser): Promise<void> {
  await page.getByTestId('recall-view-due').click();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
}

async function undoIfStillShown(page: Browser): Promise<void> {
  const undo = page.getByTestId('appointment-toast-undo');
  if ((await undo.count()) > 0) await undo.click();
}

test('the recall list shows each patient as due or not yet due, with the due date and whole months overdue', async ({ page }) => {
  await signIn(page);
  const today = await todayOnSchedule(page);
  await openRecallFromMenu(page);
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
  const healthy = row(page, HEALTHY_ADULT);
  const dueDate = addMonths(addMonths(today, -HEALTHY_MONTHS_SINCE_PROPHY), RECALL_INTERVAL_MONTHS);
  await expect(healthy.getByTestId('recall-due-date')).toHaveText(dueDate);
  await expect(healthy.getByTestId('recall-overdue')).toHaveText('3 months overdue');
  await expect(row(page, PERIO_PATIENT).getByTestId('recall-overdue')).toHaveText('1 month overdue');
  await expect(row(page, LOW_RISK_ADULT)).toHaveCount(0);
});

test('a patient with a future visit stays on the all-due view showing that visit and is left off the no-visit-booked view', async ({ page }) => {
  await signIn(page);
  const today = await todayOnSchedule(page);
  await page.getByTestId('recall-open').click();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
  const booked = row(page, BOOKED_PATIENT);
  await expect(booked.getByTestId('recall-next-visit')).toHaveText(
    `Booked ${addDays(today, 1)} ${BOOKED_PATIENT_VISIT_TIME}`,
  );
  await expect(booked.getByTestId('recall-book')).toHaveCount(0);
  await expect(row(page, HEALTHY_ADULT).getByTestId('recall-next-visit')).toHaveText('No visit booked');
  await showUnbooked(page);
  await expect(row(page, HEALTHY_ADULT).getByTestId('recall-book')).toHaveCount(1);
  await expect(row(page, BOOKED_PATIENT)).toHaveCount(0);
});

test('cancelling the patient future visit returns the patient to the no-visit-booked view and undo takes them off it', async ({ page }) => {
  await signIn(page);
  try {
    await page.getByRole('button', { name: 'Next day' }).click();
    const card = page.getByRole('button', { name: new RegExp(`^${BOOKED_PATIENT},`) });
    await card.click();
    await page.getByTestId('daybook-bar').locator('.brand').click();
    await page.press('Control+Space');
    await page.press('a');
    await page.press('x');
    await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
    await page.press('s');
    await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${BOOKED_PATIENT} at`);
    await expect(page.getByTestId('menu-title')).toContainText('(schedule conflict)?');
    await page.press('Enter');
    await expect(card).toHaveCount(0);
    await expect(page.getByTestId('menu-title')).toHaveText(`Next openings for ${BOOKED_PATIENT}`);
    await page.press('n');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await page.getByTestId('recall-open').click();
    await showUnbooked(page);
    const returned = row(page, BOOKED_PATIENT);
    await expect(returned.getByTestId('recall-next-visit')).toHaveText('No visit booked');
    await expect(returned.getByTestId('recall-book')).toHaveCount(1);
    await page.getByTestId('appointment-toast-undo').click();
    await expect(row(page, BOOKED_PATIENT)).toHaveCount(0);
    await expect(row(page, HEALTHY_ADULT)).toBeVisible();
  } finally {
    await undoIfStillShown(page);
  }
});

test('booking from a recall row uses the booking flow and the patient then shows the new visit', async ({ page }) => {
  await signIn(page);
  try {
    await openRecallFromMenu(page);
    await showUnbooked(page);
    await row(page, PERIO_PATIENT).getByTestId('recall-book').click();
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('h');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('l');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('Enter');
    await expect(page.getByTestId('appointment-toast')).toContainText(`Booked ${PERIO_PATIENT}.`);
    await expect(row(page, PERIO_PATIENT)).toHaveCount(0);
    await showAllDue(page);
    await expect(row(page, PERIO_PATIENT).getByTestId('recall-next-visit')).toHaveText(/^Booked \d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
    await expect(row(page, PERIO_PATIENT).getByTestId('recall-book')).toHaveCount(0);
    await page.getByTestId('appointment-toast-undo').click();
    await expect(row(page, PERIO_PATIENT).getByTestId('recall-next-visit')).toHaveText('No visit booked');
  } finally {
    await undoIfStillShown(page);
  }
});

test('a due recall row with next_visit_withheld reads Booked at another office and has no Book button', async ({ page }) => {
  await signIn(page);
  const dueResponse = await pageJson(page, '/api/recall/due');
  assert.equal(dueResponse.ok, true);
  const liveRows = dueResponse.body as DueRecallPayload[];
  assert.equal(liveRows.some((entry) => entry.patient_name === BOOKED_PATIENT), true);
  assert.equal(liveRows.some((entry) => entry.patient_name === HEALTHY_ADULT), true);
  const rewritten = liveRows.map((entry) =>
    entry.patient_name === BOOKED_PATIENT
      ? { ...entry, next_visit: null, next_visit_withheld: true, bookable: false }
      : entry,
  );
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/recall/due', respond: { status: 200, body: rewritten } },
  ]);
  try {
    await openRecallFromMenu(page);
    await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
    const withheld = row(page, BOOKED_PATIENT);
    await expect(withheld.getByTestId('recall-next-visit')).toHaveText('Booked at another office');
    await expect(withheld.getByTestId('recall-book')).toHaveCount(0);
    await expect(withheld).toHaveAttribute('data-bookable', 'false');
    await expect(row(page, HEALTHY_ADULT).getByTestId('recall-next-visit')).toHaveText('No visit booked');
    await expect(row(page, HEALTHY_ADULT).getByTestId('recall-book')).toHaveCount(1);
    await expect(page.getByRole('alert')).toHaveCount(0);
  } finally {
    await page.setFetchRules([]);
  }
});

const HIGHLIGHTED_RECALL_ROW = '[data-testid="recall-row"][data-highlighted="true"]';

async function highlightedPatient(page: Browser): Promise<string | null> {
  const read = await page.evalScript(
    `document.querySelector(${JSON.stringify(HIGHLIGHTED_RECALL_ROW)})?.dataset.patient ?? null`,
  );
  return read.result as string | null;
}

async function highlightRecallPatient(page: Browser, name: string): Promise<void> {
  const rows = await page.getByTestId('recall-row').count();
  for (let step = 0; step < rows; step += 1) {
    if ((await highlightedPatient(page)) === name) return;
    const before = await highlightedPatient(page);
    await page.press('j');
    const deadline = Date.now() + 10_000;
    while (Date.now() < deadline) {
      if ((await highlightedPatient(page)) !== before) break;
      await delay(50);
    }
  }
  assert.equal(await highlightedPatient(page), name);
}

async function toastMessage(page: Browser): Promise<string> {
  const read = await page.evalScript(`(() => {
    const toast = document.querySelector('[data-testid="appointment-toast"]');
    if (!toast) return null;
    return Array.from(toast.childNodes)
      .filter((node) => node.nodeType === Node.TEXT_NODE)
      .map((node) => node.textContent || '')
      .join('')
      .replace(/\\s+/g, ' ')
      .trim();
  })()`);
  assert.equal(typeof read.result, 'string', JSON.stringify(read.result));
  return read.result as string;
}

async function columnsHolding(page: Browser, name: string): Promise<string[]> {
  const prefix = JSON.stringify(`${name}, `);
  const read = await page.evalScript(`(() => {
    const titles = Array.from(document.querySelectorAll('[data-testid="provider-header"] .title'), (node) => (node.textContent || '').trim());
    const columns = Array.from(document.querySelectorAll('[data-testid="provider-column"]'));
    const found = [];
    columns.forEach((column, index) => {
      column.querySelectorAll('[data-testid="appointment-card"]').forEach((card) => {
        const label = card.getAttribute('aria-label') || '';
        if (label.startsWith(${prefix})) found.push(titles[index] || '');
      });
    });
    return found;
  })()`);
  assert.ok(Array.isArray(read.result), JSON.stringify(read.result));
  return read.result as string[];
}

async function waitInColumn(page: Browser, patient: string, provider: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  let last: string[] = [];
  while (Date.now() < deadline) {
    last = await columnsHolding(page, patient);
    if (last.length === 1 && last[0] === provider) return;
    await delay(50);
  }
  assert.deepEqual(last, [provider]);
}

test('booking from the recall list by keys offers the usual hygienist first, and booking with another hygienist leaves her the default', async ({ page }) => {
  await signIn(page);
  const cursor = await page.fetchCursor();
  await page.startKeyboardOnly();
  try {
    await pressSequence(page, ['Control+Space', 'g', 'r']);
    await expect(page.getByTestId('recall-list')).toBeVisible();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await pressSequence(page, ['Control+Space', 'l', 'u']);
    await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'unbooked');
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await highlightRecallPatient(page, HEALTHY_ADULT);
    await pressSequence(page, ['Control+Space', 'l', 'b']);
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('h');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await expect(page.locator('[data-testid="menu-row-preferred"] .label')).toHaveText(PREFERRED_USUAL);
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Mei');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
    await page.press('n');
    await expect(page.getByTestId('menu-title')).toHaveText('Length');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Opening');
    await page.press('Enter');
    await expect(page.getByTestId('appointment-toast')).toBeVisible();
    assert.equal(await toastMessage(page), `Booked ${HEALTHY_ADULT}.`);
    await pressSequence(page, ['Control+Space', 'l', 'c']);
    await expect(page.getByTestId('recall-list')).toHaveCount(0);
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    await pressSequence(page, ['Control+Space', 'v', 'p']);
    await expect(page.getByTestId('provider-header').first()).toBeVisible();
    await waitInColumn(page, HEALTHY_ADULT, OTHER_HYGIENIST);
    await expect(page.getByTestId('panel-name')).toHaveText(HEALTHY_ADULT);
    await pressSequence(page, ['Control+Space', 'p', 'b']);
    await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
    await page.press('h');
    await expect(page.getByTestId('menu-title')).toHaveText('Provider');
    await expect(page.locator('[data-testid="menu-row-preferred"] .label')).toHaveText(PREFERRED_USUAL);
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  } finally {
    if (page.keyboardOnlyActive()) await page.endKeyboardOnly();
    await undoWrites(page, cursor);
  }
});
