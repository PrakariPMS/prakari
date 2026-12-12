import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-analytics', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

test('Manager runs Accounting summary report, sees bar strip, and switches trailing 90 day period', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  const accountingRow = page.getByTestId('menu-row-accounting_summary');
  await expect(accountingRow).toBeVisible();
  await page.press('Shift+C');

  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Accounting summary');
  await expect(page.getByTestId('report-table')).toContainText('Accounts receivable');
  await expect(page.getByTestId('report-table')).toContainText('Accrual');

  // Switch to Trailing 90 days via Period menu
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Period');
  await page.press('9');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.locator('[data-testid="command-bar"][data-working="true"]')).toHaveCount(0);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  // Production report shows monochrome SVG bar strip across providers
  await pressSequence(page, ['Control+Space', 't', 'p']);
  await expect(page.getByTestId('report-card')).toBeVisible();
  const rowsCount = await page.getByTestId('report-row').count();
  if (rowsCount >= 2) {
    await expect(page.getByTestId('report-bar-strip')).toBeVisible();
  }
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
});

test('Manager opens Morning huddle via command menu and closes with Escape', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText('Day end');
  await expect(page.getByTestId('menu-row-dayend.huddle')).toBeVisible();
  await page.press('u');

  await expect(page.getByTestId('huddle-card')).toBeVisible();
  await expect(page.getByTestId('huddle-title')).toContainText('Morning huddle');
  await expect(page.getByTestId('huddle-yesterday')).toBeVisible();
  await expect(page.getByTestId('huddle-summary')).toBeVisible();

  await page.press('Escape');
  await expect(page.getByTestId('huddle-card')).toHaveCount(0);
});

test('Owner configures Analytics goals, opens Practice scorecard, switches period, and inspects AR snapshot', async () => {
  await openDayBook(page, DEMO_USERS.owner);
  await page.startKeyboardOnly();

  // Set collection rate target = 96%
  await pressSequence(page, ['Control+Space', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Setup');
  await page.press('z');
  await expect(page.getByTestId('menu-title')).toHaveText('Analytics goals');
  await page.press('c');

  const input = page.getByTestId('menu-filter');
  await expect(input).toBeVisible();
  await typeIntoFocused(page, input, '96');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Save analytics goals?');
  await expect(page.getByTestId('menu-row-save')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  // Open Practice goals view via Day end -> k
  await pressSequence(page, ['Control+Space', 'd', 'k']);
  await expect(page.getByTestId('practice-goals-view')).toBeVisible();
  await expect(page.getByTestId('scorecard-card')).toBeVisible();
  await expect(page.getByTestId('scorecard-title')).toContainText('Practice analytics');
  await expect(page.getByTestId('scorecard-period')).toHaveValue('last_6_months');
  await expect(page.getByTestId('goals-charts')).toBeVisible();
  await expect(page.getByTestId('goals-chart-production')).toBeVisible();
  await expect(
    page.locator('[data-metric="collection_rate"] [data-field="target"]'),
  ).toHaveText('96.0%');
  await expect(page.getByTestId('scorecard-ar')).toBeVisible();

  // Switch period via keyboard shortcut (t -> 9)
  await pressSequence(page, ['t', '9']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('scorecard-prior-period')).toContainText('Compared to');

  // Verify goals persisted via API
  const goalsRes = await pageJson(page, '/api/practice/analytics-goals');
  assert.equal(goalsRes.status, 200);
  assert.equal((goalsRes.body as { collection_rate_target_pct: number | null }).collection_rate_target_pct, 96);

  await page.press('Escape');
  await expect(page.getByTestId('practice-goals-view')).toHaveCount(0);
  await expect(page.getByTestId('daybook-bar')).toBeVisible();
});

test('Clinician without financial or setup.office permissions cannot see Accounting summary or edit Analytics goals', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-accounting_summary')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Setup');
  const goalsRows = page.getByTestId('menu-row-setup.analytics_goals');
  if ((await goalsRows.count()) > 0) {
    await expect(goalsRows).toHaveClass(/dimmed/);
  }
  await page.press('Escape');
});
