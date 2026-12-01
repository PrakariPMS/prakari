import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ChartStatePayload, OfficePayload, PerioExamSummaryPayload, ReportPayload } from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, delay, openChartAsClinician, openDayBook, pageJson, signInClinician } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-keyboard-reports', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { requested } = ledgerKit(page);

const PRODUCTION = '/api/reports/production';
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const CHART_PATIENT = 'Marisol Vega';
const GROSS_BASIS = 'fees';
const ADJUSTMENT_BASIS = 'write-offs and discounts posted in the period';
const NET_BASIS = 'gross less adjustments';
const MONEY_COLUMNS = ['gross', 'adjustments', 'net'];
const GENERATED_AT = '2026-11-16T21:42:09Z';

const NO_REPORTS = 'No reports are available to you.';
const NO_WORKLISTS = 'No worklist reports are available.';
const VARIANCE = '/api/reports/payer_variance';
const VARIANCE_ENTRY = { name: 'payer_variance', key: 'v', title: 'Payer variance', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const DENIALS_ENTRY = { name: 'denials', key: 'd', title: 'Denials', group: 'worklist', default_period: null, filters: ['group_by'], required_filters: [], group_by: [{ value: 'reason', label: 'By reason' }] };
const UNCONFIRMED_ENTRY = { name: 'unconfirmed', key: 'u', title: 'Unconfirmed call list', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const REACTIVATION_ENTRY = { name: 'reactivation', key: 'r', title: 'Reactivation', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const CREDIT_BALANCES_ENTRY = { name: 'credit_balances', key: 'c', title: 'Credit balances', group: 'money', default_period: null, filters: [], required_filters: [], group_by: [] };
const AGED_UNBILLED_ENTRY = { name: 'aged_unbilled', key: 'b', title: 'Aged unbilled', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const WRITE_OFFS_ENTRY = {
  name: 'write_offs',
  key: 'w',
  title: 'PPO write-offs',
  group: 'insurance',
  default_period: 'this_month',
  filters: ['group_by'],
  required_filters: [],
  group_by: [
    { value: 'insurer', label: 'By payer' },
    { value: 'code', label: 'By code' },
    { value: 'provider', label: 'By provider' },
  ],
};
const UNAPPLIED_PAYMENTS_ENTRY = { name: 'unapplied_payments', key: 'm', title: 'Payer payments', group: 'money', default_period: 'this_month', filters: [], required_filters: [], group_by: [] };
const CONTRACTED_FEES_ENTRY = { name: 'contracted_fees', key: 'f', title: 'Contracted fees', group: 'insurance', default_period: null, filters: [], required_filters: [], group_by: [] };
const AR_AGING_ENTRY = { name: 'ar_aging', key: 'i', title: 'AR aging', group: 'money', default_period: null, filters: ['group_by'], required_filters: [], group_by: [{ value: 'statements', label: 'Statements' }] };
const RECALL_OUTREACH_ENTRY = { name: 'recall_outreach', key: 'k', title: 'Recall outreach', group: 'schedule', default_period: null, filters: ['group_by', 'user_id'], required_filters: [], group_by: [{ value: 'stopped', label: 'Outreach stopped' }, { value: 'effectiveness', label: 'Effectiveness' }, { value: 'campaign', label: 'Campaign eligible' }] };
const EMERGENCY_ENTRY = { name: 'emergency_visits', key: 'y', title: 'Emergency visits', group: 'schedule', default_period: 'this_month', filters: [], required_filters: [], group_by: [] };
const SCHEDULE_CALLS_ENTRY = { name: 'schedule_calls', key: 'z', title: 'Schedule change call list', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const REFERRALS_ENTRY = { name: 'referrals', key: '2', title: 'Referrals', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const CLOSE_EXCEPTIONS_ENTRY = { name: 'close_exceptions', key: 't', title: 'Close exceptions', group: 'money', default_period: 'this_month', filters: [], required_filters: [], group_by: [] };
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
const PREDETERMINATIONS_ENTRY = { name: 'predeterminations', key: 'q', title: 'Predeterminations', group: 'worklist', default_period: null, filters: ['group_by'], required_filters: [], group_by: [{ value: 'exceptions', label: 'Exceptions' }] };
const PAYMENT_PLANS_ENTRY = { name: 'payment_plans', key: 'o', title: 'Payment plans', group: 'worklist', default_period: null, filters: [], required_filters: [], group_by: [] };
const VARIANCE_LABELS = ['Patient', 'Claim', 'Carrier', 'Plan', 'Allowed schedule', 'Codes', 'Expected', 'Paid', 'Short'];
const PRODUCTION_ENTRY = { name: 'production', key: 'p', title: 'Production', group: 'production', default_period: 'this_month', filters: [], required_filters: [], group_by: [] };
const SHOWN_PRODUCTION: ReportPayload = {
  name: 'production',
  title: 'Production',
  generated_at: GENERATED_AT,
  period: { from: '2026-11-01', to: '2026-11-30', label: 'This month' },
  office_id: null,
  filters: [],
  columns: [
    { key: 'provider', label: 'Provider', kind: 'text', basis: null, phi: false },
    { key: 'gross', label: 'Gross', kind: 'money', basis: GROSS_BASIS, phi: false },
  ],
  rows: [{ key: 'p1', cells: ['Dr. Abernathy', 120_000], drill: null, patient_id: null }],
  totals: [null, 120_000],
  totals_drill: null,
  definitions: [{ term: 'Gross production', text: 'Fees charged for completed procedures.' }],
  drilled: false,
};

const PRINT_PROBE = underPrintRules(`(() => {
  const shellRoot = document.querySelector('.app-shell');
  const card = document.querySelector('[data-testid="report-card"]');
  const shown = (selector) => {
    const node = card.querySelector(selector);
    return node !== null && getComputedStyle(node).display !== 'none';
  };
  return {
    others: Array.from(shellRoot.children).filter((child) => child !== card).map((child) => getComputedStyle(child).display),
    card: getComputedStyle(card).display === 'none' ? 'hidden' : 'visible',
    shellMinHeight: getComputedStyle(shellRoot).minHeight,
    viewportHeight: window.innerHeight + 'px',
    table: shown('[data-testid="report-table"]'),
    definitions: shown('[data-testid="report-definitions"]'),
    scrim: shown('.scrim'),
    close: shown('.close'),
    keys: shown('.keys'),
  };
})()`);

type PrintProbe = { others: string[]; card: string; shellMinHeight: string; viewportHeight: string; table: boolean; definitions: boolean; scrim: boolean; close: boolean; keys: boolean };

function dollars(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const magnitude = Math.abs(cents);
  return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
}

function cents(text: string): number {
  return Math.round(Number(text.replace('$', '')) * 100);
}

async function signInManager(): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
}

async function liveReport(query = ''): Promise<ReportPayload> {
  const response = await pageJson(page, `${PRODUCTION}${query}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  return response.body as ReportPayload;
}

async function officeTimeZone(): Promise<string> {
  const response = await pageJson(page, '/api/offices');
  assert.equal(response.ok, true);
  return (response.body as OfficePayload[])[0]?.timezone ?? '';
}

async function chartCommand(chartId: string, command: Record<string, unknown>): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function chartToday(chartId: string): Promise<string> {
  const state = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/state`);
  return (state.body as ChartStatePayload).as_of;
}

async function liveExams(chartId: string): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await chartToday(chartId)}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function withPerioExam(run: (chartId: string) => Promise<void>): Promise<void> {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, CHART_PATIENT);
  const before = new Set((await liveExams(chartId)).map((exam) => exam.id));
  const entries = [{ teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: 5, bleeding: null }];
  await chartCommand(chartId, { command: 'record_perio_readings', input: { chart_id: chartId, exam_on: await chartToday(chartId), entries } });
  try {
    await run(chartId);
  } finally {
    await signInClinician(page);
    for (const exam of (await liveExams(chartId)).filter((entry) => !before.has(entry.id) && entry.status !== 'entered_in_error')) {
      await chartCommand(chartId, { command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' });
    }
  }
}

async function openProduction(): Promise<void> {
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('p');
  await expect(page.getByTestId('report-card')).toBeVisible();
}

async function stubProduction(report: ReportPayload): Promise<void> {
  await page.setFetchRules([{ urlIncludes: PRODUCTION, method: 'GET', respond: { status: 200, body: report } }]);
}

async function productionReads(cursor: number): Promise<string[]> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes(PRODUCTION)).map((entry) => entry.url);
}

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function shownRows(): Promise<string[][]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
}

async function totalsShown(): Promise<string[]> {
  return page.locator('[data-testid="report-totals"] td').allTextContents();
}

async function highlightedKeys(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"][data-highlighted="true"]')).map((row) => row.getAttribute('data-key'))`);
}

function fixture(live: ReportPayload, rows: Array<[string, string, number, number, number]>, totals: [number, number, number]): ReportPayload {
  return {
    ...live,
    generated_at: GENERATED_AT,
    rows: rows.map(([key, name, gross, adjustments, net]) => ({ key, cells: [name, gross, adjustments, net], drill: null, patient_id: null })),
    totals: [null, ...totals],
  };
}

test('Control+Space t p opens Production with the figures of the server read as three labelled columns, each stating its basis, and net equal to gross less adjustments', async () => {
  await signInManager();
  const live = await liveReport();
  assert.ok(live.totals !== null && (live.totals[1] ?? 0) !== 0, 'the demo book has production to show');
  await openProduction();
  await expect(page.getByTestId('report-title')).toHaveText('Production');
  assert.deepEqual(
    await read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
    ['provider', ...MONEY_COLUMNS],
  );
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), ['Provider', 'Gross', 'Adjustments', 'Net']);
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(), [GROSS_BASIS, ADJUSTMENT_BASIS, NET_BASIS]);
  const totals = await totalsShown();
  assert.deepEqual(totals.slice(1), live.totals.slice(1).map((cell) => dollars(Number(cell))));
  const [gross, adjustments, net] = totals.slice(1).map(cents);
  assert.equal(net, (gross ?? 0) - (adjustments ?? 0));
  assert.deepEqual(
    await shownRows(),
    live.rows.map((row) => row.cells.map((cell, index) => (index === 0 ? String(cell) : dollars(Number(cell))))),
  );
});

test('ten crowns at 1,450 with 270 written off each show as 14500.00 gross, 2700.00 adjustments and 11800.00 net under three separate labels', async () => {
  await signInManager();
  const live = await liveReport();
  await stubProduction(fixture(live, [['p1', 'Dr. Abernathy', 1_450_000, 270_000, 1_180_000]], [1_450_000, 270_000, 1_180_000]));
  await openProduction();
  assert.deepEqual(await totalsShown(), ['Total', '$14500.00', '$2700.00', '$11800.00']);
  assert.deepEqual(await shownRows(), [['Dr. Abernathy', '$14500.00', '$2700.00', '$11800.00']]);
  const labels = await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents();
  assert.deepEqual(labels.slice(1), ['Gross', 'Adjustments', 'Net']);
  assert.equal(labels.includes('Production'), false);
});

test('the card says when the data was generated in the office zone', async () => {
  await signInManager();
  const live = await liveReport();
  const zone = await officeTimeZone();
  await stubProduction(fixture(live, [['p1', 'Dr. Abernathy', 1_450_000, 270_000, 1_180_000]], [1_450_000, 270_000, 1_180_000]));
  const instant = new Date(GENERATED_AT);
  const day = new Intl.DateTimeFormat('en-US', { timeZone: zone, month: 'short', day: 'numeric', year: 'numeric' }).format(instant);
  const time = new Intl.DateTimeFormat('en-US', { timeZone: zone, hour: 'numeric', minute: '2-digit', hour12: true }).format(instant);
  await openProduction();
  await expect(page.getByTestId('report-generated')).toHaveText(`Generated ${day} ${time}`);
});

test('opening the same report again for the same period shows the same figures and a generated time both times', async () => {
  await signInManager();
  const live = await liveReport();
  assert.ok(live.totals !== null && (live.totals[1] ?? 0) !== 0, 'the demo book has production to show');
  await openProduction();
  const generated = /^Generated [A-Z][a-z]{2} \d{1,2}, \d{4} \d{1,2}:\d{2} (AM|PM)$/;
  await expect(page.getByTestId('report-generated')).toHaveText(generated);
  const first = { totals: await totalsShown(), rows: await shownRows() };
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await openProduction();
  await expect(page.getByTestId('report-generated')).toHaveText(generated);
  assert.deepEqual({ totals: await totalsShown(), rows: await shownRows() }, first);
  assert.deepEqual(first.totals.slice(1), live.totals.slice(1).map((cell) => dollars(Number(cell))));
});

test('the card on the live read says when it was generated and names the period of the read', async () => {
  await signInManager();
  const live = await liveReport();
  assert.ok(live.period !== null);
  await openProduction();
  await expect(page.getByTestId('report-generated')).toHaveText(/^Generated [A-Z][a-z]{2} \d{1,2}, \d{4} \d{1,2}:\d{2} (AM|PM)$/);
  await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(live.period.from)} to ${shortDate(live.period.to)}`);
});

test('t l reads the report again for last month and the card shows that period and its figures', async () => {
  await signInManager();
  const lastMonth = await liveReport('?period=last_month');
  await openProduction();
  const cursor = await page.fetchCursor();
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Period');
  await page.press('l');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.ok(lastMonth.period !== null);
  await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(lastMonth.period.from)} to ${shortDate(lastMonth.period.to)}`);
  assert.deepEqual((await productionReads(cursor)).map((url) => url.split('?')[1]), ['period=last_month']);
  assert.deepEqual(
    (await totalsShown()).slice(1),
    (lastMonth.totals ?? []).slice(1).map((cell) => dollars(Number(cell))),
  );
});

async function periodSubtitle(query: string): Promise<string> {
  const report = await liveReport(query);
  assert.ok(report.period !== null);
  return `${shortDate(report.period.from)} to ${shortDate(report.period.to)}`;
}

async function waitUntilReportSettled(subtitle: string): Promise<void> {
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-subtitle')).toHaveText(subtitle);
}

test('each period key sends its own period name and Choose dates asks two dates and sends both', async () => {
  await signInManager();
  const names: Array<[string, string]> = [
    ['m', 'this_month'],
    ['l', 'last_month'],
    ['q', 'this_quarter'],
    ['u', 'last_quarter'],
    ['y', 'this_year'],
    ['a', 'last_year'],
  ];
  const subtitles = new Map<string, string>();
  for (const [, name] of names) subtitles.set(name, await periodSubtitle(`?period=${name}`));
  await openProduction();
  await waitUntilReportSettled(subtitles.get('this_month') ?? '');
  for (const [key, name] of names) {
    const cursor = await page.fetchCursor();
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Period');
    await page.press(key);
    await waitForFetch(page, cursor, `period=${name}`);
    await waitUntilReportSettled(subtitles.get(name) ?? '');
    assert.deepEqual((await productionReads(cursor)).map((url) => url.split('?')[1]), [`period=${name}`]);
  }
  const cursor = await page.fetchCursor();
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Period');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('From');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '2026-10-05');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('To');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '2026-10-09');
  await page.press('Enter');
  await waitForFetch(page, cursor, 'from=2026-10-05');
  assert.deepEqual((await productionReads(cursor)).map((url) => url.split('?')[1]), ['from=2026-10-05&to=2026-10-09']);
  await expect(page.getByTestId('report-subtitle')).toHaveText('Oct 5, 2026 to Oct 9, 2026');
});

test('j and k move the highlight one row and stop at the ends, and a re-read keeps the highlight on the same row key even when the rows reorder', async () => {
  await signInManager();
  const live = await liveReport();
  const rows: Array<[string, string, number, number, number]> = [
    ['a', 'Dr. Abernathy', 300, 0, 300],
    ['b', 'Dr. Brook', 200, 0, 200],
    ['c', 'Dr. Cole', 100, 0, 100],
  ];
  await stubProduction(fixture(live, rows, [600, 0, 600]));
  await openProduction();
  assert.deepEqual(await highlightedKeys(), ['a']);
  await page.press('k');
  assert.deepEqual(await highlightedKeys(), ['a']);
  await page.press('j');
  assert.deepEqual(await highlightedKeys(), ['b']);
  await page.press('ArrowDown');
  await page.press('j');
  assert.deepEqual(await highlightedKeys(), ['c']);
  await page.press('ArrowUp');
  assert.deepEqual(await highlightedKeys(), ['b']);
  await stubProduction(fixture(live, [...rows].reverse(), [600, 0, 600]));
  await pressSequence(page, ['t', 'm']);
  await expect(page.locator('[data-testid="report-row"]:nth-child(1)')).toHaveAttribute('data-key', 'c');
  assert.deepEqual(await highlightedKeys(), ['b']);
});

test('p calls window.print once and under the print rules only the card shows, without its scrim, close button or key hint', async () => {
  await signInManager();
  await openProduction();
  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
  const probe = (await page.evalScript(PRINT_PROBE)).result as PrintProbe;
  assert.ok(probe.others.length >= 1);
  assert.deepEqual(probe.others, probe.others.map(() => 'none'));
  assert.deepEqual({ ...probe, others: [], shellMinHeight: '', viewportHeight: '' }, { others: [], shellMinHeight: '', viewportHeight: '', card: 'visible', table: true, definitions: true, scrim: false, close: false, keys: false });
});

test('p over a chart showing a perio report prints only the report card and hides the chart with its perio report', async () => {
  await withPerioExam(async () => {
    await openChartAsClinician(page, CHART_PATIENT);
    await page.startKeyboardOnly();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expect(page.getByTestId('perio-report')).toHaveCount(1);
    await page.setFetchRules([
      { urlIncludes: PRODUCTION, method: 'GET', respond: { status: 200, body: SHOWN_PRODUCTION } },
      { urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [PRODUCTION_ENTRY] } },
    ]);
    await openProduction();
    await page.evalScript(COUNT_PRINTS);
    await page.press('p');
    assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
    const probe = (await page.evalScript(PRINT_PROBE)).result as PrintProbe;
    assert.ok(probe.others.length >= 2);
    assert.deepEqual(probe.others, probe.others.map(() => 'none'));
    assert.equal(probe.card, 'visible');
    assert.equal(probe.table, true);
    assert.equal(probe.shellMinHeight, probe.viewportHeight);
  });
});

test('Esc closes the report card and a later Control+Space opens the root menu again', async () => {
  await signInManager();
  await openProduction();
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
});

test('the card holds every other key so no menu opens behind it, nothing is read and Ctrl-Z posts no undo', async () => {
  await signInManager();
  await openProduction();
  const cursor = await page.fetchCursor();
  for (const key of ['Control+Space', '/', 'z', 'w', 'q']) await page.press(key);
  await page.pressUndo();
  await delay(300);
  assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('report-card')).toBeVisible();
  assert.deepEqual(await productionReads(cursor), []);
});

test('the question mark opens the key list with the period and print rows of the open card', async () => {
  await signInManager();
  await openProduction();
  await page.press('?');
  await expect(page.getByTestId('key-list')).toContainText('Period');
  await expect(page.getByTestId('key-list')).toContainText('Print');
  await expect(page.getByTestId('key-list')).toContainText('Export CSV');
  await page.press('Escape');
  await expect(page.getByTestId('key-list')).toHaveCount(0);
  await expect(page.getByTestId('report-card')).toBeVisible();
});

test('the root menu lists Reports on t on the schedule and on the chart', async () => {
  await signInManager();
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-row-reports')).toContainText('Reports');
  await expect(page.getByTestId('menu-row-reports')).toContainText('t');
  await page.press('Escape');
  await openChartAsClinician(page, CHART_PATIENT);
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-row-reports')).toContainText('Reports');
});

test('the Reports step lists Production on p with its group and the manager who holds report.production sees it', async () => {
  await signInManager();
  await pressSequence(page, ['Control+Space', 't']);
  const row = page.getByTestId('menu-row-production');
  await expect(row).toContainText('Production');
  await expect(row).toContainText('p');
});

test('billing, who holds claim.view and not report.production, is offered Payer variance on v and Denials on d, is not offered Production, and no production report is read', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  const index = await pageJson(page, '/api/reports');
  assert.deepEqual(index.body, [
    VARIANCE_ENTRY,
    DENIALS_ENTRY,
    UNCONFIRMED_ENTRY,
    REACTIVATION_ENTRY,
    CREDIT_BALANCES_ENTRY,
    AGED_UNBILLED_ENTRY,
    WRITE_OFFS_ENTRY,
    UNAPPLIED_PAYMENTS_ENTRY,
    CONTRACTED_FEES_ENTRY,
    AR_AGING_ENTRY,
    EMERGENCY_ENTRY,
    LAB_CASES_ENTRY,
    PREDETERMINATIONS_ENTRY,
    PAYMENT_PLANS_ENTRY,
    RECALL_OUTREACH_ENTRY,
    CLOSE_EXCEPTIONS_ENTRY,
    SCHEDULE_CALLS_ENTRY,
    REFERRALS_ENTRY,
  ]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-payer_variance')).toContainText('Payer variance');
  await expect(page.getByTestId('menu-row-payer_variance')).toContainText('v');
  await expect(page.getByTestId('menu-row-denials')).toContainText('Denials');
  await expect(page.getByTestId('menu-row-denials')).toContainText('d');
  await expect(page.getByTestId('menu-row-unconfirmed')).toContainText('Unconfirmed call list');
  await expect(page.getByTestId('menu-row-unconfirmed')).toContainText('u');
  await expect(page.getByTestId('menu-row-reactivation')).toContainText('Reactivation');
  await expect(page.getByTestId('menu-row-reactivation')).toContainText('r');
  await expect(page.getByTestId('menu-row-emergency_visits')).toContainText('Emergency visits');
  await expect(page.getByTestId('menu-row-emergency_visits')).toContainText('y');
  await expect(page.getByTestId('menu-row-production')).toHaveCount(0);
  assert.deepEqual(await productionReads(cursor), []);
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('a reader whose index is empty is told no reports are available and no step opens or report is read', async () => {
  await signInManager();
  await page.setFetchRules([{ urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [] } }]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('registration-toast')).toHaveText(NO_REPORTS);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('menu-row-production')).toHaveCount(0);
  assert.deepEqual(await productionReads(cursor), []);
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('g w says there are no worklist reports and opens no step when the index holds only Production', async () => {
  await signInManager();
  await page.setFetchRules([{ urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [PRODUCTION_ENTRY] } }]);
  await pressSequence(page, ['Control+Space', 'g', 'w']);
  await expect(page.getByTestId('registration-toast')).toHaveText(NO_WORKLISTS);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('g w lists the worklist reports and v opens Payer variance with its nine labelled columns and the server read of the claims paid under what the plan was expected to pay', async () => {
  await signInManager();
  const live = await pageJson(page, VARIANCE);
  assert.equal(live.status, 200, JSON.stringify(live.body));
  await pressSequence(page, ['Control+Space', 'g', 'w']);
  await expect(page.getByTestId('menu-row-payer_variance')).toContainText('Payer variance');
  await expect(page.getByTestId('menu-row-production')).toHaveCount(0);
  await page.press('v');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Payer variance');
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), VARIANCE_LABELS);
  assert.equal((await shownRows()).length, (live.body as ReportPayload).rows.length);
});

test('while the report read is held the bar shows working and Esc ends it, and the answer that lands after Esc opens no card', async () => {
  await signInManager();
  await page.setFetchRules([{ urlIncludes: PRODUCTION, method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['Control+Space', 't', 'p']);
    await requested(cursor, PRODUCTION);
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.press('Control+Space');
    await expect(page.getByTestId('command-menu')).toBeVisible();
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a period read that lands after the close button closed the card opens no card and shows no toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await openProduction();
  await page.setFetchRules([{ urlIncludes: 'period=last_quarter', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['t', 'u']);
    await requested(cursor, 'period=last_quarter');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a held period read shows working over the open card and the card shows the new period once released', async () => {
  await signInManager();
  const lastQuarter = await liveReport('?period=last_quarter');
  assert.ok(lastQuarter.period !== null);
  await openProduction();
  await page.setFetchRules([{ urlIncludes: 'period=last_quarter', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['t', 'u']);
    await requested(cursor, 'period=last_quarter');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.releaseHold();
    await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(lastQuarter.period.from)} to ${shortDate(lastQuarter.period.to)}`);
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

async function keyBindingLabels(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="key-binding"] .what')).map((label) => label.textContent)`);
}

async function rowKeys(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`);
}

async function menuRowIds(): Promise<string[]> {
  return read(`Array.from(document.querySelectorAll('[data-testid^="menu-row-"]')).map((row) => row.getAttribute('data-testid').slice('menu-row-'.length))`);
}

function readParams(url: string | undefined): Record<string, string> {
  return Object.fromEntries(new URLSearchParams(url?.split('?')[1] ?? ''));
}

async function groupedBy(letter: string): Promise<void> {
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press(letter);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
}

test('f g m regroups Production by month under the period in force, a month row drills to its lines, Backspace returns, and f x goes back to providers', async () => {
  await signInManager();
  const providers = await liveReport('?period=this_year');
  const months = await liveReport('?period=this_year&group_by=month');
  assert.ok(months.rows.length > 0 && months.rows.every((row) => row.drill?.startsWith('month:')), 'the demo book has months to group');
  assert.notDeepEqual(months.rows.map((row) => row.key), providers.rows.map((row) => row.key));
  await openProduction();
  await pressSequence(page, ['t', 'y']);
  await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(providers.period?.from ?? '')} to ${shortDate(providers.period?.to ?? '')}`);
  await page.press('j');
  const cursor = await page.fetchCursor();
  await groupedBy('m');
  await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(months.period?.from ?? '')} to ${shortDate(months.period?.to ?? '')} · By month`);
  assert.deepEqual((await productionReads(cursor)).map(readParams), [{ period: 'this_year', group_by: 'month' }]);
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), ['Month', 'Gross', 'Adjustments', 'Net']);
  assert.deepEqual(await rowKeys(), months.rows.map((row) => row.key));
  assert.deepEqual(await highlightedKeys(), [months.rows[0]?.key]);

  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  assert.deepEqual(readParams((await productionReads(cursor)).at(-1)), { period: 'this_year', group_by: 'month', drill: months.rows[0]?.drill ?? '' });
  await page.press('Backspace');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
  assert.deepEqual(await highlightedKeys(), [months.rows[0]?.key]);

  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(providers.period?.from ?? '')} to ${shortDate(providers.period?.to ?? '')}`);
  assert.deepEqual(readParams((await productionReads(cursor)).at(-1)), { period: 'this_year' });
  assert.deepEqual(await rowKeys(), providers.rows.map((row) => row.key));
});

test('the group by values are the ones the index declares by label, and Remove is offered on x only once a grouping is applied', async () => {
  await signInManager();
  const index = (await pageJson(page, '/api/reports')).body as Array<{ name: string; group_by: Array<{ value: string; label: string }> }>;
  const declared = index.find((entry) => entry.name === 'production')?.group_by ?? [];
  assert.deepEqual(declared, [
    { value: 'provider', label: 'By provider' },
    { value: 'month', label: 'By month' },
  ]);
  await openProduction();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  assert.deepEqual(await menuRowIds(), ['group_by']);
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  assert.deepEqual(await menuRowIds(), declared.map((option) => option.value));
  await expect(page.getByTestId('menu-row-provider')).toContainText('By provider');
  await expect(page.getByTestId('menu-row-month')).toContainText('By month');
  await page.press('m');
  await expect(page.getByTestId('report-subtitle')).toContainText('By month');
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  assert.deepEqual(await menuRowIds(), ['group_by', 'remove']);
  await page.press('Escape');
});

test('f is not offered on a drilled view and does nothing there, and the key list shows Filter only for a report that declares one', async () => {
  await signInManager();
  const drilled = await drillIntoTarget();
  assert.ok(drilled.key !== '');
  const cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual(await productionReads(cursor), []);
  await page.press('?');
  assert.equal((await keyBindingLabels()).includes('Filter'), false);
  await page.press('Escape');
  await page.press('Backspace');
  await page.press('?');
  assert.equal((await keyBindingLabels()).includes('Filter'), true);
  await page.press('Escape');
});

test('f does nothing on a report that declares no filter and the key list does not show Filter', async () => {
  await signInManager();
  await pressSequence(page, ['Control+Space', 'g', 'w', 'v']);
  await expect(page.getByTestId('report-title')).toHaveText('Payer variance');
  const cursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await page.press('?');
  assert.equal((await keyBindingLabels()).includes('Filter'), false);
  await page.press('Escape');
  assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.url.includes('/api/reports/')), []);
});

it('pointer variant, outside the keyboard-only claims: a filter read that lands after the close button closed the card opens no card and shows no toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await openProduction();
  await page.setFetchRules([{ urlIncludes: 'group_by=month', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['f', 'g', 'm']);
    await requested(cursor, 'group_by=month');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

const NOTHING_TO_OPEN = 'Nothing to open on this row.';
const DRILL_LABELS = ['Patient', 'Service date', 'Code', 'Tooth', 'Fee', 'Adjustment', 'Net'];

async function drillTarget(): Promise<{ index: number; key: string; name: string }> {
  const live = await liveReport();
  const index = live.rows.findIndex((row) => row.drill !== null && Number(row.cells[1]) !== 0);
  assert.ok(index >= 0, 'the demo book has a provider with production to drill');
  const row = live.rows[index];
  return { index, key: row?.key ?? '', name: String(row?.cells[0]) };
}

async function highlightTarget(index: number): Promise<void> {
  for (let step = 0; step < index; step += 1) await page.press('j');
}

async function drillIntoTarget(): Promise<{ key: string; name: string }> {
  const target = await drillTarget();
  await openProduction();
  await highlightTarget(target.index);
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  return target;
}

async function drillReadsAfter(cursor: number): Promise<string[]> {
  return (await productionReads(cursor)).filter((url) => url.includes('drill='));
}

test("Enter on a provider row shows that provider's lines with patient, service date, code, tooth, fee, adjustment and net under the drill title and the lines sum to the figure that was on screen", async () => {
  await signInManager();
  const target = await drillTarget();
  await openProduction();
  await highlightTarget(target.index);
  const figures = ((await shownRows())[target.index] ?? []).slice(1);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('report-title')).toHaveText(`Production · ${target.name}`);
  assert.equal((await drillReadsAfter(cursor)).length, 1);
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), DRILL_LABELS);
  const lines = await shownRows();
  assert.ok(lines.length >= 2);
  assert.deepEqual((await totalsShown()).slice(4), figures);
  assert.notEqual(cents(figures[1] ?? ''), 0);
  const sum = (column: number) => lines.reduce((total, line) => total + cents(line[column] ?? ''), 0);
  assert.deepEqual([sum(4), sum(5), sum(6)].map(dollars), figures);
  await expect(page.getByTestId('report-definitions')).toContainText('Service date');
});

test('the drill read asks for the highlighted row token under the period of the report it came from', async () => {
  await signInManager();
  const live = await liveReport('?period=this_year');
  const index = live.rows.findIndex((row) => row.drill !== null);
  assert.ok(index >= 0);
  await openProduction();
  await pressSequence(page, ['t', 'y']);
  await expect(page.getByTestId('report-subtitle')).toContainText(shortDate(live.period?.from ?? ''));
  await highlightTarget(index);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  const params = new URLSearchParams((await drillReadsAfter(cursor))[0]?.split('?')[1] ?? '');
  assert.deepEqual([params.get('period'), params.get('drill')], ['this_year', live.rows[index]?.drill]);
});

test('Backspace returns to the report that was on screen with the highlight on the drilled row and reads nothing', async () => {
  await signInManager();
  const drilled = await drillIntoTarget();
  const cursor = await page.fetchCursor();
  await page.press('Backspace');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
  await expect(page.getByTestId('report-title')).toHaveText('Production');
  assert.deepEqual(await highlightedKeys(), [drilled.key]);
  assert.deepEqual(await productionReads(cursor), []);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('Backspace on a report that is not drilled does nothing and keeps the card open', async () => {
  await signInManager();
  await openProduction();
  const cursor = await page.fetchCursor();
  await page.press('Backspace');
  await delay(300);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
  assert.deepEqual(await productionReads(cursor), []);
});

test('Esc closes the card from the drilled view', async () => {
  await signInManager();
  await drillIntoTarget();
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('Enter on a row with nothing to open shows the sentence and reads nothing', async () => {
  await signInManager();
  const live = await liveReport();
  await stubProduction(fixture(live, [['a', 'Dr. Abernathy', 300, 0, 300]], [300, 0, 300]));
  await openProduction();
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(NOTHING_TO_OPEN);
  assert.deepEqual(await productionReads(cursor), []);
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
});

test('a period chosen in the drilled view reads the parent report under the new period with the drilled row still highlighted', async () => {
  await signInManager();
  const drilled = await drillIntoTarget();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['t', 'y']);
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
  await expect(page.getByTestId('report-title')).toHaveText('Production');
  assert.deepEqual((await productionReads(cursor)).map((url) => url.split('?')[1]), ['period=this_year']);
  assert.deepEqual(await highlightedKeys(), [drilled.key]);
});

test('p over the drilled view calls window.print once with the drill table under the drill title', async () => {
  await signInManager();
  const drilled = await drillIntoTarget();
  await page.evalScript(COUNT_PRINTS);
  await page.press('p');
  assert.equal((await page.evalScript('globalThis.__printed')).result, 1);
  const probe = (await page.evalScript(PRINT_PROBE)).result as PrintProbe;
  assert.deepEqual([probe.card, probe.table, probe.keys], ['visible', true, false]);
  await expect(page.getByTestId('report-title')).toHaveText(`Production · ${drilled.name}`);
});

test('o on a drilled line makes the patient of that line current and closes the card, and says so plainly on a row without a patient', async () => {
  await signInManager();
  const target = await drillTarget();
  const lines = await pageJson(page, `${PRODUCTION}?drill=${encodeURIComponent((await liveReport()).rows[target.index]?.drill ?? '')}`);
  const firstPatientId = (lines.body as ReportPayload).rows[0]?.patient_id ?? '';
  assert.notEqual(firstPatientId, '');
  await openProduction();
  await highlightTarget(target.index);
  await page.press('o');
  await expect(page.getByTestId('registration-toast')).toHaveText('This row has no patient.');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  await page.press('o');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', firstPatientId);
});

test('the key list shows Open row on a report and Back once it is drilled', async () => {
  await signInManager();
  await openProduction();
  await page.press('?');
  await expect(page.getByTestId('key-list')).toContainText('Open row');
  await expect(page.getByTestId('key-list')).not.toContainText('Back');
  await page.press('Escape');
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  await page.press('?');
  await expect(page.getByTestId('key-list')).toContainText('Back');
  await page.press('Escape');
});

test('a drill read ended by Esc leaves the report on screen and the answer that lands later does not replace it', async () => {
  await signInManager();
  await openProduction();
  await page.setFetchRules([{ urlIncludes: 'drill=', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, 'drill=');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
    await expect(page.getByTestId('report-title')).toHaveText('Production');
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a drill read that lands after the close button closed the card opens no card', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await openProduction();
  await page.setFetchRules([{ urlIncludes: 'drill=', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    await requested(cursor, 'drill=');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('Backspace returns to the third of three rows after it was drilled, not to the first, and the card stays on the report it came from', async () => {
  await signInManager();
  const live = await liveReport();
  const parent = fixture(live, [['a', 'Dr. Abernathy', 300, 0, 300], ['b', 'Dr. Brook', 200, 0, 200], ['c', 'Dr. Cole', 100, 0, 100]], [600, 0, 600]);
  const withTokens = { ...parent, rows: parent.rows.map((row) => ({ ...row, drill: `provider:${row.key}` })) };
  const lines: ReportPayload = {
    ...parent,
    title: 'Production · Dr. Cole',
    drilled: true,
    rows: [{ key: 'line', cells: ['Vega, Marisol', 100, 0, 100], drill: null, patient_id: null }],
    totals: [null, 100, 0, 100],
  };
  await page.setFetchRules([
    { urlIncludes: 'drill=provider', method: 'GET', respond: { status: 200, body: lines } },
    { urlIncludes: PRODUCTION, method: 'GET', respond: { status: 200, body: withTokens } },
  ]);
  await openProduction();
  await page.press('j');
  await page.press('j');
  assert.deepEqual(await highlightedKeys(), ['c']);
  await page.press('Enter');
  await expect(page.getByTestId('report-title')).toHaveText('Production · Dr. Cole');
  await page.press('Backspace');
  await expect(page.getByTestId('report-title')).toHaveText('Production');
  assert.deepEqual(await highlightedKeys(), ['c']);
  assert.deepEqual((await shownRows()).map((row) => row[0]), ['Dr. Abernathy', 'Dr. Brook', 'Dr. Cole']);
});

it('pointer variant, outside the keyboard-only claims: a patient read that lands after the close button closed the card makes no patient current, reopens no card and shows no toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await openProduction();
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  await page.setFetchRules([{ urlIncludes: '/api/patients/', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('o');
    await requested(cursor, '/api/patients/');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await delay(500);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', '');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});

test('a failed patient read on o keeps the card open on the same drilled line, shows the failure once and makes no patient current', async () => {
  await signInManager();
  await drillIntoTarget();
  const highlighted = await highlightedKeys();
  const failure = 'The patient could not be read.';
  await page.setFetchRules([{ urlIncludes: '/api/patients/', method: 'GET', respond: internalError(failure) }]);
  await page.press('o');
  await expect(page.getByTestId('registration-toast')).toHaveText(failure);
  await expect(page.getByTestId('registration-toast')).toHaveCount(1);
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  assert.deepEqual(await highlightedKeys(), highlighted);
  await page.press('Escape');
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', '');
});

it('pointer variant, outside the keyboard-only claims: a failed period read that lands after the close button closed the card leaves it closed and shows no toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await openProduction();
  await page.setFetchRules([
    { urlIncludes: 'period=last_quarter', method: 'GET', holdFirst: true, holdUntilReleased: true, respond: internalError('Report unavailable.') },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await pressSequence(page, ['t', 'u']);
    await requested(cursor, 'period=last_quarter');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await waitForFetch(page, cursor, 'period=last_quarter');
    await delay(200);
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  } finally {
    await page.releaseHold();
  }
});
