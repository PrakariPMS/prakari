import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import {
  bindChartTests,
  chartIdOf,
  commandIdsOf,
  commandPostsSince,
  delay,
  dropChartRecord,
  openMarisolAsClinician,
  openNamedChart,
  requestJson,
  signInClinician,
  typeText,
  waitForCommand,
} from './chart.ts';
import { expectFixtureFinding, expectFixturePlanCodes, type FixtureFinding, type FixturePlanItem } from './usability-fixture.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-chart-menu', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindChartTests(page);

type BridgePost = {
  commands: Array<{
    command: string;
    items: FixturePlanItem[];
  }>;
};

test('the Menu button then one key records the usability fixture Missing finding on the selected tooth', async (ids) => {
  await openMarisolAsClinician(page);
  await page.getByTestId('tooth-28').click();
  await page.getByTestId('chart-menu').click();
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-row-record.missing')).toBeVisible();
  const cursor = await page.fetchCursor();
  await page.press('m');
  const entry = await waitForCommand(page, cursor, (item) => item.ok);
  const commandId = (JSON.parse(entry.responseBody) as { command_id: string }).command_id;
  ids.push(commandId);
  expectFixtureFinding(
    requestJson<{ commands: Array<{ input: FixtureFinding }> }>(entry).commands[0].input,
    1,
    await chartIdOf(page),
    (await page.getByTestId('chart-history').attribute('data-today')) ?? '',
  );
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}, true);

test('selecting teeth 24 and 26 and planning a bridge records retainers and the pontic', async () => {
  await signInClinician(page);
  await openNamedChart(page, 'Amara Castellanos');
  await page.getByTestId('tooth-24').click();
  await page.getByTestId('tooth-26').click({ modifiers: ['ControlOrMeta'] });
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '24 26');
  await page.getByTestId('chart-menu').click();
  await page.getByTestId('menu-row-record.plan').click();
  await page.getByTestId('menu-row-record.plan.bridge').click();
  await page.getByTestId('menu-row-record.plan.bridge.pfm').click();
  const cursor = await page.fetchCursor();
  await page.getByTestId('menu-row-record.plan.bridge.pfm.high_noble').click();
  const entry = await waitForCommand(page, cursor, (item) => item.ok);
  const sent = requestJson<BridgePost>(entry);
  assert.equal(sent.commands.length, 1);
  assert.equal(sent.commands[0]?.command, 'plan_items');
  assert.deepEqual(
    sent.commands[0]?.items.map((item) => item.target.tooth),
    ['24', '25', '26'],
  );
  assert.equal(sent.commands[0]?.items.every((item) => item.material === 'porcelain_fused_to_metal'), true);
  assert.equal(sent.commands[0]?.items.every((item) => item.alloy === 'high_noble'), true);
  expectFixturePlanCodes(sent.commands[0]?.items ?? [], 6);
  await expect(page.getByTestId('chart-toast')).toContainText('retainers #24, #26, pontic #25');
  await expect(page.getByTestId('bridge-24-26')).toHaveCount(1);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
}, true);

test('an existing root canal and a planned root canal on one tooth are both drawn without a page error', async (ids) => {
  await openMarisolAsClinician(page);
  await page.getByTestId('tooth-27').click();
  await page.getByTestId('chart-menu').click();
  await page.getByTestId('menu-row-record.existing').click();
  const existingCursor = await page.fetchCursor();
  await page.getByTestId('menu-row-record.existing.root_canal').click();
  const existing = await waitForCommand(page, existingCursor, (item) => item.ok);
  ids.push((JSON.parse(existing.responseBody) as { command_id: string }).command_id);
  await expect(page.getByTestId('glyph-27-root_canal')).toHaveCount(1);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '27');
  await page.getByTestId('chart-menu').click();
  await page.getByTestId('menu-row-record.plan').click();
  const plannedCursor = await page.fetchCursor();
  await page.getByTestId('menu-row-record.plan.root_canal').click();
  const planned = await waitForCommand(page, plannedCursor, (item) => item.ok);
  ids.push(...commandIdsOf(planned));
  await expect(page.getByTestId('glyph-27-root_canal~planned')).toHaveCount(1);
  await expect(page.getByTestId('glyph-27-root_canal~planned')).toHaveAttribute('data-legend', 'planned');
  await expect(page.getByTestId('glyph-27-root_canal')).toHaveCount(1);
  await expect(page.getByTestId('glyph-27-root_canal')).toHaveAttribute('data-legend', 'existing');
  assert.deepEqual((await page.run(['errors'])).errors ?? [], []);
}, true);

test('a user without chart.record sees tooth rows dimmed, and arrow keys move the tooth menu highlight, Escape returns focus to the chart, Enter on Missing records it, and choosing Missing by mouse records it with Undo', async (ids) => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  const menu = page.getByTestId('chart-context-menu');
  const active = menu.locator('[data-testid="context-row"][data-active="true"]');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu.locator('[data-row="record.missing"]')).toHaveClass(/dimmed/);
  await expect(menu.locator('[data-row="record.missing"]')).toContainText('Needs clinical charting access');
  await expect(menu.locator('[data-row="record.plan"]')).toHaveClass(/dimmed/);
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
  await page.setFetchRules([]);
  await page.reload();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.waitForPermissions();
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Missing', exact: true })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Condition' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Existing' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Plan' })).toBeVisible();
  await expect(menu.locator('[data-row="record.missing"]')).not.toHaveClass(/dimmed/);
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  await expect(active).toHaveCount(1);
  await expect(active).toHaveAttribute('data-row', 'record.missing');
  await page.press('ArrowDown');
  await expect(active).toHaveAttribute('data-row', 'record.missing_reason');
  await page.press('ArrowUp');
  await expect(active).toHaveAttribute('data-row', 'record.missing');
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
  await expect(page.getByTestId('chart')).toBeFocused();
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(0);

  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeFocused();
  await expect(active).toHaveAttribute('data-row', 'record.missing');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const entry = await waitForCommand(page, cursor, (item) => item.ok);
  ids.push((JSON.parse(entry.responseBody) as { command_id: string }).command_id);
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(menu).toHaveCount(0);
  await page.getByTestId('tooth-27').click({ button: 'right' });
  const mouseCursor = await page.fetchCursor();
  await page.getByRole('menuitem', { name: 'Missing', exact: true }).click();
  const mouse = await waitForCommand(page, mouseCursor, (item) => item.ok);
  ids.push((JSON.parse(mouse.responseBody) as { command_id: string }).command_id);
  await expect(page.getByTestId('glyph-27-missing')).toHaveCount(1);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #27 · Ctrl+Z Undo');
}, true);

test('Escape in the chart menu goes back to the chart rows and a second Escape closes it', async () => {
  await openMarisolAsClinician(page);
  await page.getByTestId('chart-menu').click();
  await expect(page.getByTestId('command-menu')).toBeVisible();
  const crumbs = page.locator('[data-testid="command-menu"] .crumb');
  await expect(crumbs).toHaveCount(1);
  await expect(crumbs).toContainText('Record');
  await page.press('p');
  await expect(crumbs).toHaveCount(2);
  await expect(crumbs.nth(1)).toContainText('Plan');
  await expect(page.getByTestId('menu-row-record.plan.crown')).toBeVisible();
  await page.press('Escape');
  await expect(crumbs).toHaveCount(1);
  await expect(page.getByTestId('menu-row-record.plan')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}, true);

test('Control+Space opens the chart menu at the root, even from a quick line that holds text', async () => {
  await openMarisolAsClinician(page);
  await page.getByTestId('chart').focus();
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-row-record')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const line = page.getByTestId('quick-line');
  await typeText(page, line, '28 x');
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-row-record')).toBeVisible();
  await expect(line).toHaveValue('28 x');
}, true);

test('the Menu badge advertises ^Space, names Ctrl+Space in its tooltip, and the Control+k alias still opens the chart menu at the root', async () => {
  await openMarisolAsClinician(page);
  const button = page.getByTestId('chart-menu');
  await expect(button.locator('kbd')).toHaveText('^Space');
  await expect(button).toHaveAttribute('title', 'Menu (Ctrl+Space)');
  await expect(button).toHaveAttribute('aria-keyshortcuts', 'Control+Space');
  await page.getByTestId('chart').focus();
  await expect(page.getByTestId('chart')).toBeFocused();
  await page.press('Control+k');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-row-record')).toBeVisible();
  await page.press('r');
  await expect(page.getByTestId('menu-row-record.plan')).toBeVisible();
}, true);

const CHART_RECORD_REFUSAL =
  'Needs clinical charting access. Dental assistant, Dentist, Expanded-function hygienist or EFDA or Hygienist can do this.';

const TOOTH_28_ROW_IDS = [
  'record.missing',
  'record.missing_reason',
  'record.condition',
  'record.existing',
  'record.plan',
];

function apiFetchesAfter(log: readonly FetchEntry[], cursor: number): string[] {
  return log
    .slice(cursor)
    .filter((entry) => entry.url.includes('/api/'))
    .map((entry) => `${entry.method} ${entry.url}`);
}

async function readContextMenuState(): Promise<
  Array<{ id: string; dimmed: boolean; active: boolean; hint: string | null }>
> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-testid="chart-context-menu"] [data-testid="context-row"]')).map(
      (row) => ({
        id: row.getAttribute('data-row') ?? '',
        dimmed: row.classList.contains('dimmed'),
        active: row.getAttribute('data-active') === 'true',
        hint: row.querySelector('.hint')?.textContent?.trim() ?? null,
      }),
    ),
  );
}

async function waitForSettledFetches(): Promise<void> {
  await delay(300);
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = await page.fetchLog();
    if (log.every((entry) => entry.done)) break;
    await delay(50);
  }
}

test('a dimmed tooth context row never takes data-active on open so it cannot look like the choice Enter will make', async () => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  await page.waitForPermissions();
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  await expect(menu.locator('[data-row="record.missing"]')).toHaveClass(/dimmed/);
  await expect(menu.locator('[data-row="record.missing"]')).toContainText('Needs clinical charting access');

  const rows = await readContextMenuState();
  assert.deepEqual(
    rows.map((row) => row.id),
    TOOTH_28_ROW_IDS,
  );
  assert.equal(rows.every((row) => row.dimmed && row.hint === 'Needs clinical charting access'), true);
  assert.deepEqual(
    rows.filter((row) => row.dimmed && row.active).map((row) => row.id),
    [],
    'no dimmed row may have data-active="true" on open',
  );
  const firstActable = rows.find((row) => !row.dimmed)?.id ?? null;
  const activeIds = rows.filter((row) => row.active).map((row) => row.id);
  assert.deepEqual(
    activeIds,
    firstActable === null ? [] : [firstActable],
    'on open, only the first actable row may be active (none when no row can act)',
  );
});

test('ArrowDown and ArrowUp in the tooth context menu leave no row active when every row is dimmed', async () => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  await page.waitForPermissions();
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  await expect(menu.locator('[data-row="record.missing"]')).toHaveClass(/dimmed/);

  const keys = [
    ...Array.from({ length: TOOTH_28_ROW_IDS.length }, () => 'ArrowDown'),
    ...Array.from({ length: TOOTH_28_ROW_IDS.length }, () => 'ArrowUp'),
  ];
  for (const key of keys) {
    await page.press(key);
    const rows = await readContextMenuState();
    assert.equal(rows.every((row) => row.dimmed), true);
    const activeIds = rows.filter((row) => row.active).map((row) => row.id);
    assert.deepEqual(activeIds, [], `${key} left a dimmed row active so the menu looked ready to run something`);
  }
});

test('Enter on open in the tooth context menu does nothing and sends no request when every row is dimmed', async () => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  await page.waitForPermissions();
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  await expect(menu.locator('[data-row="record.missing"]')).toHaveClass(/dimmed/);

  const rowsBefore = await readContextMenuState();
  assert.equal(rowsBefore.every((row) => row.dimmed), true);

  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await waitForSettledFetches();

  assert.equal(await menu.count(), 1, 'Enter must leave an all-dimmed tooth context menu open');
  assert.equal(
    await page.getByTestId('command-menu').count(),
    0,
    'Enter on an all-dimmed tooth context menu must not open the command menu',
  );
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(0);
});

test('Escape closes an all-dimmed tooth context menu without posting a command because no row can act', async () => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  await page.waitForPermissions();
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  await expect(menu.locator('[data-row="record.missing"]')).toHaveClass(/dimmed/);

  const cursor = await page.fetchCursor();
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
  await waitForSettledFetches();
  assert.deepEqual(
    await commandPostsSince(page, cursor),
    [],
    'Escape must dismiss the menu without posting a command because the menu must not act as if it will run something',
  );
});

test('clicking a dimmed tooth context row opens the Needs chart.record refusal and posts no command so the refusal stays reachable by click while the menu does not look ready to run', async () => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  await page.waitForPermissions();
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  const firstRow = menu.locator('[data-row="record.missing"]');
  await expect(firstRow).toHaveClass(/dimmed/);
  await expect(firstRow).toContainText('Needs clinical charting access');

  const cursor = await page.fetchCursor();
  await firstRow.click();
  await waitForSettledFetches();

  const commandMenu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(commandMenu).toBeVisible();
  await expect(commandMenu.getByRole('status')).toHaveText(CHART_RECORD_REFUSAL);
  await expect(commandMenu.getByRole('status')).toContainText('Needs clinical charting access');
  await expect(menu).toHaveCount(0);
  assert.deepEqual(
    await commandPostsSince(page, cursor),
    [],
    'clicking a dimmed row must show its refusal without posting a command because a refusal must stay reachable by click without running anything',
  );
});

test('a Dentist with all permissions opens the tooth context menu on Missing and steps through rows in the same ArrowDown order as on main', async () => {
  await openMarisolAsClinician(page);
  await page.waitForPermissions();
  const menu = page.getByTestId('chart-context-menu');
  const active = menu.locator('[data-testid="context-row"][data-active="true"]');
  await page.getByTestId('tooth-28').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  assert.equal(await menu.locator('[data-testid="context-row"].dimmed').count(), 0);
  await expect(active).toHaveCount(1);
  await expect(active).toHaveAttribute('data-row', 'record.missing');

  const expectedOrder = [
    'record.missing_reason',
    'record.condition',
    'record.existing',
    'record.plan',
    'record.missing',
  ];
  const visited: string[] = [];
  let current = 'record.missing';
  for (let i = 0; i < expectedOrder.length; i += 1) {
    await page.press('ArrowDown');
    await active.matches(`result.found && result.node.getAttribute('data-row') !== ${JSON.stringify(current)}`);
    current = (await active.attribute('data-row')) ?? '';
    visited.push(current);
  }
  assert.deepEqual(visited, expectedOrder);
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
});
