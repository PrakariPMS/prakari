import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ReportIndexEntryPayload, ReportPayload } from '../src/lib/api/types.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { delay, openDayBook, pageJson } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-keyboard-reports-export', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { requested } = ledgerKit(page);

const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const EXPORTS_COLUMNS = ['When', 'User', 'Report', 'Rows', 'Fields', 'PHI', 'Over limit'];
const EXPORTS_KEYS = ['when', 'user', 'report', 'rows', 'fields', 'phi', 'over_limit'];

type CapturedDownload = {
  filename: string;
  mime: string;
  csv: string;
};

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function installDownloadCapture(): Promise<void> {
  const ok = await read<boolean>(`(() => {
    const blobs = new Map();
    const downloads = [];
    const origCreate = URL.createObjectURL.bind(URL);
    const origRevoke = URL.revokeObjectURL.bind(URL);
    const origClick = HTMLAnchorElement.prototype.click;
    URL.createObjectURL = (blob) => {
      const url = origCreate(blob);
      blobs.set(url, blob);
      return url;
    };
    URL.revokeObjectURL = (url) => {
      origRevoke(url);
    };
    HTMLAnchorElement.prototype.click = function () {
      const blob = blobs.get(this.href);
      if (blob instanceof Blob) {
        const entry = { filename: this.download, mime: blob.type, csv: '' };
        downloads.push(entry);
        blob.text().then((text) => {
          entry.csv = text;
        });
        return;
      }
      origClick.call(this);
    };
    globalThis.__capturedDownloads = downloads;
    return true;
  })()`);
  assert.equal(ok, true);
}

async function waitForDownloads(expectedCount: number): Promise<CapturedDownload[]> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const items = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
    if (items.length >= expectedCount && items.every((item) => item.csv !== '')) {
      return items;
    }
    await delay(40);
  }
  const actual = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
  throw new Error(`timed out waiting for ${expectedCount} downloads; got ${JSON.stringify(actual)}`);
}

async function shownRows(): Promise<string[][]> {
  return read(`Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`);
}

function moneyCsv(cents: number): string {
  const sign = cents < 0 ? '-' : '';
  const abs = Math.abs(cents);
  return `${sign}${Math.floor(abs / 100)}.${String(abs % 100).padStart(2, '0')}`;
}

test('W16-08: pressing x on Production exports valid CSV matching screen rows with exact filename and toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const live = (await pageJson(page, '/api/reports/production')).body as ReportPayload;
  assert.ok(live.period !== null);
  assert.ok(live.rows.length > 0);

  await installDownloadCapture();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('p');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.locator('[data-testid="report-card"] .keys')).toContainText('Export CSV');

  await page.press('x');
  const expectedToast = live.rows.length === 1 ? 'Exported 1 row.' : `Exported ${live.rows.length} rows.`;
  await expect(page.getByTestId('registration-toast')).toHaveText(expectedToast);

  const downloads = await waitForDownloads(1);
  assert.equal(downloads.length, 1);
  const file = downloads[0];
  assert.ok(file !== undefined);
  assert.equal(file.filename, `production-${live.period.from}-${live.period.to}.csv`);
  assert.equal(file.mime, 'text/csv;charset=utf-8');
  const lines = file.csv.split('\r\n').filter((line) => line !== '');
  assert.equal(lines.length, live.rows.length + 1);
  assert.equal(lines[0], 'Provider,Gross,Adjustments,Net');
  const expectedLines = live.rows.map((row) => {
    const provider = String(row.cells[0]);
    const escapedProvider = provider.includes(',') ? `"${provider}"` : provider;
    return [
      escapedProvider,
      moneyCsv(Number(row.cells[1])),
      moneyCsv(Number(row.cells[2])),
      moneyCsv(Number(row.cells[3])),
    ].join(',');
  });
  assert.deepEqual(lines.slice(1), expectedLines);
});

test('W16-08: a user without phi.export gets PHI columns stripped while a phi.export holder receives them', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  await installDownloadCapture();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('r');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Reactivation');
  const billingRows = await shownRows();
  assert.equal(billingRows.length, 1);
  assert.equal(billingRows[0]?.[0], 'Brandvold, Odette');

  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText('Exported 1 row.');
  const billingDownloads = await waitForDownloads(1);
  const billingFile = billingDownloads[0];
  assert.ok(billingFile !== undefined);
  assert.equal(billingFile.filename, 'reactivation.csv');
  const billingLines = billingFile.csv.split('\r\n').filter((line) => line !== '');
  assert.equal(billingLines.length, 2);
  assert.equal(billingLines[0], 'Last visit,Last provider,Lifetime production,Unscheduled treatment');
  assert.equal(billingFile.csv.includes('Brandvold'), false);

  await page.endKeyboardOnly();
  await page.reset();

  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await installDownloadCapture();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('r');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText('Exported 1 row.');
  const managerDownloads = await waitForDownloads(1);
  const managerFile = managerDownloads[0];
  assert.ok(managerFile !== undefined);
  assert.equal(managerFile.filename, 'reactivation.csv');
  const managerLines = managerFile.csv.split('\r\n').filter((line) => line !== '');
  assert.equal(managerLines.length, 2);
  assert.equal(managerLines[0], 'Patient,Last visit,Last provider,Lifetime production,Unscheduled treatment');
  assert.equal(managerLines[1]?.startsWith('"Brandvold, Odette",'), true);
});

test('W16-08: pressing x on a drilled Production view exports its lines and Escape cancels a held export without downloading', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await installDownloadCapture();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('p');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('report-card')).toHaveAttribute('data-drilled', 'true');
  const drilledRowCount = (await shownRows()).length;
  assert.ok(drilledRowCount >= 1);

  await page.press('x');
  const expectedToast = drilledRowCount === 1 ? 'Exported 1 row.' : `Exported ${drilledRowCount} rows.`;
  await expect(page.getByTestId('registration-toast')).toHaveText(expectedToast);
  const downloads = await waitForDownloads(1);
  const lines = (downloads[0]?.csv ?? '').split('\r\n').filter((line) => line !== '');
  assert.equal(lines[0], 'Patient,Service date,Code,Tooth,Fee,Adjustment,Net');
  assert.equal(lines.length, drilledRowCount + 1);

  await page.setFetchRules([{ urlIncludes: 'format=csv', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('x');
    await requested(cursor, 'format=csv');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.press('Escape');
    await expect(page.locator(WORKING_BAR)).toHaveCount(0);
    await page.releaseHold();
    await delay(300);
    const afterCancel = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
    assert.equal(afterCancel.length, 1);
  } finally {
    await page.releaseHold();
  }
});

test('W18-03: security officer opens Control+Space t x Exports report and sees logged exports and Over limit alerts while non-auditors do not see it', async () => {
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();
  const billingIndex = (await pageJson(page, '/api/reports')).body as ReportIndexEntryPayload[];
  assert.equal(billingIndex.some((entry) => entry.name === 'exports'), false);
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-exports')).toHaveCount(0);
  await page.press('Escape');
  await page.endKeyboardOnly();
  await page.reset();

  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await installDownloadCapture();

  const managerIndex = (await pageJson(page, '/api/reports')).body as ReportIndexEntryPayload[];
  const exportsEntry = managerIndex.find((entry) => entry.name === 'exports');
  assert.deepEqual(exportsEntry, {
    name: 'exports',
    key: 'x',
    title: 'Exports',
    group: 'security',
    default_period: null,
    filters: [],
    required_filters: [],
    group_by: [],
  });
  assert.deepEqual(
    managerIndex.map((entry) => entry.name),
    [
      'production',
      'payer_variance',
      'denials',
      'unconfirmed',
      'patient_audit',
      'reactivation',
      'credit_balances',
      'aged_unbilled',
      'write_offs',
      'hygiene',
      'unapplied_payments',
      'contracted_fees',
      'ar_aging',
      'case_acceptance',
      'emergency_visits',
      'no_shows',
      'unscheduled_treatment',
      'lab_cases',
      'exports',
      'predeterminations',
      'payment_plans',
      'new_patients',
      'recall_outreach',
      'close_exceptions',
      'schedule_calls',
      'prescriptions',
      'referrals',
      'overdue_tasks',
      'provider_collections',
    ],
  );

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await page.press('r');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText('Exported 1 row.');
  await waitForDownloads(1);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-exports')).toContainText('Exports');
  await expect(page.getByTestId('menu-row-exports')).toContainText('x');
  await page.press('x');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Exports');
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), EXPORTS_COLUMNS);
  assert.deepEqual(
    await read<string[]>(`Array.from(document.querySelectorAll('[data-testid="report-column"]')).map((column) => column.getAttribute('data-column'))`),
    EXPORTS_KEYS,
  );
  const liveRows = await shownRows();
  assert.ok(liveRows.length >= 1);
  assert.equal(liveRows[0]?.[1], 'Office Manager');
  assert.equal(liveRows[0]?.[2], 'reactivation');
  assert.equal(liveRows[0]?.[3], '1');
  assert.equal(liveRows[0]?.[4], 'Patient, Last visit, Last provider, Lifetime production, Unscheduled treatment');
  assert.equal(liveRows[0]?.[5], 'Yes');
  assert.equal(liveRows[0]?.[6], 'No');
  await expect(page.getByTestId('report-definitions')).toContainText('Over limit');

  const liveExportsPayload = (await pageJson(page, '/api/reports/exports')).body as ReportPayload;
  const overLimitPayload: ReportPayload = {
    ...liveExportsPayload,
    rows: [
      {
        key: '01JD000000000000000000BULK',
        cells: [
          '2026-10-18 22:40:00',
          'Front Desk',
          'unscheduled_treatment',
          1850,
          'Patient, Unscheduled value, Date accepted',
          'Yes',
          'Yes',
        ],
        drill: null,
        patient_id: null,
      },
      ...liveExportsPayload.rows,
    ],
  };
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
  await page.setFetchRules([{ urlIncludes: '/api/reports/exports', method: 'GET', respond: { status: 200, body: overLimitPayload } }]);
  await pressSequence(page, ['Control+Space', 't', 'x']);
  await expect(page.getByTestId('report-title')).toHaveText('Exports');
  const alertRows = await shownRows();
  assert.deepEqual(alertRows[0], [
    '2026-10-18 22:40:00',
    'Front Desk',
    'unscheduled_treatment',
    '1850',
    'Patient, Unscheduled value, Date accepted',
    'Yes',
    'Yes',
  ]);
});

it('pointer variant, outside the keyboard-only claims: a CSV export that lands with 200 after the close button closed the card downloads nothing and shows no toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await installDownloadCapture();
  await pressSequence(page, ['Control+Space', 't', 'p']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.setFetchRules([{ urlIncludes: 'format=csv', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('x');
    await requested(cursor, 'format=csv');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await waitForFetch(page, cursor, 'format=csv');
    await delay(200);
    const downloads = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
    assert.equal(downloads.length, 0);
    assert.equal(await read<number>(`document.querySelectorAll('[data-testid="registration-toast"]').length`), 0);
  } finally {
    await page.releaseHold();
  }
});

it('pointer variant, outside the keyboard-only claims: a failed CSV export that lands after the close button closed the card leaves it closed and shows no toast', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await installDownloadCapture();
  await pressSequence(page, ['Control+Space', 't', 'p']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.setFetchRules([
    { urlIncludes: 'format=csv', method: 'GET', holdFirst: true, holdUntilReleased: true, respond: internalError('Export unavailable.') },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('x');
    await requested(cursor, 'format=csv');
    await expect(page.locator(WORKING_BAR)).toHaveCount(1);
    await page.locator('[data-testid="report-card"] .close').click();
    await expect(page.getByTestId('report-card')).toHaveCount(0);
    await page.releaseHold();
    await waitForFetch(page, cursor, 'format=csv');
    await delay(200);
    const downloads = await read<CapturedDownload[]>(`globalThis.__capturedDownloads ?? []`);
    assert.equal(downloads.length, 0);
    assert.equal(await read<number>(`document.querySelectorAll('[data-testid="report-card"]').length`), 0);
    assert.equal(await read<number>(`document.querySelectorAll('[data-testid="registration-toast"]').length`), 0);
  } finally {
    await page.releaseHold();
  }
});
