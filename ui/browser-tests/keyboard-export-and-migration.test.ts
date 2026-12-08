import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect, PERMISSIONS_PROBE, type FetchEntry } from './browser.ts';
import { officeLocal, openDayBook } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-keyboard-export-and-migration', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

function postsTo(log: readonly FetchEntry[], cursor: number, path: string): FetchEntry[] {
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes(path));
}

async function numericTestId(testId: string): Promise<number> {
  const raw = await page.getByTestId(testId).text();
  const parsed = Number(raw.trim());
  assert.ok(Number.isInteger(parsed), `expected integer in ${testId}, got ${JSON.stringify(raw)}`);
  return parsed;
}

async function findPatientAndOpenMenu(query: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, query);
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toBeVisible();
}

test('W19-01: Owner exports complete practice record set with consents and data dictionary via keyboard and sees the export audited', async () => {
  await page.signInAs(DEMO_USERS.owner);
  await page.open('/');
  await page.waitUntilAll([PERMISSIONS_PROBE], 'loaded owner permissions');
  await page.startKeyboardOnly();

  const cancelCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's', 'x']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Export complete practice record set');
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.equal(postsTo(await page.fetchLog(), cancelCursor, '/api/practice/export').length, 0);

  const exportCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's', 'x']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Export complete practice record set');
  await page.press('Enter');
  await expect(page.getByTestId('export-card')).toBeVisible();
  await untilRequestsSettle(page);

  const exportPosts = postsTo(await page.fetchLog(), exportCursor, '/api/practice/export');
  assert.equal(exportPosts.length, 1);
  assert.equal(exportPosts[0]?.status, 200);

  await expect(page.getByTestId('export-reconciled')).toHaveAttribute('data-ok', 'true');
  await expect(page.getByTestId('export-reconciled')).toContainText('Reconciled');
  await expect(page.getByTestId('export-reconciled')).toContainText('Ledger balanced');

  assert.ok((await numericTestId('export-count-patients')) >= 34);
  assert.ok((await numericTestId('export-count-guardians')) >= 1);
  assert.ok((await numericTestId('export-count-coverages')) >= 1);
  assert.ok((await numericTestId('export-count-appointments')) >= 1);
  assert.ok((await numericTestId('export-count-treatment_plans')) >= 1);
  assert.ok((await numericTestId('export-count-procedures')) >= 1);
  assert.ok((await numericTestId('export-count-clinical_notes')) >= 1);
  assert.ok((await numericTestId('export-count-perio_exams')) >= 1);
  assert.ok((await numericTestId('export-count-medical_history_entries')) >= 1);
  assert.ok((await numericTestId('export-count-consents')) >= 1);
  assert.ok((await numericTestId('export-count-journal_entries')) >= 1);
  assert.ok((await numericTestId('export-count-journal_lines')) >= 2);
  assert.ok((await numericTestId('export-count-documents')) >= 1);
  assert.ok((await numericTestId('export-count-imported_claims')) >= 1);
  assert.ok((await numericTestId('export-count-tables')) >= 50);

  await page.press('d');
  await expect(page.getByTestId('registration-toast')).toHaveText('Downloaded data dictionary (dictionary.md).');

  await page.press('Escape');
  await expect(page.getByTestId('export-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 't', 'x']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-card')).toContainText('practice_export');
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('W19-01: Front desk sees setup.export dimmed naming phi.export and pressing x sends no request', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 's']);
  const exportRow = page.getByTestId('menu-row-setup.export');
  await expect(exportRow).toBeVisible();
  await expect(exportRow).toHaveClass(/dimmed/);
  await expect(exportRow).toContainText('Needs record export access');

  const cursor = await page.fetchCursor();
  await page.press('x');
  await untilRequestsSettle(page);
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole('status')).toContainText('Needs record export access');
  assert.equal(postsTo(await page.fetchLog(), cursor, '/api/practice/export').length, 0);
});

test('W19-04: Migrated patient displays 12-year-old procedure with original date in chart and historical claim read-only in claims card', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  await page.startKeyboardOnly();

  await findPatientAndOpenMenu('Linnea Sorensen');
  await page.press('c');
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('surface-19-M')).toHaveAttribute('data-kind', 'restoration');
  await expect(page.getByTestId('surface-19-O')).toHaveAttribute('data-kind', 'restoration');

  await page.press('ArrowRight');
  await page.press('ArrowDown');
  for (let step = 0; step < 20; step += 1) {
    const selected = await page.getByTestId('chart').evaluate((node) => node.getAttribute('data-selection'));
    if (selected === '19') break;
    await page.press('ArrowRight');
  }
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '19');
  await page.press('h');
  await expect(page.getByTestId('tooth-card')).toBeVisible();
  const rowText = await page.getByTestId('tooth-card-row').first().text();
  assert.match(rowText, /restoration/);
  assert.match(rowText, /MO/);
  assert.match(rowText, /completed/);
  const historicalYear = String(Number((await officeLocal(page, new Date().toISOString())).slice(0, 4)) - 12);
  assert.ok(rowText.includes(historicalYear), `expected 12-year-old year ${historicalYear} in ${rowText}`);
  await page.press('Escape');
  await expect(page.getByTestId('tooth-card')).toHaveCount(0);

  await page.reset();
  await openDayBook(page, DEMO_USERS.billing);
  await page.startKeyboardOnly();

  await findPatientAndOpenMenu('Linnea Sorensen');
  await page.press('m');
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await expect(page.getByTestId('claims-empty')).toHaveText('No claims yet.');
  await expect(page.getByTestId('historical-claims-heading')).toHaveText('Historical insurance claims');
  await expect(page.getByTestId('historical-claims-note')).toHaveText('Historical reference (cannot be resubmitted)');
  const historicalRow = page.getByTestId('historical-claim-row').first();
  await expect(historicalRow).toBeVisible();
  await expect(historicalRow).toContainText('MetLife Dental');
  await expect(historicalRow).toContainText('$240.00');
  await expect(historicalRow).toContainText('$192.00');
  await expect(historicalRow).toContainText('$48.00');
  await expect(historicalRow).toContainText('legacy_pms #LEG-CLM-2014-001');
  await expect(historicalRow).toContainText(historicalYear);

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
});
