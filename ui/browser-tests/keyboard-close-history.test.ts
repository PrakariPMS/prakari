import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { DaySheetPayload, ReportPayload, SessionPayload } from '../src/lib/api/types.ts';
import { reportTable } from '../src/lib/menu/reports.ts';
import { shiftDate, shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-close-history', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const REPORT_PATH = '/api/reports/close_history';
const COLUMNS = ['day', 'closed_by', 'closed_at', 'closed_through'];

async function read<T>(expression: string): Promise<T> {
  return (await page.evalScript(expression)).result as T;
}

async function columnKeys(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`);
}

async function shownRows(): Promise<string[][]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
}

async function rowCells(key: string): Promise<string[]> {
  return read(
    `Array.from(document.querySelectorAll('[data-testid="report-row"][data-key="' + ${JSON.stringify(key)} + '"] td')).map((cell) => cell.textContent)`,
  );
}

async function captureCloseHistoryBodies(): Promise<void> {
  const installed = await read<boolean>(`(() => {
    const previous = window.fetch.bind(window);
    window.fetch = async (...args) => {
      const response = await previous(...args);
      const raw = args[0];
      const url = typeof raw === 'string' ? raw : raw instanceof Request ? raw.url : String(raw);
      if (url.includes(${JSON.stringify(REPORT_PATH)})) {
        const text = await response.clone().text();
        const log = globalThis.__abFetchLog || [];
        for (let index = log.length - 1; index >= 0; index -= 1) {
          if (String(log[index].url).includes(${JSON.stringify(REPORT_PATH)}) && log[index].responseBody === '') {
            log[index].responseBody = text;
            break;
          }
        }
      }
      return response;
    };
    return true;
  })()`);
  assert.equal(installed, true);
}

async function fetchedCloseHistory(cursor: number): Promise<ReportPayload> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const entry = (await page.fetchLog())
      .slice(cursor)
      .find((item) => item.method === 'GET' && item.done && item.url.includes(REPORT_PATH) && item.responseBody !== '');
    if (entry) {
      assert.equal(entry.status, 200, entry.responseBody);
      return JSON.parse(entry.responseBody) as ReportPayload;
    }
    await delay(50);
  }
  throw new Error('close_history response body was never captured');
}

async function liveToday(): Promise<string> {
  const officeId = (await liveBook(page)).office_id;
  const response = await pageJson(page, `/api/day-sheet?office_id=${encodeURIComponent(officeId)}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return (response.body as DaySheetPayload).day;
}

async function signedInUserName(): Promise<string> {
  const response = await pageJson(page, '/api/session');
  assert.equal(response.status, 200, JSON.stringify(response.body));
  const name = (response.body as SessionPayload).user_name;
  assert.ok(name.length > 0);
  return name;
}

test('after the manager closes the books through today, Control+Space d h lists today as closed by the manager at the time the server recorded', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const managerName = await signedInUserName();
  const today = await liveToday();
  const yesterday = shiftDate(today, -1);
  await captureCloseHistoryBodies();

  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'd', 'c']);
  await expect(page.getByTestId('menu-title')).toContainText('Office day');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Close through');
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toContainText('Nothing can be posted on or before it.');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(`Not closed. Outstanding through ${shortDate(today)}`);
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason for closing with these outstanding');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Closing with the demo fees still unbilled');
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toContainText(`Close the books through ${shortDate(today)} with 11 items outstanding? Your name and reason are recorded.`);
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText('Closed the books through');

  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText('Day end');
  const rowOption = page.getByTestId('menu-row-dayend.close_history');
  await expect(rowOption).toContainText('Close history');
  await expect(rowOption).toContainText('h');
  await page.press('h');

  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Close history');
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'close_history');

  const fetched = await fetchedCloseHistory(cursor);
  assert.equal(fetched.name, 'close_history');
  assert.deepEqual(
    fetched.columns.map((column) => column.key),
    COLUMNS,
  );
  assert.deepEqual(await columnKeys(), COLUMNS);
  assert.deepEqual(
    await shownRows(),
    reportTable(fetched).rows.map((row) => row.cells),
  );

  const todayRow = fetched.rows.find((row) => row.key === today);
  assert.ok(todayRow, `expected today ${today} in close_history rows`);
  const todayClosedAt = todayRow.cells[2];
  assert.equal(typeof todayClosedAt, 'string');
  assert.match(String(todayClosedAt), /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/);
  assert.equal(todayRow.cells[1], managerName);
  assert.equal(todayRow.cells[3], today);
  assert.deepEqual(await rowCells(today), [shortDate(today), managerName, String(todayClosedAt), shortDate(today)]);

  if (yesterday.slice(0, 7) !== today.slice(0, 7)) {
    const lastMonthCursor = await page.fetchCursor();
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Period');
    await page.press('l');
    const lastMonth = await fetchedCloseHistory(lastMonthCursor);
    const yesterdayRow = lastMonth.rows.find((row) => row.key === yesterday);
    assert.ok(yesterdayRow, `expected yesterday ${yesterday} in last month close_history rows`);
    assert.equal(yesterdayRow.cells[1], managerName);
    assert.equal(yesterdayRow.cells[2], todayClosedAt);
    assert.equal(yesterdayRow.cells[3], today);
    await expect(page.locator(`[data-testid="report-row"][data-key="${yesterday}"]`)).toHaveCount(1);
    assert.deepEqual(await rowCells(yesterday), [shortDate(yesterday), managerName, String(todayClosedAt), shortDate(today)]);
  } else {
    const yesterdayRow = fetched.rows.find((row) => row.key === yesterday);
    assert.ok(yesterdayRow, `expected yesterday ${yesterday} in this month close_history rows`);
    assert.equal(yesterdayRow.cells[1], managerName);
    assert.equal(yesterdayRow.cells[2], todayClosedAt);
    assert.equal(yesterdayRow.cells[3], today);
    assert.deepEqual(await rowCells(yesterday), [shortDate(yesterday), managerName, String(todayClosedAt), shortDate(today)]);
  }

  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});
