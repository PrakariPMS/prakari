import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard, PERMISSIONS_PROBE, type FetchEntry } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import type { PeopleMatchPayload } from '../src/lib/api/types.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { internalError } from './stubs.ts';

const CHART_VIEW_REFUSAL =
  'Needs chart access. Dental assistant, Dentist, Expanded-function hygienist or EFDA, Hygienist or Owner can do this.';
const PATIENT_VIEW_REFUSAL =
  'Needs patient viewing access. Agent read-only, Billing, Dental assistant, Dentist, Expanded-function hygienist or EFDA, Front desk, Hygienist, Office manager or Owner can do this.';
const SCHEDULE_VIEW_REFUSAL =
  'Needs schedule access. Agent read-only, Billing, Dental assistant, Dentist, Expanded-function hygienist or EFDA, Front desk, Hygienist, Office manager or Owner can do this.';
const CLAIM_VIEW_REFUSAL =
  'Needs claims viewing access. Billing, Dentist, Front desk, Office manager or Owner can do this.';
const REPORT_PRODUCTION_REFUSAL = 'Needs production report access. Office manager or Owner can do this.';
const REPORT_FINANCIAL_REFUSAL = 'Needs financial report access. Billing, Office manager or Owner can do this.';
const MONEY_DEPOSIT_REFUSAL = 'Needs deposit recording access. Office manager can do this.';
const MONEY_CLOSE_REFUSAL = 'Needs period close access. Office manager or Owner can do this.';
const NO_REPORTS = 'No reports are available to you.';
const NO_WORKLISTS = 'No worklist reports are available.';
const UNCONFIRMED_ENTRY = {
  name: 'unconfirmed',
  key: 'u',
  title: 'Unconfirmed call list',
  group: 'worklist',
  default_period: null,
  filters: [],
  required_filters: [],
  group_by: [],
};
const PERIO_STAGE_ENTRY = {
  name: 'perio_stage_changes',
  key: 'g',
  title: 'Perio stage changes',
  group: 'clinical',
  default_period: null,
  filters: [],
  required_filters: [],
  group_by: [],
};
const EMERGENCY_VISITS_ENTRY = {
  name: 'emergency_visits',
  key: 'y',
  title: 'Emergency visits',
  group: 'schedule',
  default_period: 'this_month',
  filters: [],
  required_filters: [],
  group_by: [],
};
const LAB_CASES_ENTRY = {
  name: 'lab_cases',
  key: 'l',
  title: 'Lab cases',
  group: 'worklist',
  default_period: null,
  filters: ['group_by'],
  required_filters: [],
  group_by: [
    { value: 'dentist', label: 'By dentist' },
    { value: 'lab', label: 'By lab' },
    { value: 'month', label: 'By month' },
  ],
};
const SCHEDULE_CALLS_ENTRY = {
  name: 'schedule_calls',
  key: 'z',
  title: 'Schedule change call list',
  group: 'worklist',
  default_period: null,
  filters: [],
  required_filters: [],
  group_by: [],
};
const REFERRALS_ENTRY = {
  name: 'referrals',
  key: '2',
  title: 'Referrals',
  group: 'worklist',
  default_period: null,
  filters: [],
  required_filters: [],
  group_by: [],
};
const OVERDUE_TASKS_ENTRY = {
  name: 'overdue_tasks',
  key: '3',
  title: 'Overdue tasks',
  group: 'worklist',
  default_period: null,
  filters: [],
  required_filters: [],
  group_by: [],
};
const CLINICAL_QUALITY_ENTRY = {
  name: 'clinical_quality',
  key: 'B',
  title: 'Clinical quality',
  group: 'clinical',
  default_period: 'last_month',
  filters: ['provider_id'],
  required_filters: [],
  group_by: [],
};
const RECALL_OUTREACH_ENTRY = {
  name: 'recall_outreach',
  key: 'k',
  title: 'Recall outreach',
  group: 'schedule',
  default_period: null,
  filters: ['group_by', 'user_id'],
  required_filters: [],
  group_by: [
    { value: 'stopped', label: 'Outreach stopped' },
    { value: 'effectiveness', label: 'Effectiveness' },
    { value: 'campaign', label: 'Campaign eligible' },
  ],
};

const page = new Browser('prakari-menu-rows-by-role', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

function apiFetchesAfter(log: readonly FetchEntry[], cursor: number): string[] {
  return log
    .slice(cursor)
    .filter((entry) => entry.url.includes('/api/'))
    .map((entry) => `${entry.method} ${entry.url}`);
}

async function openNoScheduleScreen(userId: string): Promise<void> {
  await page.signInAs(userId);
  await page.open('/');
  await page.waitUntilAll([PERMISSIONS_PROBE], 'loaded permissions on no-schedule screen');
}

test('stock front desk patient chart row is dimmed with its reason and pressing c shows the status line with no request', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'Marisol');
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');

  const chartRow = page.getByTestId('menu-row-patient.chart');
  await expect(chartRow).toBeVisible();
  await expect(chartRow).toHaveClass(/dimmed/);
  await expect(chartRow).toContainText('Needs chart access');

  const cursor = await page.fetchCursor();
  await page.press('c');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole('status')).toHaveText(CHART_VIEW_REFUSAL);
  await expect(page.getByTestId('menu-row-break-glass')).toBeVisible();
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
});

test('technical support day end rows are dimmed with their reasons and pressing each shows the status line with no request', async () => {
  await openNoScheduleScreen(DEMO_USERS.technicalSupport);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'd']);

  const sheetRow = page.getByTestId('menu-row-dayend.sheet');
  const depositRow = page.getByTestId('menu-row-dayend.deposit');
  const closeRow = page.getByTestId('menu-row-dayend.close');
  const reopenRow = page.getByTestId('menu-row-dayend.reopen');
  const closeHistoryRow = page.getByTestId('menu-row-dayend.close_history');
  await expect(sheetRow).toHaveClass(/dimmed/);
  await expect(sheetRow).toContainText('Needs production report access');
  await expect(depositRow).toHaveClass(/dimmed/);
  await expect(depositRow).toContainText('Needs deposit recording access');
  await expect(closeRow).toHaveClass(/dimmed/);
  await expect(closeRow).toContainText('Needs period close access');
  await expect(reopenRow).toHaveClass(/dimmed/);
  await expect(reopenRow).toContainText('Needs period close access');
  await expect(closeHistoryRow).toHaveClass(/dimmed/);
  await expect(closeHistoryRow).toContainText('Needs financial report access');

  const menu = page.getByRole('dialog', { name: 'Command menu' });
  const checks: Array<[string, string]> = [
    ['s', REPORT_PRODUCTION_REFUSAL],
    ['d', MONEY_DEPOSIT_REFUSAL],
    ['c', MONEY_CLOSE_REFUSAL],
    ['r', MONEY_CLOSE_REFUSAL],
    ['h', REPORT_FINANCIAL_REFUSAL],
  ];
  for (const [key, expected] of checks) {
    const cursor = await page.fetchCursor();
    await page.press(key);
    await untilRequestsSettle(page);
    await expect(menu).toBeVisible();
    await expect(menu.getByRole('status')).toHaveText(expected);
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
  }
});

test('slash and Find patient row refuse cleanly with Needs patient.view and send no request for technical support', async () => {
  await openNoScheduleScreen(DEMO_USERS.technicalSupport);
  await page.startKeyboardOnly();

  const cursor = await page.fetchCursor();
  await page.press('/');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
  await expect(menu.getByRole('status')).toHaveText(PATIENT_VIEW_REFUSAL);
  await expect(page.getByTestId('menu-row-find')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-find')).toContainText('Needs patient viewing access');
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);

  const menuCursor = await page.fetchCursor();
  await page.press('f');
  await untilRequestsSettle(page);
  await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
  await expect(menu.getByRole('status')).toHaveText(PATIENT_VIEW_REFUSAL);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), menuCursor), []);
});

it('the top-bar Find patient button is not rendered for technical support', () =>
  guard(page, 'top-bar Find patient button absent for technical support', async () => {
    await openNoScheduleScreen(DEMO_USERS.technicalSupport);
    await expect(page.getByTestId('find-patient-button')).toHaveCount(0);
  }));

test('technical support sees reports and worklists disabled, and schedule and recall dimmed, with no request', async () => {
  await openNoScheduleScreen(DEMO_USERS.technicalSupport);
  await page.startKeyboardOnly();
  await page.press('Control+Space');

  const reportsRow = page.getByTestId('menu-row-reports');
  await expect(reportsRow).toHaveClass(/disabled/);
  await expect(reportsRow).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-reports')).toHaveText(NO_REPORTS);
  const reportsCursor = await page.fetchCursor();
  await page.press('t');
  await untilRequestsSettle(page);
  await expect(page.getByTestId('command-menu')).toBeVisible();
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), reportsCursor), []);

  await page.press('g');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(page.getByTestId('menu-row-goto.schedule')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-goto.schedule')).toContainText('Needs schedule access');
  await expect(page.getByTestId('menu-row-goto.recall')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-goto.recall')).toContainText('Needs schedule access');
  const worklistsRow = page.getByTestId('menu-row-goto.worklists');
  await expect(worklistsRow).toHaveClass(/disabled/);
  await expect(worklistsRow).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-goto.worklists')).toHaveText(NO_WORKLISTS);

  const checks: Array<[string, string]> = [
    ['s', SCHEDULE_VIEW_REFUSAL],
    ['r', SCHEDULE_VIEW_REFUSAL],
  ];
  for (const [key, expected] of checks) {
    const cursor = await page.fetchCursor();
    await page.press(key);
    await untilRequestsSettle(page);
    await expect(menu).toBeVisible();
    await expect(menu.getByRole('status')).toHaveText(expected);
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
  }
  const worklistCursor = await page.fetchCursor();
  await page.press('w');
  await untilRequestsSettle(page);
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Go to');
  await expect(menu.getByRole('status')).not.toContainText(CLAIM_VIEW_REFUSAL);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), worklistCursor), []);
});

test('dental assistant, who holds schedule.view and chart.view and neither claim.view nor report.production, sees the unconfirmed worklist, Perio stage changes and Emergency visits', async () => {
  await openDayBook(page, DEMO_USERS.dentalAssistant);
  await page.startKeyboardOnly();
  const index = await pageJson(page, '/api/reports');
  assert.deepEqual(index.body, [UNCONFIRMED_ENTRY, PERIO_STAGE_ENTRY, EMERGENCY_VISITS_ENTRY, LAB_CASES_ENTRY, RECALL_OUTREACH_ENTRY, SCHEDULE_CALLS_ENTRY, REFERRALS_ENTRY, OVERDUE_TASKS_ENTRY, CLINICAL_QUALITY_ENTRY]);
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-row-reports')).not.toHaveClass(/disabled/);
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-unconfirmed')).toContainText('Unconfirmed call list');
  await expect(page.getByTestId('menu-row-unconfirmed')).toContainText('u');
  await expect(page.getByTestId('menu-row-perio_stage_changes')).toContainText('Perio stage changes');
  await expect(page.getByTestId('menu-row-perio_stage_changes')).toContainText('g');
  await expect(page.getByTestId('menu-row-emergency_visits')).toContainText('Emergency visits');
  await expect(page.getByTestId('menu-row-emergency_visits')).toContainText('y');
  await expect(page.getByTestId('menu-row-recall_outreach')).toContainText('Recall outreach');
  await expect(page.getByTestId('menu-row-recall_outreach')).toContainText('k');
  await expect(page.getByTestId('menu-row-schedule_calls')).toContainText('Schedule change call list');
  await expect(page.getByTestId('menu-row-schedule_calls')).toContainText('z');
  await expect(page.getByTestId('menu-row-production')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-denials')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-payer_variance')).toHaveCount(0);
  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-row-goto.worklists')).not.toHaveClass(/disabled/);
  await expect(page.getByTestId('menu-row-goto.worklists')).not.toHaveClass(/dimmed/);
  await page.press('w');
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-unconfirmed')).toContainText('Unconfirmed call list');
  await expect(page.getByTestId('menu-row-schedule_calls')).toContainText('Schedule change call list');
  await expect(page.getByTestId('menu-row-perio_stage_changes')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-emergency_visits')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-recall_outreach')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-production')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-denials')).toHaveCount(0);
});

const OWNER_PATIENT = 'Owen Mbeki';

test('outside accountant sees patient schedule dimmed with Needs schedule.view, hides next visit when search withholds it, and sends no request', async () => {
  await openNoScheduleScreen(DEMO_USERS.outsideAccountant);
  const search = await pageJson(page, `/api/people?q=${encodeURIComponent(OWNER_PATIENT)}`);
  assert.equal(search.status, 200);
  const match = (search.body as PeopleMatchPayload[]).find((person) => person.display_name === OWNER_PATIENT);
  assert.ok(match, `expected ${OWNER_PATIENT} in search results`);
  assert.equal(match.next_visit, null);
  assert.equal(match.next_visit_withheld, true);

  await page.startKeyboardOnly();
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, OWNER_PATIENT);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');

  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(page.getByTestId('menu-row-patient.schedule')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.schedule')).toContainText('Needs schedule access');
  await expect(page.getByTestId('menu-row-patient.next')).toHaveCount(0);

  const scheduleCursor = await page.fetchCursor();
  await page.press('s');
  await untilRequestsSettle(page);
  await expect(menu).toBeVisible();
  await expect(menu.getByRole('status')).toHaveText(SCHEDULE_VIEW_REFUSAL);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), scheduleCursor), []);
});

const MENU_HI = '[data-testid="command-menu"] .row.hi';
const MENU_HI_DIMMED_NOT_FAILED =
  '[data-testid="command-menu"] .row.hi.dimmed:not([data-testid="menu-row-provider-error"]):not([data-testid$=".provider-error"])';

async function findAndOpenPatientMenu(query: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, query);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
}

async function highlightedRowTestId(): Promise<string> {
  const id = await page.locator(MENU_HI).attribute('data-testid');
  assert.ok(id !== null, 'expected a highlighted row');
  return id;
}

async function walkMenuHighlights(key: 'ArrowDown' | 'ArrowUp', maxSteps = 25): Promise<string[]> {
  const start = await highlightedRowTestId();
  const visited = [start];
  let current = start;
  for (let step = 0; step < maxSteps; step += 1) {
    await page.press(key);
    await page
      .locator(MENU_HI)
      .matches(`result.found && result.node.getAttribute('data-testid') !== ${JSON.stringify(current)}`);
    current = await highlightedRowTestId();
    if (current === start) return visited;
    visited.push(current);
  }
  throw new Error(`highlight did not wrap back to ${start} within ${maxSteps} ${key} presses: ${visited.join(', ')}`);
}

test('stock front desk patient menu highlights Book appointment, skips dimmed rows on arrows, acts on Enter, keeps c refusal and sets aria-disabled on Chart', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  await findAndOpenPatientMenu('Marisol');

  const chartRow = page.getByTestId('menu-row-patient.chart');
  await expect(chartRow).toHaveAttribute('aria-disabled', 'true');
  await chartRow.matches("result.found && !result.node.hasAttribute('disabled')");
  const predetRow = page.getByTestId('menu-row-patient.predetermination');
  await expect(predetRow).toHaveClass(/dimmed/);
  await expect(predetRow).toHaveAttribute('aria-disabled', 'true');
  const predetRequestRow = page.getByTestId('menu-row-patient.predetermination_request');
  await expect(predetRequestRow).toHaveClass(/dimmed/);
  await expect(predetRequestRow).toHaveAttribute('aria-disabled', 'true');

  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  assert.equal(await highlightedRowTestId(), 'menu-row-patient.book');

  const downOrder = await walkMenuHighlights('ArrowDown');
  assert.ok(downOrder.length >= 2, `expected multiple enabled rows, got ${downOrder.join(', ')}`);
  assert.equal(downOrder[0], 'menu-row-patient.book');
  assert.equal(downOrder.includes('menu-row-patient.chart'), false);
  assert.equal(downOrder.includes('menu-row-patient.predetermination'), false);
  assert.equal(downOrder.includes('menu-row-patient.predetermination_request'), false);

  const upOrder = await walkMenuHighlights('ArrowUp');
  assert.equal(upOrder[0], 'menu-row-patient.book');
  assert.equal(upOrder.includes('menu-row-patient.chart'), false);
  assert.equal(upOrder.includes('menu-row-patient.predetermination'), false);
  assert.equal(upOrder.includes('menu-row-patient.predetermination_request'), false);
  assert.deepEqual(upOrder, [downOrder[0], ...downOrder.slice(1).reverse()]);

  const enterCursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const posts = (await page.fetchLog()).slice(enterCursor).filter((entry) => entry.method !== 'GET' && entry.url.includes('/api/'));
  assert.deepEqual(posts, []);

  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  const titleBeforeC = await page.getByTestId('menu-title').text();
  const cursor = await page.fetchCursor();
  await page.press('c');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole('status')).toHaveText(CHART_VIEW_REFUSAL);
  await expect(page.getByTestId('menu-title')).toHaveText(titleBeforeC);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
});

it('clicking the permission-dimmed Chart row as stock front desk shows the refusal sentence with no request', () =>
  guard(page, 'clicking the permission-dimmed Chart row as stock front desk', async () => {
    await openDayBook(page, DEMO_USERS.stockFrontDesk);
    await findAndOpenPatientMenu('Marisol');
    const chartRow = page.getByTestId('menu-row-patient.chart');
    await expect(chartRow).toHaveAttribute('aria-disabled', 'true');
    await chartRow.matches("result.found && !result.node.hasAttribute('disabled')");

    const titleBefore = await page.getByTestId('menu-title').text();
    const cursor = await page.fetchCursor();
    await chartRow.click();
    await untilRequestsSettle(page);
    const menu = page.getByRole('dialog', { name: 'Command menu' });
    await expect(menu).toBeVisible();
    await expect(menu.getByRole('status')).toHaveText(CHART_VIEW_REFUSAL);
    await expect(page.getByTestId('menu-title')).toHaveText(titleBefore);
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
  }));

test('technical support Day end submenu opens with no highlighted row and Enter does nothing', async () => {
  await openNoScheduleScreen(DEMO_USERS.technicalSupport);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'd']);
  await expect(page.getByTestId('menu-row-dayend.sheet')).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Day end');
  await expect(page.locator(MENU_HI)).toHaveCount(0);
  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);

  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Day end');
  await expect(page.locator(MENU_HI)).toHaveCount(0);
  await expect(menu.getByRole('status')).toHaveCount(0);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
});

test('no non-failure patient menu row is both highlighted and dimmed for Front desk, Billing, Owner and Technical support', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  await findAndOpenPatientMenu('Marisol');
  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  assert.equal(await highlightedRowTestId(), 'menu-row-patient.book');

  await page.reset();
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  await findAndOpenPatientMenu('Marisol');
  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  await expect(page.locator(MENU_HI)).toHaveCount(1);

  await page.reset();
  await openDayBook(page, DEMO_USERS.owner);
  await page.startKeyboardOnly();
  await findAndOpenPatientMenu(OWNER_PATIENT);
  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  await expect(page.locator(MENU_HI)).toHaveCount(1);

  await page.reset();
  await openNoScheduleScreen(DEMO_USERS.technicalSupport);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  await expect(page.locator(MENU_HI)).toHaveCount(0);
});

test('failed patient search keeps the provider failure row dimmed and highlighted and Enter dismisses the menu with no request', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/api/people?', respond: internalError() },
  ]);
  try {
    await page.startKeyboardOnly();
    await page.press('/');
    const filter = page.getByTestId('menu-filter');
    await expect(filter).toBeVisible();
    await typeIntoFocused(page, filter, 'Marisol');

    const failureRow = page.getByTestId('menu-row-find.provider-error');
    await expect(failureRow).toBeVisible();
    await expect(failureRow).toHaveText('Could not load Marisol.');
    await expect(failureRow).toHaveClass(/\bdimmed\b/);
    await expect(failureRow).toHaveClass(/\bhi\b/);
    await expect(page.locator('[data-testid="command-menu"] .row')).toHaveCount(1);
    await expect(page.locator(MENU_HI)).toHaveCount(1);
    assert.equal(await highlightedRowTestId(), 'menu-row-find.provider-error');
    await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);

    const cursor = await page.fetchCursor();
    await page.press('Enter');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await untilRequestsSettle(page);
    assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
  } finally {
    await page.setFetchRules([]);
  }
});

async function signInWithDemoRole(roleName: string): Promise<void> {
  await page.open('/');
  const button = demoRole(page, roleName);
  await expect(button).toBeVisible();
  await button.click();
  await page.waitUntilAll([PERMISSIONS_PROBE], `loaded permissions for ${roleName}`);
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
}

async function assertPatientMenuEnterOpensDetails(roleName: string): Promise<void> {
  await signInWithDemoRole(roleName);
  await page.startKeyboardOnly();
  await findAndOpenPatientMenu(OWNER_PATIENT);

  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  assert.equal(await highlightedRowTestId(), 'menu-row-patient.details');

  await page.press('Enter');
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('patient-card-name')).toHaveText(OWNER_PATIENT);
  await expect(page.getByTestId('current-patient-name')).toHaveText(OWNER_PATIENT);
  const patientId = await page.getByTestId('current-patient').attribute('data-patient-id');
  assert.ok(patientId !== null && patientId !== '', 'expected current patient chip to keep patient id');
  await untilRequestsSettle(page);
  await expect(page.locator('[role="alert"]')).toHaveCount(0);
  const forbidden = (await page.fetchLog())
    .filter((entry) => entry.status === 403)
    .map((entry) => `${entry.method} ${entry.url}`);
  assert.deepEqual(forbidden, []);
}

test('owner finds a patient, highlights Chart in the Patient menu, and Enter opens the chart while keeping the patient chip', async () => {
  await signInWithDemoRole('Owner');
  await page.startKeyboardOnly();
  await findAndOpenPatientMenu(OWNER_PATIENT);

  await expect(page.locator(MENU_HI_DIMMED_NOT_FAILED)).toHaveCount(0);
  assert.equal(await highlightedRowTestId(), 'menu-row-patient.chart');

  await page.press('Enter');
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('current-patient-name')).toHaveText(OWNER_PATIENT);
  const patientId = await page.getByTestId('current-patient').attribute('data-patient-id');
  assert.ok(patientId !== null && patientId !== '', 'expected current patient chip to keep patient id');
  await untilRequestsSettle(page);
  await expect(page.locator('[role="alert"]')).toHaveCount(0);
  const forbidden = (await page.fetchLog())
    .filter((entry) => entry.status === 403)
    .map((entry) => `${entry.method} ${entry.url}`);
  assert.deepEqual(forbidden, []);
});

test('outside accountant finds a patient, highlights Details in the Patient menu, and Enter opens the patient card while keeping the patient chip', async () => {
  await assertPatientMenuEnterOpensDetails('Outside accountant');
});
