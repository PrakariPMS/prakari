import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { ReportPayload } from '../src/lib/api/types.ts';
import { reportTable } from '../src/lib/menu/reports.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence } from './keyboard.ts';

const page = new Browser('prakari-keyboard-lab-worklist', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const REPORT_PATH = '/api/reports/lab_cases';
const WORKLIST_COLUMNS = ['patient', 'items', 'lab', 'lab_phone', 'stage', 'since', 'due', 'lab_cost', 'why'];
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';

async function read<T>(expression: string): Promise<T> {
  return (await page.evalScript(expression)).result as T;
}

async function columnKeys(): Promise<string[]> {
  return read(
    `Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`,
  );
}

async function shownRows(): Promise<string[][]> {
  return read(
    `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
  );
}

async function totalsShown(): Promise<string[]> {
  return page.locator('[data-testid="report-totals"] td').allTextContents();
}

async function waitForReportRead(cursor: number, path = REPORT_PATH): Promise<Record<string, string>> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const entry = (await page.fetchLog())
      .slice(cursor)
      .find((item) => item.method === 'GET' && item.done && new URL(item.url, 'http://local').pathname.endsWith(path));
    if (entry) {
      assert.equal(entry.status, 200);
      return Object.fromEntries(new URL(entry.url, 'http://local').searchParams);
    }
    await delay(50);
  }
  throw new Error(`the card never read ${path}`);
}

async function liveReport(query = ''): Promise<ReportPayload> {
  const response = await pageJson(page, `${REPORT_PATH}${query}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as ReportPayload;
}

test('Control+Space g w l lists both stalled and uninvoiced demo lab cases with lab phone and o opens the patient', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const live = await liveReport();
  assert.equal(live.rows.length, 2);
  assert.equal(live.rows[0]?.cells[0], 'Elspeth Bramwell');
  assert.equal(live.rows[0]?.cells[3], '312-555-0142');
  assert.equal(live.rows[0]?.cells[8], 'No invoice 30 days after sending');
  assert.equal(live.rows[1]?.cells[0], 'Nia Calder');
  assert.equal(live.rows[1]?.cells[3], '312-555-0142');
  assert.equal(live.rows[1]?.cells[8], 'No change in 5 business days');

  await page.startKeyboardOnly();

  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'g', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  const rowOption = page.getByTestId('menu-row-lab_cases');
  await expect(rowOption).toContainText('Lab cases');
  await expect(rowOption).toContainText('l');
  await page.press('l');

  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual(await waitForReportRead(cursor), {});
  await expect(page.getByTestId('report-title')).toHaveText('Lab cases');
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'lab_cases');
  assert.deepEqual(await columnKeys(), WORKLIST_COLUMNS);
  assert.deepEqual(
    await shownRows(),
    reportTable(live).rows.map((row) => row.cells),
  );

  await page.press('o');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', String(live.rows[0]?.patient_id));
  await expect(page.getByTestId('current-patient-name')).toHaveText('Elspeth Bramwell');

  await pressSequence(page, ['Control+Space', 'g', 'w', 'l']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  await page.press('j');
  await page.press('o');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', String(live.rows[1]?.patient_id));
  await expect(page.getByTestId('current-patient-name')).toHaveText('Nia Calder');
});

test('f g l, f g p and f g m show grouped lab costs with totals and f x returns to the worklist, while d h opens Close history', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const byLabLive = await liveReport('?group_by=lab');
  const byDentistLive = await liveReport('?group_by=dentist');
  const byMonthLive = await liveReport('?group_by=month');
  assert.deepEqual(byLabLive.totals, [null, 1, 42_000]);
  assert.deepEqual(byDentistLive.totals, [null, 1, 42_000]);
  assert.deepEqual(byMonthLive.totals, [null, 1, 42_000]);

  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-close_history')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-lab_cases')).toContainText('Lab cases');
  await page.press('l');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);

  let cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await expect(page.getByTestId('menu-row-dentist')).toContainText('By dentist');
  await expect(page.getByTestId('menu-row-dentist')).toContainText('p');
  await expect(page.getByTestId('menu-row-lab')).toContainText('By lab');
  await expect(page.getByTestId('menu-row-lab')).toContainText('l');
  await expect(page.getByTestId('menu-row-month')).toContainText('By month');
  await expect(page.getByTestId('menu-row-month')).toContainText('m');
  await page.press('l');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual(await waitForReportRead(cursor), { group_by: 'lab' });
  await expect(page.getByTestId('report-subtitle')).toContainText('By lab');
  assert.deepEqual(await columnKeys(), ['lab', 'cases', 'lab_cost']);
  assert.deepEqual(await shownRows(), [['Dental Arts', '1', '$420.00']]);
  assert.deepEqual(await totalsShown(), ['Total', '1', '$420.00']);

  cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press('p');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual(await waitForReportRead(cursor), { group_by: 'dentist' });
  await expect(page.getByTestId('report-subtitle')).toContainText('By dentist');
  assert.deepEqual(await columnKeys(), ['dentist', 'cases', 'lab_cost']);
  assert.deepEqual(await shownRows(), [['Dr. Naomi Abernathy', '1', '$420.00']]);
  assert.deepEqual(await totalsShown(), ['Total', '1', '$420.00']);

  cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press('m');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual(await waitForReportRead(cursor), { group_by: 'month' });
  await expect(page.getByTestId('report-subtitle')).toContainText('By month');
  assert.deepEqual(await columnKeys(), ['month', 'cases', 'lab_cost']);
  assert.deepEqual(
    await shownRows(),
    reportTable(byMonthLive).rows.map((row) => row.cells),
  );
  assert.deepEqual(await totalsShown(), ['Total', '1', '$420.00']);

  cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('x');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual(await waitForReportRead(cursor), {});
  assert.deepEqual(await columnKeys(), WORKLIST_COLUMNS);

  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  const closeCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'd', 'h']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual(await waitForReportRead(closeCursor, '/api/reports/close_history'), {});
  await expect(page.getByTestId('report-title')).toHaveText('Close history');
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'close_history');
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});
