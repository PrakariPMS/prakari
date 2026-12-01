import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  BookingAppointmentTypePayload,
  OfficePayload,
  OfficeProviderPayload,
  ReportIndexEntryPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-keyboard-reports-filters', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { requested } = ledgerKit(page);

const REPORT_PATH = '/api/reports/no_shows';
const UNSUPPORTED_PATH = '/api/reports/carrier_summary';
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const GENERATED_AT = '2026-11-16T21:42:09Z';

const FOUR_FILTER_ENTRY: ReportIndexEntryPayload = {
  name: 'no_shows',
  key: 'n',
  title: 'No-shows',
  group: 'schedule',
  default_period: 'last_month',
  filters: ['provider_id', 'appointment_type_id', 'weekday', 'patient_id'],
  required_filters: [],
  group_by: [],
};

const UNSUPPORTED_ONLY_ENTRY: ReportIndexEntryPayload = {
  name: 'carrier_summary',
  key: 'k',
  title: 'Carrier summary',
  group: 'insurance',
  default_period: 'this_month',
  filters: ['carrier_id'],
  required_filters: [],
  group_by: [],
};

const STUB_REPORT: ReportPayload = {
  name: 'no_shows',
  title: 'No-shows',
  generated_at: GENERATED_AT,
  period: { from: '2026-10-01', to: '2026-10-31', label: 'Last month' },
  office_id: null,
  filters: [],
  columns: [
    { key: 'measure', label: 'Measure', kind: 'text', basis: null, phi: false },
    { key: 'rate', label: 'Rate', kind: 'percent', basis: 'no-shows over scheduled', phi: false },
  ],
  rows: [{ key: 'no_show_rate', cells: ['No-show rate', 625], drill: null, patient_id: null }],
  totals: null,
  totals_drill: null,
  definitions: [{ term: 'No-show rate', text: 'No-shows over scheduled appointments.' }],
  drilled: false,
};

const STUB_UNSUPPORTED_REPORT: ReportPayload = {
  ...STUB_REPORT,
  name: 'carrier_summary',
  title: 'Carrier summary',
};

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function menuRowIds(): Promise<string[]> {
  return read(
    `Array.from(document.querySelectorAll('[data-testid^="menu-row-"]')).map((row) => row.getAttribute('data-testid').slice('menu-row-'.length))`,
  );
}

async function menuRowKeys(): Promise<string[]> {
  return read(
    `Array.from(document.querySelectorAll('[data-testid^="menu-row-"]')).map((row) => row.querySelector('.key')?.textContent ?? '')`,
  );
}

async function menuRowLabels(): Promise<string[]> {
  return read(
    `Array.from(document.querySelectorAll('[data-testid^="menu-row-"]')).map((row) => row.querySelector('.label')?.textContent ?? '')`,
  );
}

async function reportReads(cursor: number, path = REPORT_PATH): Promise<string[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'GET' && entry.url.includes(path))
    .map((entry) => entry.url);
}

function readParams(url: string | undefined): Record<string, string> {
  return Object.fromEntries(new URLSearchParams(url?.split('?')[1] ?? ''));
}

async function signInManager(): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
}

async function liveOfficeId(): Promise<string> {
  const offices = await pageJson(page, '/api/offices');
  assert.equal(offices.ok, true);
  const first = (offices.body as OfficePayload[])[0];
  assert.ok(first !== undefined);
  return first.id;
}

async function liveProviders(officeId: string): Promise<OfficeProviderPayload[]> {
  const response = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(officeId)}`);
  assert.equal(response.ok, true);
  return response.body as OfficeProviderPayload[];
}

async function liveAppointmentTypes(officeId: string): Promise<BookingAppointmentTypePayload[]> {
  const response = await pageJson(page, `/api/appointment-types?office_id=${encodeURIComponent(officeId)}`);
  assert.equal(response.ok, true);
  return response.body as BookingAppointmentTypePayload[];
}

async function stubFourFilterReport(): Promise<void> {
  await page.setFetchRules([
    { urlIncludes: REPORT_PATH, method: 'GET', respond: { status: 200, body: STUB_REPORT } },
    { urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [FOUR_FILTER_ENTRY] } },
  ]);
}

async function openFourFilterReport(): Promise<void> {
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('n');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('No-shows');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
}

test('f lists the four declared filters in order without Group by or Remove, f p 1 and f y 1 pick live values, and f w h adds weekday=thu keeping the period', async () => {
  await signInManager();
  const officeId = await liveOfficeId();
  const providers = await liveProviders(officeId);
  const types = await liveAppointmentTypes(officeId);
  assert.ok(providers.length >= 2, 'demo office has at least two providers');
  assert.ok(types.length >= 2, 'demo office has at least two appointment types');
  const firstProvider = providers[0] as OfficeProviderPayload;
  const firstType = types[0] as BookingAppointmentTypePayload;
  await stubFourFilterReport();
  await openFourFilterReport();

  const periodCursor = await page.fetchCursor();
  await pressSequence(page, ['t', 'l']);
  await requested(periodCursor, 'period=last_month');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);

  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  assert.deepEqual(await menuRowIds(), ['provider_id', 'appointment_type_id', 'weekday', 'patient_id']);
  assert.deepEqual(await menuRowKeys(), ['p', 'y', 'w', 'a']);
  assert.deepEqual(await menuRowLabels(), ['Provider', 'Appointment type', 'Weekday', 'Patient']);

  const providerCursor = await page.fetchCursor();
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  assert.deepEqual(await menuRowIds(), providers.map((provider) => provider.id));
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await requested(providerCursor, `provider_id=${firstProvider.id}`);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual((await reportReads(providerCursor)).map(readParams), [
    { period: 'last_month', provider_id: firstProvider.id },
  ]);

  const weekdayCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('w');
  await expect(page.getByTestId('menu-title')).toHaveText('Weekday');
  assert.deepEqual(await menuRowKeys(), ['m', 't', 'w', 'h', 'f', 's', 'u']);
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await requested(weekdayCursor, 'weekday=thu');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual((await reportReads(weekdayCursor)).map(readParams), [
    { period: 'last_month', provider_id: firstProvider.id, weekday: 'thu' },
  ]);

  const typeCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('y');
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  assert.deepEqual(await menuRowIds(), types.map((entry) => entry.id));
  await page.press('1');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await requested(typeCursor, `appointment_type_id=${firstType.id}`);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual((await reportReads(typeCursor)).map(readParams), [
    { period: 'last_month', provider_id: firstProvider.id, weekday: 'thu', appointment_type_id: firstType.id },
  ]);
});

test('f a shows Choose a patient first disabled without a current patient and reads nothing, and sends the current patient id once one is chosen by keys', async () => {
  await signInManager();
  await stubFourFilterReport();
  await openFourFilterReport();

  const cursorWithout = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await expect(page.getByTestId('menu-row-patient_id')).toHaveAttribute('aria-disabled', 'true');
  await expect(page.getByTestId('menu-reason-patient_id')).toHaveText('Choose a patient first.');
  await page.press('a');
  await delay(200);
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  assert.deepEqual(await reportReads(cursorWithout), []);
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  const visit = (await liveBook(page)).appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit !== undefined);
  await selectVisitWithKeys(page, visit);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', visit.patient_id);

  await openFourFilterReport();
  const cursorWith = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await expect(page.getByTestId('menu-reason-patient_id')).toHaveCount(0);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await requested(cursorWith, `patient_id=${visit.patient_id}`);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual((await reportReads(cursorWith)).map(readParams), [{ patient_id: visit.patient_id }]);
});

test('f x removes the only filter at once, and with two applied asks which and removes only that one', async () => {
  await signInManager();
  const officeId = await liveOfficeId();
  const providers = await liveProviders(officeId);
  const firstProvider = providers[0] as OfficeProviderPayload;
  await stubFourFilterReport();
  await openFourFilterReport();

  const addOne = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('w');
  await expect(page.getByTestId('menu-title')).toHaveText('Weekday');
  await page.press('h');
  await requested(addOne, 'weekday=thu');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);

  const removeOne = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  assert.deepEqual(await menuRowIds(), ['provider_id', 'appointment_type_id', 'weekday', 'patient_id', 'remove']);
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await requested(removeOne, REPORT_PATH);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual((await reportReads(removeOne)).map(readParams), [{}]);

  const addFirst = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('1');
  await requested(addFirst, `provider_id=${firstProvider.id}`);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);

  const addSecond = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('w');
  await expect(page.getByTestId('menu-title')).toHaveText('Weekday');
  await page.press('h');
  await requested(addSecond, 'weekday=thu');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);

  const removeOneOfTwo = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Remove');
  assert.deepEqual(await menuRowIds(), ['provider_id', 'weekday']);
  assert.deepEqual(await menuRowKeys(), ['p', 'w']);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await requested(removeOneOfTwo, 'weekday=thu');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  assert.deepEqual((await reportReads(removeOneOfTwo)).map(readParams), [{ weekday: 'thu' }]);
});

test('Esc on step 1 or on the value step reads nothing and leaves the card open, and f does nothing on a report declaring only unsupported filters', async () => {
  await signInManager();
  await stubFourFilterReport();
  await openFourFilterReport();

  const cursorStep1 = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await delay(200);
  assert.deepEqual(await reportReads(cursorStep1), []);

  const cursorValue = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('w');
  await expect(page.getByTestId('menu-title')).toHaveText('Weekday');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await delay(200);
  assert.deepEqual(await reportReads(cursorValue), []);

  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await page.setFetchRules([
    { urlIncludes: UNSUPPORTED_PATH, method: 'GET', respond: { status: 200, body: STUB_UNSUPPORTED_REPORT } },
    { urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [UNSUPPORTED_ONLY_ENTRY] } },
  ]);
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('k');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Carrier summary');
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);

  const cursorUnsupported = await page.fetchCursor();
  await page.press('f');
  await delay(200);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual(await reportReads(cursorUnsupported, UNSUPPORTED_PATH), []);
});

it('pointer variant, outside the keyboard-only claims: closing the report card while the providers or appointment-types read is held opens no menu and reads no report when the read lands', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  for (const [key, path] of [
    ['p', '/api/providers'],
    ['y', '/api/appointment-types'],
  ] as const) {
    await page.setFetchRules([
      { urlIncludes: REPORT_PATH, method: 'GET', respond: { status: 200, body: STUB_REPORT } },
      { urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [FOUR_FILTER_ENTRY] } },
      { urlIncludes: path, method: 'GET', holdFirst: true, holdUntilReleased: true },
    ]);
    await openFourFilterReport();
    const cursor = await page.fetchCursor();
    try {
      await page.press('f');
      await expect(page.getByTestId('menu-title')).toHaveText('Filter');
      await page.press(key);
      await requested(cursor, path);
      await expect(page.locator(WORKING_BAR)).toHaveCount(1);
      await page.locator('[data-testid="report-card"] .close').click();
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await page.releaseHold();
      await expect(page.locator(WORKING_BAR)).toHaveCount(0);
      await delay(300);
      assert.equal(await page.getByTestId('command-menu').count(), 0);
      assert.equal(await page.getByTestId('report-card').count(), 0);
      assert.equal(await page.getByTestId('registration-toast').count(), 0);
      assert.deepEqual(await reportReads(cursor), []);
    } finally {
      await page.releaseHold();
    }
  }
});

it('pointer variant, outside the keyboard-only claims: a 500 on a held providers read that lands after the close button closed the report card shows no toast and leaves the card closed', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.setFetchRules([
    { urlIncludes: REPORT_PATH, method: 'GET', respond: { status: 200, body: STUB_REPORT } },
    { urlIncludes: '/api/reports', method: 'GET', respond: { status: 200, body: [FOUR_FILTER_ENTRY] } },
    { urlIncludes: '/api/providers', method: 'GET', holdFirst: true, holdUntilReleased: true, respond: internalError() },
  ]);
  await openFourFilterReport();
  const cursor = await page.fetchCursor();
  try {
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Filter');
    await page.press('p');
    await requested(cursor, '/api/providers');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await delay(300);
    assert.equal(await page.getByTestId('registration-toast').count(), 0);
    assert.equal(await page.getByTestId('command-menu').count(), 0);
    assert.equal(await page.getByTestId('report-card').count(), 0);
    assert.deepEqual(await reportReads(cursor), []);
  } finally {
    await page.releaseHold();
  }
});
