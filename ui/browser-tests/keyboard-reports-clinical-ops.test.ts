import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { after, beforeEach, describe } from 'node:test';
import type { BookingAppointmentTypePayload, ChartCommandResult, ChartSummaryPayload, DayBookPayload, OfficePayload, OfficeProviderPayload, RegisteredPatientPayload, ReportCellPayload, ReportColumnKindPayload, ReportIndexEntryPayload, ReportPayload } from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { delay, DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { dayBookOf, findPatientByKeys, finishBooking, openAt, patientIdNamed, providersFor } from './emergency.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';

const page = new Browser('prakari-keyboard-reports-clinical-ops', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('keyboard-reports-acceptance', () => {
  const test = bindKeyboardTests(page);

  const REPORT = '/api/reports/case_acceptance';

  const CROWN = 'DEMO-CRN';

  const ADULT_BIRTH = '1986-05-14';

  const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

  const NO_VALUE = '—';

  type Json<T> = { status: number; body: T };

  type AddedItem = { feeCents: number; planItemId: string };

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

  function dollars(cents: number): string {
    const sign = cents < 0 ? '-' : '';
    const magnitude = Math.abs(cents);
    return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
  }

  function percent(basisPoints: number): string {
    const tenths = Math.round(Math.abs(basisPoints) / 10);
    const sign = basisPoints < 0 ? '-' : '';
    return `${sign}${Math.floor(tenths / 10)}.${tenths % 10}%`;
  }

  function shownCell(kind: ReportColumnKindPayload, cell: ReportCellPayload | null): string {
    if (cell === null) return NO_VALUE;
    if (kind === 'money') return dollars(Number(cell));
    if (kind === 'percent') return percent(Number(cell));
    if (kind === 'date') return shortDate(String(cell));
    return String(cell);
  }

  function shownRow(report: ReportPayload, cells: ReadonlyArray<ReportCellPayload | null>): string[] {
    return cells.map((cell, index) => shownCell(report.columns[index]?.kind ?? 'text', cell));
  }

  function columnIndex(report: ReportPayload, key: string): number {
    const index = report.columns.findIndex((column) => column.key === key);
    assert.ok(index >= 0, key);
    return index;
  }

  function cellNumber(report: ReportPayload, key: string): number {
    const cell = report.rows[0]?.cells[columnIndex(report, key)];
    assert.equal(typeof cell, 'number', `${key} ${JSON.stringify(cell)}`);
    return cell as number;
  }

  async function signInManager(): Promise<void> {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
  }

  async function sessionFor(userId: string): Promise<string> {
    const response = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: userId }),
    });
    assert.equal(response.ok, true);
    const pair = response.headers.getSetCookie()[0]?.split(';')[0];
    assert.ok(pair);
    return pair;
  }

  async function asUser<T>(cookie: string, path: string, init?: { method?: string; body?: unknown }): Promise<Json<T>> {
    const response = await page.request(path, {
      method: init?.method ?? 'GET',
      headers: { cookie, 'content-type': 'application/json' },
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    return { status: response.status, body: (await response.json()) as T };
  }

  async function liveReport(query = ''): Promise<ReportPayload> {
    const response = await pageJson(page, `${REPORT}${query}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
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

  async function rowKeys(): Promise<string[]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => row.getAttribute('data-key'))`);
  }

  async function definitionsShown(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-definitions"]')).flatMap((list) => {
      const terms = Array.from(list.querySelectorAll('dt')).map((term) => term.textContent);
      const texts = Array.from(list.querySelectorAll('dd')).map((text) => text.textContent);
      return terms.map((term, index) => [term, texts[index]]);
    })`);
  }

  function readParams(url: string): Record<string, string> {
    return Object.fromEntries(new URL(url, 'http://local').searchParams);
  }

  function isAcceptanceGet(entry: FetchEntry): boolean {
    if (entry.method !== 'GET' || !entry.done) return false;
    return new URL(entry.url, 'http://local').pathname.endsWith(REPORT);
  }

  async function cardParams(cursor: number): Promise<Record<string, string>> {
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const found = (await page.fetchLog()).slice(cursor).find(isAcceptanceGet);
      if (found) {
        assert.equal(found.status, 200);
        return readParams(found.url);
      }
      await delay(50);
    }
    throw new Error('the card never read the case acceptance report');
  }

  function expectedSubtitle(report: ReportPayload): string {
    const period = report.period;
    assert.ok(period);
    return [`${shortDate(period.from)} to ${shortDate(period.to)}`, ...report.filters.map((filter) => filter.label)].join(' · ');
  }

  async function assertCardEquals(report: ReportPayload): Promise<void> {
    assert.equal(report.name, 'case_acceptance');
    assert.equal(report.title, 'Case acceptance');
    assert.equal(report.rows.length, 1);
    await expect(page.getByTestId('report-title')).toHaveText('Case acceptance');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'case_acceptance');
    await expect(page.getByTestId('report-subtitle')).toHaveText(expectedSubtitle(report));
    assert.deepEqual(
      await read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
      report.columns.map((column) => column.key),
    );
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), report.columns.map((column) => column.label));
    assert.deepEqual(
      await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(),
      report.columns.flatMap((column) => (column.basis === null ? [] : [column.basis])),
    );
    assert.deepEqual(await rowKeys(), report.rows.map((row) => row.key));
    assert.deepEqual(await shownRows(), report.rows.map((row) => shownRow(report, row.cells)));
    assert.deepEqual(await totalsShown(), []);
    assert.deepEqual(
      await definitionsShown(),
      report.definitions.map((definition) => [definition.term, definition.text]),
    );
  }

  async function openCaseAcceptance(): Promise<void> {
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-case_acceptance')).toContainText('Case acceptance');
    await expect(page.getByTestId('menu-row-case_acceptance')).toContainText('e');
    await page.press('e');
    await expect(page.getByTestId('report-card')).toBeVisible();
  }

  async function switchToThisMonth(): Promise<void> {
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Period');
    await page.press('m');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
  }

  async function addAndAcceptCrown(): Promise<AddedItem> {
    const frontDesk = await sessionFor(DEMO_USERS.frontDesk);
    const clinician = await sessionFor(DEMO_USERS.clinician);
    const officeId = (await liveBook(page)).office_id;
    const registered = await asUser<RegisteredPatientPayload>(frontDesk, '/api/patients', {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        home_office_id: officeId,
        person: { first_name: letters(7), last_name: letters(8), birth_date: ADULT_BIRTH, mobile_phone: `555${digits(7)}` },
        responsible_person_id: null,
      },
    });
    assert.equal(registered.status, 201, JSON.stringify(registered.body));
    const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(clinician, `/api/charts/${registered.body.chart_id}/procedure-codes`);
    const crown = catalog.body.codes.find((entry) => entry.code === CROWN);
    assert.ok(crown, `no ${CROWN} in the demo`);
    const planned = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'plan_items',
            items: [
              {
                procedure_code_id: crown.id,
                phase: 1,
                target: { numbering_system: 'universal', tooth: '14', surfaces: null, region_kind: null, region: null },
                material: null,
                alloy: null,
              },
            ],
          },
        ],
      },
    });
    assert.equal(planned.status, 200, JSON.stringify(planned.body));
    const summary = await asUser<ChartSummaryPayload>(clinician, `/api/charts/${registered.body.chart_id}/summary`);
    assert.equal(summary.status, 200, JSON.stringify(summary.body));
    const item = summary.body.plan?.items[0];
    assert.ok(item, 'expected a planned crown item');
    assert.ok(item.fee_cents !== null && item.fee_cents > 0, `expected positive fee, got ${item.fee_cents}`);
    const accepted = await asUser<ChartCommandResult>(clinician, `/api/charts/${registered.body.chart_id}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'accept_plan_item', plan_item_id: item.plan_item_id }],
      },
    });
    assert.equal(accepted.status, 200, JSON.stringify(accepted.body));
    return { feeCents: item.fee_cents, planItemId: item.plan_item_id };
  }

  test("Control+Space t e opens Case acceptance for last month, and t m shows this month with Presented and Accepted each higher by the test item's fee and every cell equal to the server read", async () => {
    await signInManager();
    const before = await liveReport('?period=this_month');
    const lastMonth = await liveReport();
    const added = await addAndAcceptCrown();
    const after = await liveReport('?period=this_month');

    assert.equal(cellNumber(after, 'presented') - cellNumber(before, 'presented'), added.feeCents);
    assert.equal(cellNumber(after, 'accepted') - cellNumber(before, 'accepted'), added.feeCents);
    assert.equal(cellNumber(after, 'scheduled'), cellNumber(before, 'scheduled'));
    const rate = cellNumber(after, 'rate');
    assert.ok(rate > 0 && rate < 10_000, `expected non-trivial rate, got ${rate}`);

    const openCursor = await page.fetchCursor();
    await openCaseAcceptance();
    assert.deepEqual(await cardParams(openCursor), {});
    await assertCardEquals(lastMonth);

    const monthCursor = await page.fetchCursor();
    await switchToThisMonth();
    assert.deepEqual(await cardParams(monthCursor), { period: 'this_month' });
    await assertCardEquals(after);

    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
  });

  test('f g p asks for group_by=patients and shows count cells with Basis Patients, and f x returns to dollars', async () => {
    await signInManager();
    const dollarsReport = await liveReport('?period=this_month');
    const patientsReport = await liveReport('?period=this_month&group_by=patients');
    assert.equal(patientsReport.rows[0]?.cells[0], 'Patients');
    assert.deepEqual(
      patientsReport.columns.map((column) => column.kind),
      ['text', 'count', 'count', 'count', 'percent'],
    );
    assert.ok(cellNumber(patientsReport, 'presented') >= 2);
    assert.ok(cellNumber(patientsReport, 'accepted') >= 1);

    await openCaseAcceptance();
    await switchToThisMonth();
    await assertCardEquals(dollarsReport);

    const groupCursor = await page.fetchCursor();
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Filter');
    await page.press('g');
    await expect(page.getByTestId('menu-title')).toHaveText('Group by');
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    assert.deepEqual(await cardParams(groupCursor), { period: 'this_month', group_by: 'patients' });
    await assertCardEquals(patientsReport);

    const removeCursor = await page.fetchCursor();
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Filter');
    await page.press('x');
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    assert.deepEqual(await cardParams(removeCursor), { period: 'this_month' });
    await assertCardEquals(dollarsReport);
  });
});

describe('keyboard-reports-hygiene', () => {
  const test = bindKeyboardTests(page);

  const HYGIENE = '/api/reports/hygiene';

  const PRODUCTION_SHARE = 'production_share';

  const RATE = 'reappointment';

  const FAILED = 'failed_appointments';

  const UTILIZATION = 'chair_utilization';

  const PATIENTS_PER_HOUR = 'patients_per_hour';

  const DRILL_TITLE = 'Hygiene · Reappointment rate';

  const HISTORY_VISIT = '2026-01-08';

  const RATE_TEXT = '75.0%';

  const REAPPOINTMENT_NUMERATOR = '3 of those visits where the patient left with a later hygiene visit booked';

  const REAPPOINTMENT_DENOMINATOR = '4 completed hygiene visits in the period';

  const BLANK = '—';

  const DEMO_HYGIENISTS = 3;

  const DEMO_MINUTES_PER_DAY = 480;

  const DEMO_COMPLETED_MINUTES = 240;

  const DEMO_COMPLETED_VISITS = 4;

  const DEMO_HYGIENE_CENTS = 11_500;

  const DEMO_DENTIST_CENTS = 35_000;

  const DEMO_FULL_PICTURE_CENTS = 29_500;

  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

  const DEFINITIONS: Array<[string, string]> = [
    ['Hygiene visit', 'A completed appointment that reserved a hygienist, released reservations included. Its date is the date of its local start. A period includes a visit on the first and last day of the period. A dentist-only visit, a no-show and a cancellation are not hygiene visits.'],
    ['Hygiene production share', 'Net production (fees less contractual write-offs and discounts posted in the period, with reversals netted in) for providers whose role is hygienist, divided by total practice net production across held offices in the period, in percent rounded half up. Blank when total practice net production is zero or negative.'],
    ['Reappointment rate', "Completed hygiene visits where the same chart has a later appointment that also reserved a hygienist, booked on or before the visit's date in the practice's timezone (a later cancellation does not change the answer), divided by completed hygiene visits in the period, in percent rounded half up. Blank when there are no completed hygiene visits."],
    ['Failed appointments', 'Non-replaced hygiene appointments in the period with status cancelled or no-show divided by all non-replaced hygiene appointments (scheduled, completed, cancelled, or no-show) in the period across held offices, in percent rounded half up. Blank when there are no non-replaced hygiene appointments.'],
    ['Chair utilization', 'Sum of scheduled minutes (local end minus local start) of completed hygiene visits in the period divided by total available hygienist provider minutes across held offices on open office days in the period, computed from active provider and office availability rules, in percent rounded half up. Blank when available hygiene minutes are zero.'],
    ['Patients per available hygiene hour', 'Completed hygiene visits in the period divided by available hygiene hours (available hygienist provider minutes divided by 60), rounded half up to two decimal places. Blank when available hygiene minutes are zero.'],
  ];

  const VISITS: Array<[string, string, string, boolean, number, number | null]> = [
    ['Soren Vale', 'C-1026', 'Hannah Brooks, RDH', true, 0, 1],
    ['Nia Calder', 'C-1027', 'Luis Ortega, RDH', true, 2, 3],
    ['Elspeth Bramwell', 'C-1028', 'Mei Tanaka, RDH', false, 4, null],
    ['Gideon Harrow', 'C-1029', 'Hannah Brooks, RDH', true, 5, 6],
  ];

  function iso(date: Date): string {
    return date.toISOString().slice(0, 10);
  }

  function shownDate(day: string): string {
    const [year, month, date] = day.split('-').map(Number);
    return `${MONTHS[month - 1]} ${date}, ${year}`;
  }

  function lastMonth(today: string): { from: string; to: string; days: string[]; totalDays: number } {
    const [year, month] = today.split('-').map(Number);
    const cursor = new Date(Date.UTC(year, month - 2, 1));
    const end = new Date(Date.UTC(year, month - 1, 1));
    const from = iso(cursor);
    const to = iso(new Date(Date.UTC(year, month - 1, 0)));
    const totalDays = Math.round((end.getTime() - cursor.getTime()) / 86_400_000);
    const days: string[] = [];
    while (cursor < end) {
      const day = iso(cursor);
      if (day !== HISTORY_VISIT) days.push(day);
      cursor.setUTCDate(cursor.getUTCDate() + 1);
    }
    return { from, to, days, totalDays };
  }

  function formatPercent(numerator: number, denominator: number): string {
    const tenths = Math.floor((numerator * 1000 + Math.floor(denominator / 2)) / denominator);
    return `${Math.floor(tenths / 10)}.${tenths % 10}%`;
  }

  function formatPerHour(visits: number, availableMinutes: number): string {
    const hundredths = Math.floor((visits * 6000 + Math.floor(availableMinutes / 2)) / availableMinutes);
    return `${Math.floor(hundredths / 100)}.${String(hundredths % 100).padStart(2, '0')} / hr`;
  }

  function formatDollars(cents: number): string {
    return `$${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, '0')}`;
  }

  function daysBefore(day: string, offset: number): string {
    const [year, month, date] = day.split('-').map(Number);
    const cursor = new Date(Date.UTC(year, month - 1, date - offset));
    return iso(cursor);
  }

  function expectedSummary(today: string, period: { from: string; to: string; totalDays: number }): string[][] {
    const fullPictureDay = daysBefore(today, 14);
    const extraDentistCents = fullPictureDay >= period.from && fullPictureDay <= period.to ? DEMO_FULL_PICTURE_CENTS : 0;
    const practiceNetCents = DEMO_HYGIENE_CENTS + DEMO_DENTIST_CENTS + extraDentistCents;
    const availableMinutes = period.totalDays * DEMO_HYGIENISTS * DEMO_MINUTES_PER_DAY;
    const availableHours = period.totalDays * DEMO_HYGIENISTS * 8;
    const share = formatPercent(DEMO_HYGIENE_CENTS, practiceNetCents);
    const utilization = formatPercent(DEMO_COMPLETED_MINUTES, availableMinutes);
    const perHour = formatPerHour(DEMO_COMPLETED_VISITS, availableMinutes);
    return [
      ['Hygiene production share', share, `${formatDollars(DEMO_HYGIENE_CENTS)} hygiene net production`, `${formatDollars(practiceNetCents)} total practice net production`],
      ['Reappointment rate', RATE_TEXT, REAPPOINTMENT_NUMERATOR, REAPPOINTMENT_DENOMINATOR],
      ['Failed appointments', '12.5%', '1 cancelled or no-show hygiene appointment', '8 non-replaced hygiene appointments'],
      ['Chair utilization', utilization, `${DEMO_COMPLETED_MINUTES} completed hygiene minutes`, `${availableMinutes} available hygiene minutes`],
      ['Patients per available hygiene hour', perHour, `${DEMO_COMPLETED_VISITS} completed hygiene visits`, `${availableHours}.0 available hygiene hours`],
    ];
  }

  function expectedRows(days: string[]): string[][] {
    return VISITS.map(([patient, , hygienist, yes, visitIndex, nextIndex]) => {
      const visit = days[visitIndex];
      const next = nextIndex === null ? null : days[nextIndex];
      assert.ok(visit);
      return [
        patient,
        shownDate(visit),
        hygienist,
        yes ? 'Yes' : 'No',
        next === null ? BLANK : shownDate(next),
        next === null ? BLANK : shownDate(visit),
      ];
    });
  }

  async function live(query = ''): Promise<ReportPayload> {
    const response = await pageJson(page, `${HYGIENE}${query}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function shownRows(): Promise<string[][]> {
    const shown = await page.evalScript('Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent))');
    return shown.result as string[][];
  }

  async function columnKeys(): Promise<Array<string | null>> {
    const shown = await page.evalScript('Array.from(document.querySelectorAll(\'[data-testid="report-column"]\')).map((column) => column.getAttribute(\'data-column\'))');
    return shown.result as Array<string | null>;
  }

  async function patientId(name: string, chart: string): Promise<string> {
    const response = await pageJson(page, `/api/people?q=${encodeURIComponent(name)}`);
    assert.equal(response.status, 200);
    const people = response.body as Array<{ display_name: string; patient_id: string; chart_number: string | null }>;
    const found = people.filter((person) => person.display_name === name && person.chart_number === chart);
    assert.equal(found.length, 1, JSON.stringify(people));
    return found[0].patient_id;
  }

  test('Control+Space t h shows all five non-zero hygiene measures for last month with 75.0 percent reappointment, j then Enter drills to Soren Vale, Nia Calder, Elspeth Bramwell and Gideon Harrow, and Backspace returns', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    const today = await page.getByTestId('date-label').attribute('data-date');
    assert.match(today ?? '', /^\d{4}-\d{2}-\d{2}$/);
    const period = lastMonth(today ?? '');
    assert.ok(period.days.length >= 8, period.days.join(','));
    const expected = expectedSummary(today ?? '', period);
    for (const row of expected) {
      assert.notEqual(row[1], BLANK);
      assert.notEqual(row[1], '0.0%');
      assert.notEqual(row[1], '100.0%');
      assert.notEqual(row[1], '0.00 / hr');
    }
    const ids = [
      await patientId('Soren Vale', 'C-1026'),
      await patientId('Nia Calder', 'C-1027'),
      await patientId('Elspeth Bramwell', 'C-1028'),
      await patientId('Gideon Harrow', 'C-1029'),
    ];
    const drillCells = VISITS.map(([patient, , hygienist, yes, visitIndex, nextIndex]) => {
      const visit = period.days[visitIndex];
      const next = nextIndex === null ? null : period.days[nextIndex];
      return [
        patient,
        visit,
        hygienist,
        yes ? 'Yes' : 'No',
        next,
        next === null ? null : visit,
      ];
    });
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-hygiene')).toContainText('Hygiene');
    await expect(page.getByTestId('menu-row-hygiene')).toContainText('h');
    await page.press('h');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Hygiene');
    await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'hygiene');
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
    await expect(page.getByTestId('report-subtitle')).toHaveText(`${shownDate(period.from)} to ${shownDate(period.to)}`);
    const summary = await live();
    assert.equal(summary.name, 'hygiene');
    assert.equal(summary.title, 'Hygiene');
    assert.equal(summary.drilled, false);
    assert.equal(summary.totals, null);
    assert.equal(summary.period?.from, period.from);
    assert.equal(summary.period?.to, period.to);
    assert.deepEqual(
      summary.rows.map((row) => [row.key, row.drill, row.patient_id]),
      [
        [PRODUCTION_SHARE, null, null],
        [RATE, RATE, null],
        [FAILED, null, null],
        [UTILIZATION, null, null],
        [PATIENTS_PER_HOUR, null, null],
      ],
    );
    assert.deepEqual(summary.rows.map((row) => row.cells), expected);
    assert.deepEqual(await columnKeys(), ['measure', 'value', 'numerator', 'denominator']);
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), ['Measure', 'Value', 'Numerator', 'Denominator']);
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="basis"]').allTextContents(), ['numerator over denominator']);
    assert.deepEqual(await shownRows(), expected);
    assert.deepEqual(summary.definitions.map((definition) => [definition.term, definition.text]), DEFINITIONS);
    assert.deepEqual(await page.locator('[data-testid="report-definitions"] dt').allTextContents(), DEFINITIONS.map(([term]) => term));
    assert.deepEqual(await page.locator('[data-testid="report-definitions"] dd').allTextContents(), DEFINITIONS.map(([, text]) => text));
    await expect(page.getByTestId('report-totals')).toHaveCount(0);
    await expect(page.getByTestId('report-empty')).toHaveCount(0);
    await expect(page.locator(`[data-testid="report-row"][data-key="${PRODUCTION_SHARE}"]`)).toHaveAttribute('data-highlighted', 'true');
    await page.press('j');
    await expect(page.locator(`[data-testid="report-row"][data-key="${RATE}"]`)).toHaveAttribute('data-highlighted', 'true');
    const drillCursor = await page.fetchCursor();
    await page.press('Enter');
    await waitForFetch(page, drillCursor, 'drill=reappointment');
    const drill = await live('?drill=reappointment');
    assert.equal(drill.title, DRILL_TITLE);
    assert.equal(drill.drilled, true);
    assert.equal(drill.period?.from, period.from);
    assert.equal(drill.period?.to, period.to);
    assert.deepEqual(drill.rows.map((row) => row.cells), drillCells);
    assert.deepEqual(drill.rows.map((row) => row.patient_id), ids);
    await expect(page.getByTestId('report-title')).toHaveText(DRILL_TITLE);
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
    assert.deepEqual(await columnKeys(), ['patient', 'visit', 'hygienist', 'reappointed', 'next', 'booked']);
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), ['Patient', 'Visit', 'Hygienist', 'Reappointed', 'Next hygiene visit', 'Booked on']);
    assert.deepEqual(await shownRows(), expectedRows(period.days));
    await expect(page.getByTestId('report-empty')).toHaveCount(0);
    const backCursor = await page.fetchCursor();
    await page.press('Backspace');
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
    await expect(page.getByTestId('report-title')).toHaveText('Hygiene');
    assert.deepEqual(await shownRows(), expected);
    await expect(page.locator(`[data-testid="report-row"][data-key="${RATE}"]`)).toHaveAttribute('data-highlighted', 'true');
    assert.deepEqual((await page.fetchLog()).slice(backCursor).filter((entry) => entry.url.includes(HYGIENE)), []);
  });
});

describe('keyboard-reports-no-shows', () => {
  const test = bindKeyboardTests(page);

  const REPORT_PATH = '/api/reports/no_shows';

  const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';

  const PATIENT_NAME = 'Odette Brandvold';

  const SUMMARY_LABELS = ['Measure', 'Value', 'Numerator', 'Denominator'];

  const DRILL_LABELS = ['Patient', 'No-shows', 'Appointments', 'Latest no-show'];

  const WEEKDAY_KEYS: ReadonlyArray<{ id: string; key: string; label: string }> = [
    { id: 'sun', key: 'u', label: 'Sunday' },
    { id: 'mon', key: 'm', label: 'Monday' },
    { id: 'tue', key: 't', label: 'Tuesday' },
    { id: 'wed', key: 'w', label: 'Wednesday' },
    { id: 'thu', key: 'h', label: 'Thursday' },
    { id: 'fri', key: 'f', label: 'Friday' },
    { id: 'sat', key: 's', label: 'Saturday' },
  ];

  type CreatedVisit = {
    appointmentId: string;
    noShowEventId: string | null;
  };

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    );
  }

  async function columnLabels(): Promise<string[]> {
    return page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents();
  }

  function formatPercent(basisPoints: number): string {
    const tenths = Math.round(Math.abs(basisPoints) / 10);
    const sign = basisPoints < 0 ? '-' : '';
    return `${sign}${Math.floor(tenths / 10)}.${tenths % 10}%`;
  }

  function formatRateRow(report: ReportPayload): string[] {
    const row = report.rows[0];
    assert.ok(row !== undefined);
    const value = row.cells[1];
    return [
      String(row.cells[0]),
      value === null ? '—' : formatPercent(Number(value)),
      String(row.cells[2]),
      String(row.cells[3]),
    ];
  }

  function weekdayOf(isoDate: string): { id: string; key: string; label: string } {
    const [year, month, day] = isoDate.split('-').map(Number);
    const index = new Date(Date.UTC(year ?? 2026, (month ?? 1) - 1, day ?? 1)).getUTCDay();
    const entry = WEEKDAY_KEYS[index];
    assert.ok(entry !== undefined);
    return entry;
  }

  function otherWeekday(current: { id: string }): { id: string; key: string; label: string } {
    const index = WEEKDAY_KEYS.findIndex((entry) => entry.id === current.id);
    const next = WEEKDAY_KEYS[(index + 1) % WEEKDAY_KEYS.length];
    assert.ok(next !== undefined);
    return next;
  }

  async function liveReport(query: string): Promise<ReportPayload> {
    const response = await pageJson(page, `${REPORT_PATH}?${query}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as ReportPayload;
  }

  async function patientIdFor(name: string): Promise<string> {
    const response = await pageJson(page, `/api/people?q=${encodeURIComponent(name)}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    const people = response.body as Array<{ display_name: string; patient_id: string }>;
    const found = people.find((person) => person.display_name === name);
    assert.ok(found !== undefined, `expected ${name} in /api/people`);
    return found.patient_id;
  }

  async function bookAndMark(
    officeId: string,
    patientId: string,
    operatoryId: string,
    providerId: string,
    typeId: string,
    startsLocal: string,
    noShow: boolean,
  ): Promise<CreatedVisit> {
    const booked = await pageJson(page, '/api/appointments', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        patient_id: patientId,
        office_id: officeId,
        appointment_type_id: typeId,
        starts_local: startsLocal,
        minutes: 20,
        operatory_id: operatoryId,
        provider_id: providerId,
        exam_dentist_id: null,
      },
    });
    assert.equal(booked.ok, true, JSON.stringify(booked.body));
    const appointmentId = (booked.body as { appointment_id: string }).appointment_id;
    if (!noShow) return { appointmentId, noShowEventId: null };
    const missed = await pageJson(page, `/api/appointments/${encodeURIComponent(appointmentId)}/no-show`, {
      method: 'POST',
    });
    assert.equal(missed.ok, true, JSON.stringify(missed.body));
    const noShowEventId = (missed.body as { event_id: string }).event_id;
    return { appointmentId, noShowEventId };
  }

  async function cleanupVisits(created: readonly CreatedVisit[]): Promise<void> {
    for (const visit of [...created].reverse()) {
      if (visit.noShowEventId !== null) {
        await pageJson(page, `/api/appointments/${encodeURIComponent(visit.appointmentId)}/undo`, {
          method: 'POST',
          body: { event_id: visit.noShowEventId },
        });
      }
      await pageJson(page, `/api/appointments/${encodeURIComponent(visit.appointmentId)}/cancel`, {
        method: 'POST',
      });
    }
  }

  test('manager opens Control+Space t n, switches to this month, filters by provider, appointment type, weekday, patient and removes filters by keys, drills to repeat no-show patients and opens the patient with o', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    const officesResponse = await pageJson(page, '/api/offices');
    assert.equal(officesResponse.ok, true);
    const officeId = (officesResponse.body as OfficePayload[])[0]?.id ?? '';
    assert.notEqual(officeId, '');
    const today = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
    assert.match(today, /^\d{4}-\d{2}-\d{2}$/);

    const bookResponse = await pageJson(page, `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${today}`);
    assert.equal(bookResponse.ok, true);
    const chair = (bookResponse.body as DayBookPayload).operatories.find((entry) => entry.kind === 'chair');
    assert.ok(chair !== undefined);

    const providersResponse = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(officeId)}`);
    assert.equal(providersResponse.ok, true);
    const providers = providersResponse.body as OfficeProviderPayload[];
    const dentistIndex = providers.findIndex((entry) => entry.provider_role === 'dentist');
    const hygienistIndex = providers.findIndex((entry) => entry.provider_role === 'hygienist');
    assert.ok(dentistIndex >= 0 && dentistIndex < 9);
    assert.ok(hygienistIndex >= 0 && hygienistIndex < 9);
    const dentist = providers[dentistIndex] as OfficeProviderPayload;
    const hygienist = providers[hygienistIndex] as OfficeProviderPayload;

    const typesResponse = await pageJson(page, `/api/appointment-types?office_id=${encodeURIComponent(officeId)}`);
    assert.equal(typesResponse.ok, true);
    const types = typesResponse.body as BookingAppointmentTypePayload[];
    const emergencyIndex = types.findIndex((entry) => entry.is_emergency);
    assert.ok(emergencyIndex >= 0 && emergencyIndex < 9);
    const emergencyType = types[emergencyIndex] as BookingAppointmentTypePayload;

    const patientId = await patientIdFor(PATIENT_NAME);
    const beforePatient = await liveReport(`period=this_month&patient_id=${encodeURIComponent(patientId)}`);
    assert.deepEqual(beforePatient.rows[0]?.cells, ['No-show rate', null, '0 no-shows', '0 appointments']);

    const todayWeekday = weekdayOf(today);
    const anotherWeekday = otherWeekday(todayWeekday);
    const created: CreatedVisit[] = [];

    try {
      created.push(await bookAndMark(officeId, patientId, chair.id, dentist.id, emergencyType.id, `${today}T06:00:00`, true));
      created.push(await bookAndMark(officeId, patientId, chair.id, dentist.id, emergencyType.id, `${today}T06:30:00`, true));
      created.push(await bookAndMark(officeId, patientId, chair.id, dentist.id, emergencyType.id, `${today}T07:00:00`, false));

      const thisMonth = await liveReport('period=this_month');
      const byHygienist = await liveReport(`period=this_month&provider_id=${encodeURIComponent(hygienist.id)}`);
      const byProvider = await liveReport(`period=this_month&provider_id=${encodeURIComponent(dentist.id)}`);
      const byProviderAndType = await liveReport(
        `period=this_month&provider_id=${encodeURIComponent(dentist.id)}&appointment_type_id=${encodeURIComponent(emergencyType.id)}`,
      );
      const byAllThree = await liveReport(
        `period=this_month&provider_id=${encodeURIComponent(dentist.id)}&appointment_type_id=${encodeURIComponent(emergencyType.id)}&weekday=${todayWeekday.id}`,
      );
      const byOtherWeekday = await liveReport(
        `period=this_month&provider_id=${encodeURIComponent(dentist.id)}&appointment_type_id=${encodeURIComponent(emergencyType.id)}&weekday=${anotherWeekday.id}`,
      );
      const byPatient = await liveReport(`period=this_month&patient_id=${encodeURIComponent(patientId)}`);

      assert.notEqual(thisMonth.rows[0]?.cells[1], null);
      assert.notEqual(thisMonth.rows[0]?.cells[1], 0);
      assert.notEqual(thisMonth.rows[0]?.cells[1], 10_000);
      assert.notEqual(byHygienist.rows[0]?.cells[3], thisMonth.rows[0]?.cells[3]);
      assert.notEqual(byProviderAndType.rows[0]?.cells[3], byProvider.rows[0]?.cells[3]);
      assert.notEqual(byOtherWeekday.rows[0]?.cells[3], byAllThree.rows[0]?.cells[3]);
      assert.deepEqual(byPatient.rows[0]?.cells, ['No-show rate', 6667, '2 no-shows', '3 appointments']);

      await page.startKeyboardOnly();

      await pressSequence(page, ['Control+Space', 't']);
      await expect(page.getByTestId('menu-title')).toHaveText('Reports');
      await expect(page.getByTestId('menu-row-no_shows')).toContainText('No-shows');
      await expect(page.getByTestId('menu-row-no_shows')).toContainText('n');
      await page.press('n');
      await expect(page.getByTestId('report-card')).toBeVisible();
      await expect(page.getByTestId('report-title')).toHaveText('No-shows');
      await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'no_shows');
      await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
      assert.deepEqual(await columnLabels(), SUMMARY_LABELS);

      const periodCursor = await page.fetchCursor();
      await pressSequence(page, ['t', 'm']);
      await waitForFetch(page, periodCursor, 'period=this_month');
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      assert.deepEqual(await shownRows(), [formatRateRow(thisMonth)]);

      const hygienistCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('p');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press(String(hygienistIndex + 1));
      await waitForFetch(page, hygienistCursor, `provider_id=${hygienist.id}`);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-subtitle')).toContainText(hygienist.name);
      assert.deepEqual(await shownRows(), [formatRateRow(byHygienist)]);

      const providerCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('p');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press(String(dentistIndex + 1));
      await waitForFetch(page, providerCursor, `provider_id=${dentist.id}`);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-subtitle')).toContainText(dentist.name);
      assert.deepEqual(await shownRows(), [formatRateRow(byProvider)]);

      const typeCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('y');
      await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
      await page.press(String(emergencyIndex + 1));
      await waitForFetch(page, typeCursor, `appointment_type_id=${emergencyType.id}`);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-subtitle')).toContainText(emergencyType.name);
      assert.deepEqual(await shownRows(), [formatRateRow(byProviderAndType)]);

      const otherWeekdayCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('w');
      await expect(page.getByTestId('menu-title')).toHaveText('Weekday');
      await page.press(anotherWeekday.key);
      await waitForFetch(page, otherWeekdayCursor, `weekday=${anotherWeekday.id}`);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-subtitle')).toContainText(anotherWeekday.label);
      assert.deepEqual(await shownRows(), [formatRateRow(byOtherWeekday)]);

      const weekdayCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('w');
      await expect(page.getByTestId('menu-title')).toHaveText('Weekday');
      await page.press(todayWeekday.key);
      await waitForFetch(page, weekdayCursor, `weekday=${todayWeekday.id}`);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-subtitle')).toContainText(todayWeekday.label);
      assert.deepEqual(await shownRows(), [formatRateRow(byAllThree)]);

      const drillCursor = await page.fetchCursor();
      await page.press('Enter');
      await waitForFetch(page, drillCursor, 'drill=repeat_patients');
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
      await expect(page.getByTestId('report-title')).toHaveText('No-shows · Repeat patients');
      assert.deepEqual(await columnLabels(), DRILL_LABELS);
      const drillRows = await shownRows();
      assert.deepEqual(drillRows, [[PATIENT_NAME, '2', '3', shortDate(today)]]);

      await page.press('Backspace');
      await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
      await expect(page.getByTestId('report-title')).toHaveText('No-shows');
      assert.deepEqual(await shownRows(), [formatRateRow(byAllThree)]);

      const redrillCursor = await page.fetchCursor();
      await page.press('Enter');
      await waitForFetch(page, redrillCursor, 'drill=repeat_patients');
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');

      await page.press('o');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);

      await pressSequence(page, ['Control+Space', 't', 'n']);
      await expect(page.getByTestId('report-card')).toBeVisible();
      const reopenCursor = await page.fetchCursor();
      await pressSequence(page, ['t', 'm']);
      await waitForFetch(page, reopenCursor, 'period=this_month');
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);

      const patientCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('a');
      await waitForFetch(page, patientCursor, `patient_id=${patientId}`);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await expect(page.getByTestId('report-subtitle')).toContainText(PATIENT_NAME);
      assert.deepEqual(await shownRows(), [['No-show rate', '66.7%', '2 no-shows', '3 appointments']]);

      const removeCursor = await page.fetchCursor();
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press('x');
      await waitForFetch(page, removeCursor, REPORT_PATH);
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      assert.deepEqual(await shownRows(), [formatRateRow(thisMonth)]);
    } finally {
      await cleanupVisits(created);
    }
  });
});

describe('keyboard-reports-own-production', () => {
  const test = bindKeyboardTests(page);

  const { sessionFor, asUser } = ledgerKit(page);

  const PRODUCTION = '/api/reports/production';

  const DENTIST_NAME = 'Dr. Naomi Abernathy';

  const FINANCIAL_REPORTS = ['ar_aging', 'write_offs', 'credit_balances', 'unapplied_payments', 'contracted_fees', 'close_history', 'close_exceptions'] as const;

  const PRODUCTION_ENTRY: ReportIndexEntryPayload = {
    name: 'production',
    key: 'p',
    title: 'Production',
    group: 'production',
    default_period: 'this_month',
    filters: ['group_by'],
    required_filters: [],
    group_by: [
      { value: 'provider', label: 'By provider' },
      { value: 'month', label: 'By month' },
    ],
  };

  const PAYER_VARIANCE_ENTRY: ReportIndexEntryPayload = {
    name: 'payer_variance',
    key: 'v',
    title: 'Payer variance',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const DENIALS_ENTRY: ReportIndexEntryPayload = {
    name: 'denials',
    key: 'd',
    title: 'Denials',
    group: 'worklist',
    default_period: null,
    filters: ['group_by'],
    required_filters: [],
    group_by: [{ value: 'reason', label: 'By reason' }],
  };

  const UNCONFIRMED_ENTRY: ReportIndexEntryPayload = {
    name: 'unconfirmed',
    key: 'u',
    title: 'Unconfirmed call list',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const REACTIVATION_ENTRY: ReportIndexEntryPayload = {
    name: 'reactivation',
    key: 'r',
    title: 'Reactivation',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const AGED_UNBILLED_ENTRY: ReportIndexEntryPayload = {
    name: 'aged_unbilled',
    key: 'b',
    title: 'Aged unbilled',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const PERIO_STAGE_ENTRY: ReportIndexEntryPayload = {
    name: 'perio_stage_changes',
    key: 'g',
    title: 'Perio stage changes',
    group: 'clinical',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const EMERGENCY_VISITS_ENTRY: ReportIndexEntryPayload = {
    name: 'emergency_visits',
    key: 'y',
    title: 'Emergency visits',
    group: 'schedule',
    default_period: 'this_month',
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const LAB_CASES_ENTRY: ReportIndexEntryPayload = {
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

  const RECALL_OUTREACH_ENTRY: ReportIndexEntryPayload = {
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

  const SCHEDULE_CALLS_ENTRY: ReportIndexEntryPayload = {
    name: 'schedule_calls',
    key: 'z',
    title: 'Schedule change call list',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const REFERRALS_ENTRY: ReportIndexEntryPayload = {
    name: 'referrals',
    key: '2',
    title: 'Referrals',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const PREDETERMINATIONS_ENTRY: ReportIndexEntryPayload = {
    name: 'predeterminations',
    key: 'q',
    title: 'Predeterminations',
    group: 'worklist',
    default_period: null,
    filters: ['group_by'],
    required_filters: [],
    group_by: [{ value: 'exceptions', label: 'Exceptions' }],
  };

  const PAYMENT_PLANS_ENTRY: ReportIndexEntryPayload = {
    name: 'payment_plans',
    key: 'o',
    title: 'Payment plans',
    group: 'worklist',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  };

  const DENTIST_INDEX: readonly ReportIndexEntryPayload[] = [
    PRODUCTION_ENTRY,
    PAYER_VARIANCE_ENTRY,
    DENIALS_ENTRY,
    UNCONFIRMED_ENTRY,
    REACTIVATION_ENTRY,
    AGED_UNBILLED_ENTRY,
    PERIO_STAGE_ENTRY,
    EMERGENCY_VISITS_ENTRY,
    LAB_CASES_ENTRY,
    PREDETERMINATIONS_ENTRY,
    PAYMENT_PLANS_ENTRY,
    RECALL_OUTREACH_ENTRY,
    SCHEDULE_CALLS_ENTRY,
    REFERRALS_ENTRY,
  ];

  const HYGIENIST_INDEX: readonly ReportIndexEntryPayload[] = [
    PRODUCTION_ENTRY,
    UNCONFIRMED_ENTRY,
    PERIO_STAGE_ENTRY,
    EMERGENCY_VISITS_ENTRY,
    LAB_CASES_ENTRY,
    RECALL_OUTREACH_ENTRY,
    SCHEDULE_CALLS_ENTRY,
    REFERRALS_ENTRY,
  ];

  function dollars(cents: number): string {
    const sign = cents < 0 ? '-' : '';
    const magnitude = Math.abs(cents);
    return `${sign}$${Math.floor(magnitude / 100)}.${String(magnitude % 100).padStart(2, '0')}`;
  }

  function cents(text: string): number {
    return Math.round(Number(text.replace('$', '')) * 100);
  }

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    );
  }

  async function totalsShown(): Promise<string[]> {
    return page.locator('[data-testid="report-totals"] td').allTextContents();
  }

  async function menuRowIds(): Promise<string[]> {
    return read(
      `Array.from(document.querySelectorAll('[data-testid^="menu-row-"]')).map((row) => row.getAttribute('data-testid').slice('menu-row-'.length))`,
    );
  }

  test('associate dentist Control+Space t lists Production without financial reports, opens only Dr. Naomi Abernathy and her drill lines, and direct financial reads return 404', async () => {
    await openDayBook(page, DEMO_USERS.clinician);
    await page.startKeyboardOnly();

    const index = await pageJson(page, '/api/reports');
    assert.equal(index.status, 200, JSON.stringify(index.body));
    assert.deepEqual(index.body, DENTIST_INDEX);

    const liveResponse = await pageJson(page, PRODUCTION);
    assert.equal(liveResponse.status, 200, JSON.stringify(liveResponse.body));
    const live = liveResponse.body as ReportPayload;
    assert.equal(live.rows.length, 1);
    assert.equal(live.rows[0]?.key, DENTIST_ID);
    assert.equal(live.rows[0]?.cells[0], DENTIST_NAME);
    assert.ok(Number(live.rows[0]?.cells[1]) > 0, 'expected non-zero production for Dr. Naomi Abernathy');
    assert.deepEqual(live.totals, [null, live.rows[0]?.cells[1], live.rows[0]?.cells[2], live.rows[0]?.cells[3]]);

    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-production')).toContainText('Production');
    await expect(page.getByTestId('menu-row-production')).toContainText('p');
    assert.deepEqual(
      await menuRowIds(),
      DENTIST_INDEX.map((entry) => entry.name),
    );

    await page.press('p');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Production');
    const expectedRow = [
      DENTIST_NAME,
      dollars(Number(live.rows[0]?.cells[1])),
      dollars(Number(live.rows[0]?.cells[2])),
      dollars(Number(live.rows[0]?.cells[3])),
    ];
    assert.deepEqual(await shownRows(), [expectedRow]);
    assert.deepEqual(await totalsShown(), ['Total', ...expectedRow.slice(1)]);

    await page.press('Enter');
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
    await expect(page.getByTestId('report-title')).toHaveText(`Production · ${DENTIST_NAME}`);
    const lines = await shownRows();
    assert.ok(lines.length >= 2, `expected multiple drill lines for ${DENTIST_NAME}, got ${lines.length}`);
    const sum = (column: number) => lines.reduce((total, line) => total + cents(line[column] ?? ''), 0);
    assert.deepEqual([sum(4), sum(5), sum(6)].map(dollars), expectedRow.slice(1));
    assert.deepEqual((await totalsShown()).slice(4), expectedRow.slice(1));

    await page.press('Backspace');
    await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'false');
    await expect(page.getByTestId('report-title')).toHaveText('Production');
    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);

    for (const financial of FINANCIAL_REPORTS) {
      const reply = await pageJson(page, `/api/reports/${financial}`);
      assert.equal(reply.status, 404, financial);
      assert.deepEqual(reply.body, { error: 'not_found' }, financial);
    }
  });

  test('hygienist holding report.own_production sees Production with zero rows while manager sees Dr. Naomi Abernathy, and drilling another provider returns empty', async () => {
    const manager = await sessionFor(DEMO_USERS.manager);
    const managerProd = await asUser<ReportPayload>(manager, PRODUCTION);
    assert.equal(managerProd.status, 200);
    assert.equal(
      managerProd.body.rows.some((row) => row.key === DENTIST_ID && Number(row.cells[1]) > 0),
      true,
    );

    await openDayBook(page, DEMO_USERS.hygienist);
    await page.startKeyboardOnly();

    const index = await pageJson(page, '/api/reports');
    assert.equal(index.status, 200, JSON.stringify(index.body));
    assert.deepEqual(index.body, HYGIENIST_INDEX);

    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await expect(page.getByTestId('menu-row-production')).toContainText('Production');
    assert.deepEqual(
      await menuRowIds(),
      HYGIENIST_INDEX.map((entry) => entry.name),
    );

    await page.press('p');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Production');
    assert.deepEqual(await shownRows(), []);
    assert.deepEqual(await totalsShown(), ['Total', '$0.00', '$0.00', '$0.00']);

    await page.press('Escape');
    await expect(page.getByTestId('report-card')).toHaveCount(0);

    const otherDrill = await pageJson(page, `${PRODUCTION}?drill=${encodeURIComponent(`provider:${DENTIST_ID}`)}`);
    assert.equal(otherDrill.status, 200);
    assert.deepEqual((otherDrill.body as ReportPayload).rows, []);
    assert.deepEqual((otherDrill.body as ReportPayload).totals, [null, null, null, null, 0, 0, 0]);

    const allDrill = await pageJson(page, `${PRODUCTION}?drill=all`);
    assert.equal(allDrill.status, 200);
    assert.deepEqual((allDrill.body as ReportPayload).rows, []);
    assert.deepEqual((allDrill.body as ReportPayload).totals, [null, null, null, null, 0, 0, 0]);

    for (const financial of ['ar_aging', 'write_offs'] as const) {
      const reply = await pageJson(page, `/api/reports/${financial}`);
      assert.equal(reply.status, 404, financial);
      assert.deepEqual(reply.body, { error: 'not_found' }, financial);
    }
  });
});

describe('emergency-report', () => {
  const test = bindKeyboardTests(page);

  const EMERGENCY_PATIENT = 'Wren Ashdown';

  const ORDINARY_PATIENT = 'Marisol Vega';

  const EARLY = '06:32';

  const LABELS = ['Date', 'Time', 'Patient', 'Provider', 'Chair', 'Status', 'Visits'];

  function cell(key: string, column: string) {
    return page.locator(`[data-testid="report-row"][data-key="${key}"] td[data-column="${column}"]`);
  }

  test('the front desk books an emergency by keys and finds it, and not an ordinary visit of the same day, on the emergency visits report', async () => {
    const opened = await openAt(page, DEMO_USERS.stockFrontDesk, EARLY);
    const book = await dayBookOf(page, opened.officeId, opened.day);
    const ordinary = book.appointments.find(
      (visit) => visit.patient_name === ORDINARY_PATIENT && visit.appointment_type?.is_emergency !== true,
    );
    assert.ok(ordinary, `expected ${ORDINARY_PATIENT} to have an ordinary visit today`);
    const firstChair = book.operatories.find((operatory) => operatory.kind === 'chair');
    assert.ok(firstChair, 'expected a chair in the day book');
    const firstProvider = (await providersFor(page, opened, await patientIdNamed(page, EMERGENCY_PATIENT))).providers[0];
    assert.ok(firstProvider, 'expected a provider for the emergency booking');
    const before = await pageJson(page, '/api/reports/emergency_visits');
    assert.equal(before.status, 200, JSON.stringify(before.body));
    const beforeCount = (before.body as ReportPayload).rows.length;
    assert.equal(beforeCount, 1);

    let bookedId: string | null = null;
    try {
      await page.startKeyboardOnly();
      await findPatientByKeys(page, EMERGENCY_PATIENT);
      await expect(page.getByTestId('menu-row-patient.emergency')).toBeVisible();
      await page.press('g');
      await expect(page.getByTestId('menu-title')).toHaveText('Provider');
      await page.press('Enter');
      await expect(page.getByTestId('menu-title')).toHaveText('Chair');
      const cursor = await page.fetchCursor();
      await page.press('Enter');
      const posted = await finishBooking(page, cursor);
      bookedId = (JSON.parse(posted.responseBody) as { appointment_id: string }).appointment_id;
      await expect(page.getByTestId('registration-toast')).toHaveText(`Booked emergency visit for ${EMERGENCY_PATIENT}.`);

      await pressSequence(page, ['Control+Space', 't', 'y']);
      await expect(page.getByTestId('report-card')).toBeVisible();
      await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', 'emergency_visits');
      await expect(page.getByTestId('report-title')).toHaveText('Emergency visits');
      assert.deepEqual(
        await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(),
        LABELS,
      );
      await expect(page.getByTestId('report-row')).toHaveCount(beforeCount + 1);
      await expect(cell(bookedId, 'date')).toHaveText(shortDate(opened.day));
      await expect(cell(bookedId, 'time')).toHaveText('6:30 AM');
      await expect(cell(bookedId, 'patient')).toHaveText(EMERGENCY_PATIENT);
      await expect(cell(bookedId, 'provider')).toHaveText(firstProvider.name);
      await expect(cell(bookedId, 'chair')).toHaveText(firstChair.name);
      await expect(cell(bookedId, 'status')).toHaveText('Scheduled');
      await expect(cell(bookedId, 'visits')).toHaveText('1');
      assert.deepEqual(await page.locator('[data-testid="report-totals"] td').allTextContents(), [
        'Total',
        '—',
        '—',
        '—',
        '—',
        '—',
        String(beforeCount + 1),
      ]);
      const listedPatients = await page.locator('[data-testid="report-row"] td[data-column="patient"]').allTextContents();
      assert.equal(listedPatients.includes(EMERGENCY_PATIENT), true);
      assert.equal(listedPatients.includes(ORDINARY_PATIENT), false);
      await expect(page.locator(`[data-testid="report-row"][data-key="${ordinary.appointment_id}"]`)).toHaveCount(0);
    } finally {
      if (bookedId !== null) {
        await pageJson(page, `/api/appointments/${encodeURIComponent(bookedId)}/cancel`, {
          method: 'POST',
          body: { idempotency_key: randomUUID() },
        });
      }
    }
  });
});

describe('patient-audit', () => {
  const test = bindKeyboardTests(page);

  const MARISOL = 'Marisol Vega';

  const MARISOL_CHART = 'C-1001';

  const PATIENT_LABEL = 'Vega, Marisol';

  const AUDIT_PATH = '/api/reports/patient_audit';

  const INDEX_PATH = '/api/reports';

  const COLUMN_LABELS = ['When', 'User', 'Action', 'Record', 'Field', 'Before', 'After', 'Outcome', 'Missing permission'];

  const COLUMN_KEYS = ['when', 'user', 'action', 'record', 'field', 'before', 'after', 'outcome', 'permission'];

  const EMPTY_CELL = '—';

  function pathname(url: string): string {
    return new URL(url, 'http://127.0.0.1').pathname;
  }

  function readsOf(entries: FetchEntry[], path: string): FetchEntry[] {
    return entries.filter((entry) => entry.method === 'GET' && pathname(entry.url) === path);
  }

  async function read<T>(script: string): Promise<T> {
    return (await page.evalScript(script)).result as T;
  }

  async function shownRows(): Promise<string[][]> {
    return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
  }

  async function keepAuditBodies(): Promise<void> {
    const installed = await read<boolean>(`(() => {
      const previous = window.fetch.bind(window);
      window.fetch = async (...args) => {
        const response = await previous(...args);
        const raw = args[0];
        const url = typeof raw === 'string' ? raw : raw instanceof Request ? raw.url : String(raw);
        if (url.includes('/api/reports/patient_audit')) {
          const text = await response.clone().text();
          const log = globalThis.__abFetchLog || [];
          for (let index = log.length - 1; index >= 0; index -= 1) {
            if (String(log[index].url).includes('/api/reports/patient_audit') && log[index].responseBody === '') {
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

  function shownFrom(report: ReportPayload): string[][] {
    assert.deepEqual(
      report.columns.map((column) => column.kind),
      ['text', 'text', 'text', 'text', 'text', 'text', 'text', 'text', 'text'],
    );
    return report.rows.map((row) => row.cells.map((cell) => (cell === null ? EMPTY_CELL : String(cell))));
  }

  test("Control+Space t a opens the audit trail of the current patient with the server's rows, and the manager's own view of that patient is listed", async () => {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    const visit = (await liveBook(page)).appointments.find(
      (entry) => entry.patient_name === MARISOL && entry.chart_number === MARISOL_CHART && entry.status !== 'cancelled',
    );
    assert.ok(visit);
    await selectVisitWithKeys(page, visit);
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', visit.patient_id);
    await expect(page.getByTestId('current-patient-name')).toHaveText(MARISOL);
    await pressSequence(page, ['Control+Space', 'p']);
    await expect(page.getByTestId('menu-title')).toHaveText('Patient');
    await page.press('d');
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);
    await keepAuditBodies();
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('a');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Patient audit trail');
    const reads = readsOf((await page.fetchLog()).slice(cursor), AUDIT_PATH);
    assert.equal(reads.length, 1);
    const readUrl = new URL(reads[0]?.url ?? '', 'http://127.0.0.1');
    assert.deepEqual([...readUrl.searchParams.keys()], ['patient_id']);
    assert.equal(readUrl.searchParams.get('patient_id'), visit.patient_id);
    assert.equal(reads[0]?.status, 200);
    const report = JSON.parse(reads[0]?.responseBody ?? '') as ReportPayload;
    assert.equal(report.name, 'patient_audit');
    assert.deepEqual(report.filters.map((filter) => ({ name: filter.name, value: filter.value, label: filter.label })), [
      { name: 'patient_id', value: visit.patient_id, label: PATIENT_LABEL },
    ]);
    assert.ok(report.period);
    await expect(page.getByTestId('report-subtitle')).toHaveText(`${shortDate(report.period.from)} to ${shortDate(report.period.to)} · ${PATIENT_LABEL}`);
    assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), COLUMN_LABELS);
    assert.deepEqual(
      await read(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
      COLUMN_KEYS,
    );
    const shown = await shownRows();
    assert.deepEqual(shown, shownFrom(report));
    assert.equal(shown.some((row) => row[1] === 'Office Manager' && row[7] === 'success'), true);
  });

  test('f on the Patient audit trail card opens no filter menu and reads no staff list', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    const visit = (await liveBook(page)).appointments.find(
      (entry) => entry.patient_name === MARISOL && entry.chart_number === MARISOL_CHART && entry.status !== 'cancelled',
    );
    assert.ok(visit);
    await selectVisitWithKeys(page, visit);
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('a');
    await expect(page.getByTestId('report-title')).toHaveText('Patient audit trail');
    const cursor = await page.fetchCursor();
    await page.press('f');
    await delay(300);
    await expect(page.getByTestId('menu-title')).toHaveCount(0);
    await expect(page.getByTestId('report-card')).toBeVisible();
    assert.deepEqual(readsOf((await page.fetchLog()).slice(cursor), '/api/staff'), []);
  });

  test('with no current patient t a says Find a patient first and reads nothing', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    await expect(page.getByTestId('current-patient-name')).toHaveText('No patient');
    await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', '');
    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 't']);
    await expect(page.getByTestId('menu-title')).toHaveText('Reports');
    await page.press('a');
    await expect(page.getByTestId('registration-toast')).toHaveText('Find a patient first');
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    const log = (await page.fetchLog()).slice(cursor);
    assert.equal(readsOf(log, INDEX_PATH).length >= 1, true);
    assert.deepEqual(readsOf(log, AUDIT_PATH), []);
  });
});
