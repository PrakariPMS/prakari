import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ReportPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence } from './keyboard.ts';

const page = new Browser('prakari-keyboard-custom-worklists', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, run));
}

test('W23-03: front desk saves a custom worklist with selected columns, reopens it from Worklists, and exports CSV', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);

  await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
  const card = page.getByTestId('report-card');
  await expect(card).toBeVisible();
  await expect(page.getByTestId('report-title')).toContainText('Unconfirmed');

  await page.getByTestId('report-save-worklist').click();
  await expect(page.getByTestId('save-worklist-panel')).toBeVisible();

  const customName = `Morning Calls ${crypto.randomUUID().slice(0, 6)}`;
  await page.getByTestId('save-worklist-name').fill(customName);

  for (const col of ['provider', 'type', 'call', 'phone', 'preference', 'confirmation']) {
    const checkbox = page.getByTestId(`save-worklist-col-${col}`);
    await checkbox.click();
  }

  await page.getByTestId('save-worklist-submit').click();
  await expect(page.getByTestId('report-title')).toContainText(customName);
  await expect(page.getByTestId('report-saved-badge')).toContainText('Saved · Personal');
  await expect(page.getByTestId('report-column')).toHaveCount(2);

  await page.press('Escape');
  await expect(card).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 'w']);
  const savedRow = page.locator('[data-testid^="menu-row-saved:"]').first();
  await expect(savedRow).toBeVisible();
  await expect(savedRow).toContainText(customName);
  await savedRow.click();

  await expect(card).toBeVisible();
  await expect(page.getByTestId('report-title')).toContainText(customName);
  await expect(page.getByTestId('report-column')).toHaveCount(2);

  const cursor = await page.fetchCursor();
  await page.getByTestId('report-export-csv').click();

  await expect(page.getByTestId('registration-toast')).toContainText('Exported');
  const fetches = (await page.fetchLog()).slice(cursor);
  const csvCall = fetches.find(
    (entry) => entry.url.includes('/api/worklists/saved/') && entry.url.includes('format=csv'),
  );
  assert.ok(csvCall, 'expected saved worklist CSV export fetch');
  assert.equal(csvCall.status, 200);
});

test('W23-04: front desk previews batch outreach skipping opted-out patient, sees cap enforcement, and executes safely', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);

  const reportRes = await pageJson(
    page,
    `/api/reports/unconfirmed?office_id=${encodeURIComponent(book.office_id)}`,
  );
  assert.equal(reportRes.status, 200);
  const report = reportRes.body as ReportPayload;
  const firstPatientId = report.rows.find((row) => row.patient_id !== null)?.patient_id;
  assert.ok(firstPatientId, 'expected an unconfirmed visit linked to a patient');

  const stopRes = await pageJson(
    page,
    `/api/patients/${encodeURIComponent(firstPatientId)}/outreach-stop`,
    {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        reason: 'do_not_contact',
      },
    },
  );
  assert.equal(stopRes.status, 200, JSON.stringify(stopRes.body));

  await openDayBook(page, DEMO_USERS.owner);
  const capOne = await pageJson(page, '/api/practice/worklist-batch-policy', {
    method: 'PUT',
    body: {
      idempotency_key: crypto.randomUUID(),
      max_batch_size: 1,
    },
  });
  assert.equal(capOne.status, 200, JSON.stringify(capOne.body));

  await openDayBook(page, DEMO_USERS.frontDesk);
  await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
  const card = page.getByTestId('report-card');
  await expect(card).toBeVisible();

  await page.getByTestId('report-batch-action').click();
  const drawer = page.getByTestId('worklist-batch-drawer');
  await expect(drawer).toBeVisible();
  await expect(drawer).toHaveAttribute('data-phase', 'configuring');

  await page.getByTestId('batch-preview-btn').click();
  await expect(drawer).toHaveAttribute('data-phase', 'preview_ready');
  await expect(page.getByTestId('batch-cap-warning')).toBeVisible();
  await expect(
    page.locator(
      `[data-testid="batch-skipped-row"][data-patient-id="${firstPatientId}"][data-reason="outreach_stop"]`,
    ),
  ).toBeVisible();
  assert.notEqual(await page.getByTestId('batch-execute-btn').attribute('disabled'), null);

  await openDayBook(page, DEMO_USERS.owner);
  const capRestore = await pageJson(page, '/api/practice/worklist-batch-policy', {
    method: 'PUT',
    body: {
      idempotency_key: crypto.randomUUID(),
      max_batch_size: 50,
    },
  });
  assert.equal(capRestore.status, 200, JSON.stringify(capRestore.body));

  await openDayBook(page, DEMO_USERS.frontDesk);
  await pressSequence(page, ['Control+Space', 'g', 'w', 'u']);
  await expect(card).toBeVisible();
  await page.press('b');
  await expect(drawer).toBeVisible();

  await page.getByTestId('batch-preview-btn').click();
  await expect(drawer).toHaveAttribute('data-phase', 'preview_ready');
  await expect(page.getByTestId('batch-cap-warning')).toHaveCount(0);
  await expect(
    page.locator(
      `[data-testid="batch-skipped-row"][data-patient-id="${firstPatientId}"][data-reason="outreach_stop"]`,
    ),
  ).toBeVisible();

  const eligibleCountText = await page.getByTestId('batch-eligible-count').text();
  const eligibleCount = Number((eligibleCountText ?? '').trim());
  assert.ok(eligibleCount >= 1, `expected >= 1 eligible patient, got ${eligibleCountText}`);

  await page.getByTestId('batch-execute-btn').click();
  await expect(drawer).toHaveAttribute('data-phase', 'done');
  await expect(page.getByTestId('batch-result-succeeded')).toHaveText(String(eligibleCount));
  await expect(page.getByTestId('batch-result-outreach-stop')).toHaveText('1');
});
