import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { undoWrites } from './appointment-undo.ts';
import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { demoRole } from './demo-users.ts';
import { noChartText } from '../src/lib/chart/noChart.ts';
import { RECALL_ALREADY_BOOKED } from '../src/lib/menu/registry.ts';
import { ENTRY_DATE_REFUSAL } from '../src/lib/chart/entryDate.ts';
import {
  delay,
  openMarisolAsClinician,
  openNamedChart,
  signIn,
  signInClinician,
} from './chart.ts';
import {
  bindKeyboardTests,
  liveBook,
  visitCard,
  runKeyboardTest,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  visitAllowing,
} from './keyboard.ts';

const page = new Browser('prakari-keyboard-menu', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

function testRestoringItself(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, (cursor) => [() => undoWrites(page, cursor)]));
}

function addDays(iso: string, days: number): string {
  const [year, month, day] = iso.split('-').map(Number);
  return new Date(Date.UTC(year, month - 1, day + days)).toISOString().slice(0, 10);
}

function wednesdayOf(iso: string): string {
  const [year, month, day] = iso.split('-').map(Number);
  const sinceMonday = (new Date(Date.UTC(year, month - 1, day)).getUTCDay() + 6) % 7;
  return addDays(iso, 2 - sinceMonday);
}

async function dayBookDate(): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date);
  return date;
}

async function findAndChoose(name: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
}

const HIGHLIGHTED_RECALL_ROW = '[data-testid="recall-row"][data-highlighted="true"]';
const RECALL_MOVE_BUDGET_MS = 10_000;

async function recallLoaded(): Promise<void> {
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
}

async function openRecall(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'r']);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await recallLoaded();
}

async function highlightedPatient(): Promise<string | null> {
  const read = await page.evalScript(`document.querySelector('${HIGHLIGHTED_RECALL_ROW}')?.dataset.patient ?? null`);
  return read.result as string | null;
}

async function moveRecallHighlight(key: 'j' | 'k'): Promise<string | null> {
  const before = await highlightedPatient();
  await page.press(key);
  const deadline = Date.now() + RECALL_MOVE_BUDGET_MS;
  while (Date.now() < deadline) {
    const after = await highlightedPatient();
    if (after !== before) return after;
    await delay(50);
  }
  return before;
}

async function highlightBookablePatient(): Promise<void> {
  const highlighted = page.locator(HIGHLIGHTED_RECALL_ROW);
  const rows = await page.getByTestId('recall-row').count();
  for (let step = 0; step < rows; step += 1) {
    if ((await highlighted.attribute('data-bookable')) === 'true') return;
    if (step < rows - 1) await moveRecallHighlight('j');
  }
  throw new Error('no bookable patient in the recall list');
}

async function screenRootHasFocus(): Promise<void> {
  await expect(page.locator('.app-shell')).toBeFocused();
}

test('Cmd-K on the chart opens the menu at the root instead of focusing the quick line', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Control+k');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Chart');
  for (const id of ['find', 'goto', 'view', 'record', 'help', 'signout']) {
    await expect(page.getByTestId(`menu-row-${id}`)).toBeVisible();
  }
  await expect(page.getByTestId('menu-row-appointment')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-opening')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
});

test('Space on the chart focuses the quick line, Space on the empty quick line does nothing and Control+Space opens the menu', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('Space');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-title')).toHaveText('Chart');
  await expect(page.getByTestId('quick-line')).toHaveValue('');
});

test('Space in a quick line with text types a space and leaves the menu closed', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), '14 ');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});

test('slash and question mark work on the chart outside text fields and type into the quick line', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), '/?');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('key-list')).toHaveCount(0);
});

test('finding a patient from the chart with slash and with f and choosing the chart opens that patient chart', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('/');
  await findAndChoose('Marchetti');
  await expect(page.getByTestId('menu-row-patient.chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toContainText('Marisol Vega');
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText('Tobias Marchetti');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.press('Control+k');
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await findAndChoose('Vega');
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText('Marisol Vega');
});

test('g s from the chart returns to the day book', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'g', 's']);
  await expect(page.getByTestId('date-label')).toBeVisible();
  await expect(page.getByTestId('chart')).toHaveCount(0);
});

test('g r from the chart opens the recall list on the day book', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'g', 'r']);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await expect(page.getByTestId('chart')).toHaveCount(0);
});

testRestoringItself('v t shows the primary teeth of a nine-year-old and a second v t hides them again', async () => {
  await signInClinician(page);
  await openNamedChart(page, 'Theo Lindqvist');
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'v']);
  await expect(page.getByTestId('menu-row-view.primary')).toHaveAttribute('aria-pressed', 'false');
  await page.press('t');
  await expect(page.getByTestId('tooth-A')).toHaveCount(1);
  await pressSequence(page, ['Control+k', 'v']);
  await expect(page.getByTestId('menu-row-view.primary')).toHaveAttribute('aria-pressed', 'true');
  await page.press('t');
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await expect(page.getByTestId('show-primary-teeth')).not.toBeChecked();
});

test('v does not offer primary teeth on an adult chart', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'v']);
  await expect(page.getByTestId('menu-row-view.entry_date')).toBeVisible();
  await expect(page.getByTestId('menu-row-view.primary')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-view.operatory')).toHaveCount(0);
});

test('v e picks a perio exam from the list and shows it read-only', async () => {
  await signInClinician(page);
  await openNamedChart(page, 'Leilani Kahale');
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expect(page.getByTestId('perio-exam-date')).toContainText('New exam ');
  await pressSequence(page, ['Control+k', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('1');
  await expect(page.getByTestId('perio-exam-date')).toContainText('Exam ');
  await expect(page.getByTestId('perio-readonly')).toBeVisible();
});

test('v a sets the entry date from typed text and refuses a date that is not YYYY-MM-DD', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'v', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Entry date');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '2026-01-05');
  await page.press('Enter');
  await expect(page.getByTestId('entry-date')).toHaveValue('2026-01-05');
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await pressSequence(page, ['Control+k', 'v', 'a']);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'tomorrow');
  await page.press('Enter');
  await expect(page.getByTestId('chart-status')).toHaveText(ENTRY_DATE_REFUSAL);
  await expect(page.getByTestId('entry-date')).toHaveValue('2026-01-05');
});

test('Esc from a menu opened at the root goes back one level at a time and closes at the root', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'r', 'p']);
  await expect(page.locator('.crumbs')).toContainText(/Chart.*Record.*Plan/);
  await page.press('Escape');
  await expect(page.locator('.crumbs')).toContainText(/Chart.*Record/);
  await expect(page.getByTestId('menu-row-record.plan')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('menu-row-record')).toBeVisible();
  await expect(page.getByTestId('menu-row-goto')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});

test('q asks for the confirmation and then signs out', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Escape');
  await expect(page.getByTestId('menu-confirm')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toBeVisible();
  await page.press('q');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
});

test('g o lists the offices and switches the schedule to the one picked', async () => {
  await signIn(page);
  const book = await liveBook(page);
  const secondId = `${book.office_id.slice(0, -1)}${book.office_id.endsWith('Z') ? 'Y' : 'Z'}`;
  const offices = [
    { id: book.office_id, name: 'Riverbend', timezone: 'America/Chicago' },
    { id: secondId, name: 'Second Street', timezone: 'America/Chicago' },
  ];
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { body: offices } },
    { urlIncludes: `/api/day-book?office_id=${secondId}`, method: 'GET', respond: { body: { ...book, office_id: secondId } } },
  ]);
  await page.reload();
  await expect(page.getByTestId('date-label')).toBeVisible();
  await expect(page.locator('#office-select')).toHaveValue(book.office_id);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'g', 'o']);
  await expect(page.getByTestId('menu-title')).toHaveText('Office');
  await expect(page.getByTestId(`menu-row-${book.office_id}`)).toBeVisible();
  await page.press('s');
  await expect(page.locator('#office-select')).toHaveValue(secondId);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});

test('the recall list is worked and left with keys', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await openRecall();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
  await pressSequence(page, ['Control+Space', 'l']);
  await expect(page.getByTestId('menu-row-recall.due')).toHaveAttribute('aria-pressed', 'true');
  await page.press('u');
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'unbooked');
  await recallLoaded();
  await pressSequence(page, ['Control+Space', 'l']);
  await expect(page.getByTestId('menu-row-recall.unbooked')).toHaveAttribute('aria-pressed', 'true');
  await page.press('d');
  await expect(page.getByTestId('recall-list')).toHaveAttribute('data-view', 'due');
  await recallLoaded();
  await expect(page.locator(HIGHLIGHTED_RECALL_ROW)).toHaveCount(1);
  const first = await highlightedPatient();
  const second = await moveRecallHighlight('j');
  assert.notEqual(second, first);
  await page.press('k');
  await expect(page.locator(HIGHLIGHTED_RECALL_ROW)).toHaveAttribute('data-patient', first ?? '');
  await highlightBookablePatient();
  await pressSequence(page, ['Control+Space', 'l', 'b']);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('recall-list')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toBeVisible();
  await openRecall();
  await pressSequence(page, ['Control+Space', 'l', 'c']);
  await expect(page.getByTestId('recall-list')).toHaveCount(0);
});

test('g s closes the recall list', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await openRecall();
  await pressSequence(page, ['Control+Space', 'g', 's']);
  await expect(page.getByTestId('recall-list')).toHaveCount(0);
});

test('the opening filter is removed with o x', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'o', '3']);
  await expect(page.getByTestId('opening-filter')).toHaveAttribute('data-minutes', '30');
  await pressSequence(page, ['Control+Space', 'o']);
  await expect(page.getByTestId('menu-row-opening.clear')).toBeVisible();
  await page.press('x');
  await expect(page.getByTestId('opening-filter')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'o']);
  await expect(page.getByTestId('menu-row-opening.clear')).toHaveCount(0);
});

test('the week view opens a day chosen from the g Alt+d list', async () => {
  await signIn(page);
  const date = await dayBookDate();
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-row-goto.date')).toBeVisible();
  await pressSequence(page, ['Escape', 'Escape', 'Control+Space', 'v', 'w']);
  await expect(page.getByTestId('week-view')).toBeVisible();
  await pressSequence(page, ['Control+Space', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Go to');
  await page.press('Alt+d');
  await expect(page.getByTestId('menu-title')).toHaveText('Day');
  await page.press('3');
  await expect(page.getByTestId('week-view')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', wednesdayOf(date));
});

const APPOINTMENT_ACTIONS = [
  { action: 'confirm', key: 'c' },
  { action: 'left_message', key: 'l' },
  { action: 'arrive', key: 'r' },
  { action: 'seat', key: 's' },
  { action: 'check_out', key: 'o' },
  { action: 'reschedule', key: 'm' },
  { action: 'no_show', key: 'n' },
  { action: 'cancel', key: 'x' },
];

test('an appointment action the visit does not allow stays listed and disabled with its reason and its letter does nothing', async () => {
  await signIn(page);
  const permits = (visit: AppointmentPayload, action: string) => visit.allowed_actions.some((allowed) => allowed === action);
  const visit = (await liveBook(page)).appointments.find(
    (entry) =>
      entry.status !== 'cancelled' &&
      permits(entry, 'arrive') &&
      APPOINTMENT_ACTIONS.some((candidate) => !permits(entry, candidate.action)),
  );
  assert.ok(visit);
  const blocked = APPOINTMENT_ACTIONS.find((entry) => !permits(visit, entry.action));
  const allowed = APPOINTMENT_ACTIONS.filter((entry) => permits(visit, entry.action));
  assert.ok(blocked);
  assert.ok(allowed.length > 1);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a']);
  const row = page.getByTestId(`menu-row-appointment.${blocked.action}`);
  await expect(row).toHaveAttribute('disabled', '');
  await expect(page.getByTestId(`menu-reason-appointment.${blocked.action}`)).toHaveText('Not allowed for this visit now');
  await page.getByTestId('menu-row-appointment.arrive').matches("result.found && !result.node.hasAttribute('disabled')");
  await expect(page.locator('[data-testid^="menu-row-"].hi')).toHaveAttribute('data-testid', `menu-row-appointment.${allowed[0]?.action}`);
  const cursor = await page.fetchCursor();
  await page.press(blocked.key);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment');
  await expect(page.getByTestId('menu-filter')).toHaveValue('');
  await expect(row).toBeVisible();
  const posts = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST');
  assert.deepEqual(posts, []);
  await page.press('r');
  await expect(page.getByTestId('appointment-toast')).toContainText(`Arrived: ${visit.patient_name}`);
});

test('Enter in the keybinding list runs the highlighted row', async () => {
  await signIn(page);
  const date = await dayBookDate();
  await page.startKeyboardOnly();
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('key-filter'), 'next day');
  await expect(page.getByTestId('key-binding')).toHaveCount(1);
  await page.press('Enter');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', addDays(date, 1));
});

test('the arrow keys move the highlighted keybinding before Enter runs it', async () => {
  await signIn(page);
  const date = await dayBookDate();
  await expect(page.getByTestId('panel-name')).toHaveCount(0);
  await page.startKeyboardOnly();
  await page.press('?');
  await typeIntoFocused(page, page.getByTestId('key-filter'), 'next');
  await expect(page.getByTestId('key-binding')).toHaveCount(2);
  await expect(page.locator('[data-testid="key-binding"].hi')).toHaveAttribute('data-path', 'g n');
  await page.press('ArrowDown');
  await expect(page.locator('[data-testid="key-binding"].hi')).toHaveAttribute('data-path', 'g j');
  await page.press('Enter');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByTestId('panel-name')).toBeVisible();
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', date);
});

test('Control+Space still opens the menu after a toolbar button was clicked with the pointer', async () => {
  await signIn(page);
  await page.getByRole('button', { name: 'Switch to compact density' }).click();
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
});

test('Space on the chart still focuses the quick line after a chart tab button was clicked with the pointer', async () => {
  await openMarisolAsClinician(page);
  await page.getByTestId('perio-tab').click();
  await page.getByTestId('chart-tab').click();
  await page.startKeyboardOnly();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
});

test('focus returns to the screen root after the menu, the key list and a confirm close', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await page.press('Escape');
  await screenRootHasFocus();
  await page.press('?');
  await page.press('Escape');
  await screenRootHasFocus();
  const visit = await visitAllowing(page, 'cancel');
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'a', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toContainText(`Cancel ${visit.patient_name} at`);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await screenRootHasFocus();
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
});

test('a menu route typed into the address opens its menu and one under a hidden parent opens nothing', async () => {
  await signIn(page);
  await page.open('/#menu=view');
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await page.startKeyboardOnly();
  await pressSequence(page, ['Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await page.open('/#menu=record.plan');
  await delay(750);
  await expect(page.getByTestId('date-label')).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
});

function pointerTest(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

pointerTest('after a pointer click on a visit card Enter opens the selected visit chart', async () => {
  await signIn(page);
  const visits = (await liveBook(page)).appointments
    .filter((entry) => entry.status !== 'cancelled')
    .sort((left, right) => left.starts_local.localeCompare(right.starts_local) || left.appointment_id.localeCompare(right.appointment_id));
  const first = visits[0];
  const second = visits[1];
  assert.ok(first && second);
  assert.notEqual(first.patient_name, second.patient_name);
  await visitCard(page, first).click();
  await expect(page.getByTestId('panel-name')).toHaveText(first.patient_name);
  await page.press('j');
  await expect(page.getByTestId('panel-name')).toHaveText(second.patient_name);
  await page.press('Enter');
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toHaveText(second.patient_name);
});

pointerTest('after a pointer click on a toolbar button Enter no longer presses that button', async () => {
  await signIn(page);
  const date = await dayBookDate();
  await page.getByRole('button', { name: 'Next day' }).click();
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', addDays(date, 1));
  await page.press('Enter');
  await delay(300);
  await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', addDays(date, 1));
  await screenRootHasFocus();
});

test('after a pointer click on a visit card Control+Space opens the menu with that visit appointment rows', async () => {
  await signIn(page);
  const visit = await visitAllowing(page, 'arrive');
  await visitCard(page, visit).click();
  await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment');
  await page.getByTestId('menu-row-appointment.arrive').matches("result.found && !result.node.hasAttribute('disabled')");
});

test('finding a patient with no chart from the chart says so and stays on the current chart', async () => {
  await openMarisolAsClinician(page);
  const person = { person_id: 'p-none', patient_id: 'patient-none', chart_id: null, display_name: 'Ada Nochart', chart_number: null, birth_date: null, next_visit: null };
  await page.setFetchRules([{ urlIncludes: '/api/people?', method: 'GET', respond: { body: [person] } }]);
  await page.startKeyboardOnly();
  await page.press('/');
  await findAndChoose('Nochart');
  await page.press('c');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveText(noChartText('Ada Nochart'));
  await expect(page.getByTestId('chart-patient')).toContainText('Marisol Vega');
});

test('booking from recall is disabled with the reason when the highlighted patient already has a visit', async () => {
  await signIn(page);
  await page.startKeyboardOnly();
  await openRecall();
  const highlighted = page.locator(HIGHLIGHTED_RECALL_ROW);
  const rows = await page.getByTestId('recall-row').count();
  for (let step = 0; step < rows - 1 && (await highlighted.attribute('data-bookable')) !== 'false'; step += 1) await moveRecallHighlight('j');
  await expect(highlighted).toHaveAttribute('data-bookable', 'false');
  await pressSequence(page, ['Control+Space', 'l']);
  const book = page.getByTestId('menu-row-recall.book');
  await expect(book).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-recall.book')).toHaveText(RECALL_ALREADY_BOOKED);
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText('Recall list');
  await expect(book).toBeVisible();
});

test('searching dental synonyms in the command menu surfaces and activates the matching command', async () => {
  await signIn(page);
  await page.startKeyboardOnly();

  await page.press('Control+Space');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'recare');
  await expect(page.locator('[data-testid^="menu-row-"].hi')).toHaveAttribute('data-testid', 'menu-row-goto.recall');
  await page.press('Enter');
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('recall-list')).toHaveCount(0);

  await page.press('/');
  await findAndChoose('Marisol');
  await expect(page.getByTestId('menu-row-patient.ledger')).toBeVisible();
  await pressSequence(page, ['Escape', 'Escape', 'Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await page.press('Control+Space');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'walkout');
  await expect(page.locator('[data-testid^="menu-row-"].hi')).toHaveAttribute('data-testid', 'menu-row-patient.ledger');
  await page.press('Enter');
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);

  await page.press('Control+Space');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'eob');
  await expect(page.locator('[data-testid^="menu-row-"].hi')).toHaveAttribute('data-testid', 'menu-row-patient.claims');
  await page.press('Enter');
  await expect(page.getByTestId('claims-card')).toBeVisible();
});
