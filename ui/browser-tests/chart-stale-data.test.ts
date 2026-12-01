import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AddCoverageRequest,
  ChartEntryPayload,
  ChartSummaryPayload,
  InsurancePlanPayload,
  LabPayload,
  PeopleMatchPayload,
  SummaryLabCasePayload,
  SummaryPlanItemPayload,
} from '../src/lib/api/types.ts';
import { dollars } from '../src/lib/chart/banner.ts';
import { itemText } from '../src/lib/chart/planCard.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  bindChartTests,
  chartIdOf,
  commandIdsOf,
  delay,
  openChartAsClinician,
  openMarisolAsClinician,
  typeText,
  pageJson,
  postQuickLine,
  requestJson,
  signInClinician,
  waitForCommand,
} from './chart.ts';
import { pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-chart-stale-data', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindChartTests(page);

const PATIENT = 'Marisol Vega';
const COVERAGE_PATIENT = 'Perrin Kessler';
const DECLINE_PATIENT = 'Theo Lindqvist';
const SECONDARY_PATIENT = 'Priya Nandakumar';
const COVERAGE_BEGAN = '2020-01-01';
const DECLINE_TOOTH = '2';
const SECONDARY_TOOTH = '16';
const MENU_ROWS_PICKED_BY_ONE_DIGIT = 10;
const TOOTH = '28';
const NOT_ACCEPTABLE = 'That plan item cannot be accepted.';
const ESTIMATE_CHANGED =
  'The fee or estimate changed since it was shown, so nothing was recorded. Choose it again to see the current figures.';
const NO_LAB_CASE_OUT = 'No lab case is out.';
const LAB = 'Dental Arts';
const FAR_DUE = '2099-01-15';
const IMPRESSION_DAY = '2020-01-01';

async function liveSummary(): Promise<ChartSummaryPayload> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
  assert.equal(response.ok, true);
  return response.body as ChartSummaryPayload;
}

async function sendLabCommand(planItemId: string): Promise<Record<string, unknown>> {
  const labs = await pageJson(page, '/api/labs');
  assert.equal(labs.ok, true);
  const lab = (labs.body as LabPayload[]).find((entry) => entry.name === LAB);
  assert.ok(lab, `${LAB} is not in the lab directory`);
  const dentist = (await liveSummary()).identity.provider_of_record;
  assert.ok(dentist, 'the demo patient has no provider of record');
  return {
    command: 'send_lab_case',
    plan_item_ids: [planItemId],
    lab_id: lab.id,
    provider_id: dentist.id,
    material: 'Zirconia',
    impression_on: IMPRESSION_DAY,
    impression_method: 'impression',
    due_on: FAR_DUE,
  };
}

async function liveItems(): Promise<SummaryPlanItemPayload[]> {
  return (await liveSummary()).plan?.items ?? [];
}

function acceptable(items: SummaryPlanItemPayload[]): SummaryPlanItemPayload[] {
  return items.filter((item) => item.allowed_actions.includes('accept'));
}

async function acceptElsewhere(item: SummaryPlanItemPayload): Promise<void> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'accept_plan_item', plan_item_id: item.plan_item_id }],
    },
  });
  assert.equal(response.ok, true);
}

async function holdReload(): Promise<void> {
  await page.setFetchRules([{ method: 'GET', urlIncludes: '/entries', holdFirst: true, holdUntilReleased: true }]);
}

async function reloadIsHeld(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = (await page.fetchLog()).slice(cursor);
    if (log.some((entry) => entry.method === 'GET' && entry.url.includes('/entries') && !entry.done)) return;
    await delay(50);
  }
  throw new Error('the chart reload was not held');
}

async function recordWithHeldReload(line: string, preview: string, ids: string[]): Promise<void> {
  await holdReload();
  const cursor = await page.fetchCursor();
  ids.push(await postQuickLine(page, line, preview, []));
  await reloadIsHeld(cursor);
}

async function entriesOn(tooth: string): Promise<ChartEntryPayload[]> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/entries`);
  assert.equal(response.ok, true);
  return (response.body as ChartEntryPayload[]).filter((entry) => entry.tooth === tooth);
}

async function planOwn(...teeth: string[]): Promise<SummaryPlanItemPayload[]> {
  const planned: SummaryPlanItemPayload[] = [];
  for (const tooth of teeth) {
    const before = (await liveItems()).length;
    const cursor = await page.fetchCursor();
    await page.press('Space');
    await typeIntoFocused(page, page.getByTestId('quick-line'), `p ${tooth} x`);
    await page.press('Enter');
    await waitForCommand(page, cursor, (entry) => entry.ok);
    await expect(page.getByTestId('plan-item')).toHaveCount(before + 1);
    await expect(page.getByTestId('chart-toast')).toBeVisible();
    await page.press('Escape');
    await page.press('Escape');
    const item = (await liveItems()).find((candidate) => candidate.target === tooth);
    assert.ok(item, `the plan line for tooth ${tooth} was not recorded`);
    assert.equal(item.allowed_actions.includes('accept'), true, `the new item on tooth ${tooth} cannot be accepted`);
    planned.push(item);
  }
  return planned;
}

function allSentence(items: SummaryPlanItemPayload[]): string {
  assert.ok(items.length > 1, 'the all sentence needs more than one open item');
  const fee = items.reduce((sum, item) => sum + (item.fee_cents ?? 0), 0);
  const estimated = items.flatMap((item) => (item.estimate === null ? [] : [item.estimate.patient_cents]));
  const portion = estimated.length === 0 ? '' : `, patient ${dollars(estimated.reduce((sum, cents) => sum + cents, 0))}`;
  return `Accept ${items.length} items (${dollars(fee)}${portion}) for ${PATIENT}?`;
}

async function completeWithKeys(tooth: string): Promise<void> {
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), `d ${tooth}`);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toBeVisible();
  await page.press('Enter');
}

function acceptPosts(log: Awaited<ReturnType<Browser['fetchLog']>>) {
  return log.filter((entry) => entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('accept_plan_item'));
}

async function openAcceptAll(): Promise<void> {
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
}

function extraBatchRows(items: SummaryPlanItemPayload[]): number {
  const counts = new Map<number, number>();
  for (const item of items) counts.set(item.phase, (counts.get(item.phase) ?? 0) + 1);
  const phaseRows = counts.size >= 2 || [...counts.values()].some((count) => count >= 2) ? counts.size : 0;
  return phaseRows + (items.length > 1 ? 1 : 0);
}

test('the Accept menu opened while the chart redraw is held offers only the items still open and totals exactly those', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await planOwn('3', '6', '7');
  await holdReload();
  const cursor = await page.fetchCursor();
  await completeWithKeys('3');
  await waitForCommand(page, cursor, (entry) => entry.ok);
  await reloadIsHeld(cursor);
  const open = acceptable(await liveItems());
  assert.equal(open.some((item) => item.target === '3'), false);
  await openAcceptAll();
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveCount(open.length + extraBatchRows(open));
  await expect(page.getByTestId('menu-row-all')).toContainText(`All ${open.length} items`);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  assert.equal(await page.locator('[data-testid^="menu-row-"] .label').text(), allSentence(open));
  await page.press('Escape');
  await page.releaseHold();
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Complete planned extraction #3');
});

test('a stale list still offering an item completed since is shown, and the server refuses the whole batch with the completed sentence', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await planOwn('4', '8', '9');
  const staleOpen = acceptable(await liveItems());
  const stale = await liveSummary();
  await completeWithKeys('4');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Complete planned extraction #4');
  await expect(page.getByTestId('tooth-4')).toContainText('MISS');
  const decided = (await liveItems()).filter((item) => item.decision !== null).map((item) => item.plan_item_id);
  await page.setFetchRules([{ method: 'GET', urlIncludes: '/summary', respond: { status: 200, body: stale } }]);
  const cursor = await page.fetchCursor();
  await openAcceptAll();
  await expect(page.getByTestId('menu-row-all')).toContainText(`All ${staleOpen.length} items`);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  assert.equal(await page.locator('[data-testid^="menu-row-"] .label').text(), allSentence(staleOpen));
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText('That plan item is already completed.');
  const posts = acceptPosts((await page.fetchLog()).slice(cursor));
  assert.equal(posts.length, 1);
  assert.equal(requestJson<{ commands: unknown[] }>(posts[0]).commands.length, staleOpen.length);
  assert.equal(posts[0].status, 409);
  assert.equal((JSON.parse(posts[0].responseBody) as { error: string }).error, 'plan_item_already_completed');
  await page.setFetchRules([]);
  assert.deepEqual((await liveItems()).filter((item) => item.decision !== null).map((item) => item.plan_item_id), decided);
  await page.press('Escape');
  const fresh = acceptable(await liveItems());
  assert.equal(fresh.length, staleOpen.length - 1);
  await openAcceptAll();
  await expect(page.getByTestId('menu-row-all')).toContainText(`All ${fresh.length} items`);
  await page.press('Escape');
});

test('a plan item accepted elsewhere before the Accept menu opens is not offered', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const [target] = await planOwn('10', '11');
  await acceptElsewhere(target);
  await openAcceptAll();
  const offered = acceptable(await liveItems());
  assert.equal(offered.some((item) => item.plan_item_id === target.plan_item_id), false);
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveCount(offered.length + extraBatchRows(offered));
  await page.press('Escape');
});

test('accepting every item is refused whole when one was decided elsewhere after the sentence was shown, and the next batch is accepted as one request', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const [kept, decidedElsewhere, alsoKept] = await planOwn('12', '13', '14');
  const open = acceptable(await liveItems());
  const decisionsBefore = new Map((await liveItems()).map((item) => [item.plan_item_id, item.decision?.decision ?? null]));
  await openAcceptAll();
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  assert.equal(await page.locator('[data-testid^="menu-row-"] .label').text(), allSentence(open));
  await acceptElsewhere(decidedElsewhere);
  const afterElsewhere = await page.fetchCursor();
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText(NOT_ACCEPTABLE);
  const refused = acceptPosts((await page.fetchLog()).slice(afterElsewhere));
  assert.equal(refused.length, 1);
  assert.deepEqual(
    requestJson<{ commands: Array<{ plan_item_id: string }> }>(refused[0]).commands.map((command) => command.plan_item_id),
    open.map((item) => item.plan_item_id),
  );
  assert.equal(refused[0].ok, false);
  const left = await liveItems();
  assert.deepEqual(
    left.map((item) => [item.plan_item_id, item.decision?.decision ?? null]),
    left.map((item) => [item.plan_item_id, item.plan_item_id === decidedElsewhere.plan_item_id ? 'accepted' : decisionsBefore.get(item.plan_item_id) ?? null]),
  );
  await expect(page.getByTestId('plan-item').nth(left.findIndex((item) => item.plan_item_id === kept.plan_item_id))).toHaveAttribute('data-state', 'planned');
  await expect(page.getByTestId('plan-item').nth(left.findIndex((item) => item.plan_item_id === decidedElsewhere.plan_item_id))).toHaveAttribute('data-state', 'accepted');
  const remaining = acceptable(left);
  assert.equal(remaining.some((item) => item.plan_item_id === alsoKept.plan_item_id), true);
  const retry = await page.fetchCursor();
  await openAcceptAll();
  await expect(page.getByTestId('menu-row-all')).toContainText(`All ${remaining.length} items`);
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  assert.equal(await page.locator('[data-testid^="menu-row-"] .label').text(), allSentence(remaining));
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText(`Accepted ${remaining.length} items for ${PATIENT}`);
  const batches = acceptPosts((await page.fetchLog()).slice(retry));
  assert.equal(batches.length, 1);
  assert.equal(batches[0].ok, true);
  assert.deepEqual(
    requestJson<{ commands: Array<{ command: string; plan_item_id: string }> }>(batches[0]).commands.map((command) => [command.command, command.plan_item_id]),
    remaining.map((item) => ['accept_plan_item', item.plan_item_id]),
  );
  assert.deepEqual(acceptable(await liveItems()), []);
});

test('an item declined elsewhere after the sentence was shown is accepted, because a declined item can still be accepted', async () => {
  await openMarisolAsClinician(page);
  const [planned] = await planOwn('5');
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  const rows = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  const position = rows.findIndex((text) => text.startsWith('#5 '));
  assert.notEqual(position, -1, `tooth 5 is not offered: ${rows.join(' | ')}`);
  await page.press(String(position + 1));
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  const sentence = await page.locator('[data-testid^="menu-row-"] .label').text();
  assert.match(sentence, /^Accept #5 .* for Marisol Vega\?$/);
  const declined = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'decline_plan_item', plan_item_id: planned.plan_item_id }],
    },
  });
  assert.equal(declined.ok, true);
  assert.equal((await liveItems()).find((item) => item.target === '5')?.decision?.decision, 'declined');
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Accepted #5 ');
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  assert.equal((await liveItems()).find((item) => item.target === '5')?.decision?.decision, 'accepted');
});

test('the Recorded toast appears only once the new entry is drawn', async (ids) => {
  await openMarisolAsClinician(page);
  await postQuickLine(page, 'e 28 mo amalgam', 'Existing amalgam restoration MO #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Existing amalgam restoration MO #28');
  await page.evaluate(() => {
    const seen: { drawnWhenToastAppeared: string | null } = { drawnWhenToastAppeared: null };
    Object.assign(window, { __toastSeen: seen });
    const watcher = new MutationObserver(() => {
      if (seen.drawnWhenToastAppeared !== null) return;
      const toast = document.querySelector('[data-testid="chart-toast"]');
      if (toast === null || !(toast.textContent ?? '').includes('Caries O #28')) return;
      seen.drawnWhenToastAppeared = document.querySelector('[data-testid="surface-28-O"]')?.getAttribute('data-kind') ?? '';
    });
    watcher.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true });
  });
  await holdReload();
  const cursor = await page.fetchCursor();
  await postQuickLine(page, 'c 28 o caries', 'Caries O #28', ids);
  await reloadIsHeld(cursor);
  await expect(page.getByTestId('chart-toast')).not.toContainText('Caries O #28');
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  await page.releaseHold();
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Caries O #28');
  const seen = (await page.evaluate(() => (window as unknown as { __toastSeen: { drawnWhenToastAppeared: string | null } }).__toastSeen)) as {
    drawnWhenToastAppeared: string | null;
  };
  assert.equal(seen.drawnWhenToastAppeared, 'caries');
}, true);

test('an entry menu opened before the chart redraws is closed when it lands and reopening shows the current entries', async (ids) => {
  await openMarisolAsClinician(page);
  await postQuickLine(page, 'e 28 mo amalgam', 'Existing amalgam restoration MO #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  await recordWithHeldReload('c 28 o caries', 'Caries O #28', ids);
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('surface-28-O').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu.locator('[data-testid="context-row"]')).toHaveCount(2);
  await expect(menu.locator('[data-row="undo"]')).toHaveCount(1);
  await page.releaseHold();
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
  await expect(menu).toHaveCount(0);
  await page.getByTestId('surface-28-O').click({ button: 'right' });
  await expect(page.getByTestId('tooth-card')).toHaveAttribute('data-tooth', TOOTH);
  await expect(page.getByTestId('tooth-card-row')).toHaveCount(2);
  await expect(menu).toHaveCount(0);
}, true);

test('a tooth menu opened before the chart redraws is closed when it lands', async (ids) => {
  await openMarisolAsClinician(page);
  await recordWithHeldReload('m 30', 'Missing #30', ids);
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('tooth-number-30').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu.locator('[data-row="record.missing"]')).toHaveCount(1);
  await page.releaseHold();
  await expect(page.getByTestId('tooth-30')).toContainText('MISS');
  await expect(menu).toHaveCount(0);
}, true);

test('Undo from an entry menu undoes the entry the menu was opened for even when the selection has moved to another entry', async (ids) => {
  await openMarisolAsClinician(page);
  const named = await postQuickLine(page, 'e 28 mo amalgam', 'Existing amalgam restoration MO #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  const other = await postQuickLine(page, 'm 30', 'Missing #30', ids);
  await expect(page.getByTestId('tooth-30')).toContainText('MISS');
  assert.notEqual(named, other);
  await page.getByTestId('surface-28-O').click({ button: 'right' });
  const menu = page.getByTestId('chart-context-menu');
  await expect(menu.locator('[data-row="undo"]')).toBeVisible();
  await page.evaluate(() => {
    document.querySelector('[data-testid="glyph-30-missing"]')?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  });
  await expect(page.getByTestId('chart')).toHaveAttribute('data-entry', /.+/);
  const cursor = await page.fetchCursor();
  await menu.locator('[data-row="undo"]').click();
  const undo = await waitForCommand(page, cursor, (entry) => entry.ok && entry.requestBody.includes('"undo"'));
  assert.deepEqual(
    requestJson<{ commands: Array<{ undone_command_id: string }> }>(undo).commands.map((command) => command.undone_command_id),
    [named],
  );
  assert.equal(commandIdsOf(undo).length >= 1, true);
  await expect(page.getByTestId('surface-28-O')).toHaveCount(0);
  await expect(page.getByTestId('tooth-30')).toContainText('MISS');
  assert.equal((await entriesOn(TOOTH)).filter((entry) => entry.status !== 'undone').length, 0);
}, true);

test('the tooth card stays open when the chart redraws and shows the new rows', async (ids) => {
  await openMarisolAsClinician(page);
  await postQuickLine(page, 'e 28 mo amalgam', 'Existing amalgam restoration MO #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'restoration');
  await postQuickLine(page, 'c 28 o caries', 'Caries O #28', ids);
  await expect(page.getByTestId('surface-28-O')).toHaveAttribute('data-kind', 'caries');
  await recordWithHeldReload('c 28 b caries', 'Caries B #28', ids);
  await page.getByTestId('tooth-number-28').click();
  const card = page.getByTestId('tooth-card');
  await expect(card).toHaveAttribute('data-tooth', TOOTH);
  await expect(page.getByTestId('tooth-card-row')).toHaveCount(2);
  await page.releaseHold();
  await expect(page.getByTestId('surface-28-B')).toHaveAttribute('data-kind', 'caries');
  await expect(card).toHaveAttribute('data-tooth', TOOTH);
  await expect(page.getByTestId('tooth-card-row')).toHaveCount(3);
}, true);

test('a plan menu that is open when the chart redraws is closed and nothing is posted', async (ids) => {
  await openMarisolAsClinician(page);
  await recordWithHeldReload('m 30', 'Missing #30', ids);
  const posts = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to decline');
  await page.releaseHold();
  await expect(page.getByTestId('tooth-30')).toContainText('MISS');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  assert.deepEqual(
    (await page.fetchLog()).slice(posts).filter((entry) => entry.method === 'POST' && entry.requestBody.includes('_plan_item')),
    [],
  );
}, true);

test('a perio context menu opened before the chart redraws is closed when it lands and reopening shows the current readings', async (ids) => {
  await signInClinician(page);
  await openChartAsClinician(page, 'Owen Mbeki');
  await page.getByTestId('perio-tab').click();
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  const first = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), '9 mb 6');
  await page.press('Enter');
  const posted = await waitForCommand(page, first, (entry) => entry.ok);
  ids.push(...commandIdsOf(posted));
  await expect(page.getByTestId('perio-site-9-MB')).toHaveAttribute('data-depth', '6');
  await holdReload();
  const second = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), '9 db 5');
  await page.press('Enter');
  ids.push(...commandIdsOf(await waitForCommand(page, second, (entry) => entry.ok)));
  await reloadIsHeld(second);
  const menu = page.getByTestId('chart-context-menu');
  await page.getByTestId('perio-site-9-MB').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu.locator('[data-row="undo"]')).toHaveCount(1);
  await page.releaseHold();
  await expect(page.getByTestId('perio-site-9-DB')).toHaveAttribute('data-depth', '5');
  await expect(menu).toHaveCount(0);
  await page.getByTestId('perio-site-9-DB').click({ button: 'right' });
  await expect(menu).toBeVisible();
  await expect(menu.locator('[data-row="undo"]')).toHaveCount(1);
  await page.press('Escape');
}, true);

test('the root menu opened while the chart redraws stays open because it was not built from chart data', async (ids) => {
  await openMarisolAsClinician(page);
  await recordWithHeldReload('m 31', 'Missing #31', ids);
  await pressSequence(page, ['Control+k']);
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.releaseHold();
  await expect(page.getByTestId('tooth-31')).toContainText('MISS');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await page.press('Escape');
}, true);

test('a lab menu that is open when the chart redraws is closed', async (ids) => {
  await openMarisolAsClinician(page);
  const item = (await liveItems()).find((candidate) => candidate.target === '22');
  assert.ok(item);
  const sent = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [await sendLabCommand(item.plan_item_id)],
    },
  });
  assert.equal(sent.ok, true);
  const caseOut = (await liveSummary()).lab_cases.find((entry) => entry.items.some((caseItem) => caseItem.item_text.startsWith('#22 ')) && entry.stage === 'sent');
  assert.ok(caseOut);
  try {
    await recordWithHeldReload('m 29', 'Missing #29', ids);
    await pressSequence(page, ['Control+k', 'r', 'k', 'r']);
    await expect(page.getByTestId('menu-title')).toHaveText('Received');
    await page.releaseHold();
    await expect(page.getByTestId('tooth-29')).toContainText('MISS');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.equal((await liveSummary()).lab_cases.find((entry) => entry.id === caseOut.id)?.stage, 'sent');
  } finally {
    await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'receive_lab_case', lab_case_id: caseOut.id }],
      },
    });
  }
}, true);

test('a lab case sent elsewhere after the chart loaded is offered to receive, and the confirm names it', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const items = (await liveItems()).filter((item) => item.completed_on === null);
  const item = items.find((candidate) => candidate.target === '21');
  assert.ok(item);
  const sent = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [await sendLabCommand(item.plan_item_id)],
    },
  });
  assert.equal(sent.ok, true);
  let caseOut: SummaryLabCasePayload | undefined;
  try {
    caseOut = (await liveSummary()).lab_cases.find((entry) => entry.items.some((caseItem) => caseItem.item_text.startsWith('#21 ')) && entry.stage === 'sent');
    assert.ok(caseOut);
    await pressSequence(page, ['Control+k', 'r', 'k', 'r']);
    await confirmWithY(page, 'Received', `Mark #21 ${item.code} ${item.label} from ${LAB} received for ${PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Received #21 ${item.code} ${item.label} from ${LAB} for ${PATIENT}`);
    assert.equal((await liveSummary()).lab_cases.find((entry) => entry.id === caseOut?.id)?.stage, 'received');
  } finally {
    if (caseOut !== undefined) {
      await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'receive_lab_case', lab_case_id: caseOut.id }],
        },
      });
    }
  }
});

test('with no lab case out on a fresh read the receive flow says so and posts nothing', async () => {
  await signInClinician(page);
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const out = (await liveSummary()).lab_cases.filter((entry) => entry.allowed_actions.includes('receive'));
  assert.equal(out.length, 0);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'k', 'r']);
  await expect(page.getByTestId('chart-status')).toHaveText(NO_LAB_CASE_OUT);
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
  assert.deepEqual(posted, []);
});

test('a failed read when the Accept menu starts shows a message and posts nothing', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.setFetchRules([
    {
      method: 'GET',
      urlIncludes: '/summary',
      respond: { status: 500, body: { error: 'summary_unavailable', message: 'The plan could not be read.' } },
    },
  ]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('chart-status')).toHaveText('The plan could not be read.');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
  assert.deepEqual(posted, []);
});

async function frontDeskJson<T>(path: string, init?: { method?: string; body?: unknown }): Promise<T> {
  const session = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user_id: DEMO_USERS.frontDesk }),
  });
  assert.equal(session.ok, true);
  const cookie = session.headers.getSetCookie()[0]?.split(';')[0];
  assert.ok(cookie);
  const response = await page.request(path, {
    method: init?.method ?? 'GET',
    headers: { cookie, 'content-type': 'application/json' },
    body: init?.body === undefined ? undefined : JSON.stringify(init.body),
  });
  assert.equal(response.ok, true, `${path} returned ${response.status}`);
  return (await response.json()) as T;
}

async function addCoverage(
  patientName: string,
  carrier: string,
  planName: string,
  ordinal: 'primary' | 'secondary',
  effectiveFrom: string,
): Promise<void> {
  const people = await frontDeskJson<PeopleMatchPayload[]>(`/api/people?q=${encodeURIComponent(patientName)}`);
  const patient = people.find((person) => person.display_name.startsWith(patientName));
  assert.ok(patient);
  const plans = await frontDeskJson<InsurancePlanPayload[]>('/api/insurance-plans');
  const plan = plans.find((entry) => entry.carrier_name === carrier && entry.name === planName);
  assert.ok(plan, `no ${carrier} ${planName} plan in the demo`);
  const coverage: AddCoverageRequest = {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plan.insurance_plan_id,
    subscriber_person_id: patient.person_id,
    subscriber_relationship: 'self',
    ordinal,
    effective_from: effectiveFrom,
  };
  await frontDeskJson(`/api/patients/${patient.patient_id}/coverage`, { method: 'POST', body: coverage });
}

async function setPrimaryCoverage(carrier: string, planName: string, effectiveFrom: string, patientName = COVERAGE_PATIENT): Promise<void> {
  await addCoverage(patientName, carrier, planName, 'primary', effectiveFrom);
}

async function setSecondaryCoverage(patientName: string, carrier: string, planName: string, effectiveFrom: string): Promise<void> {
  await addCoverage(patientName, carrier, planName, 'secondary', effectiveFrom);
}

async function chooseToAccept(tooth: string): Promise<string> {
  await openAcceptAll();
  const rows = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  const position = rows.findIndex((text) => text.startsWith(`#${tooth} `));
  assert.notEqual(position, -1, `tooth ${tooth} is not offered: ${rows.join(' | ')}`);
  assert.ok(
    rows.length < MENU_ROWS_PICKED_BY_ONE_DIGIT,
    `${rows.length} rows are offered, and a row is picked by one digit, so the menu must stay under ${MENU_ROWS_PICKED_BY_ONE_DIGIT} rows`,
  );
  await page.press(String(position + 1));
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  return page.locator('[data-testid^="menu-row-"] .label').text();
}

async function chooseToDecline(tooth: string): Promise<string> {
  await pressSequence(page, ['Control+k', 'r', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to decline');
  const rows = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  const position = rows.findIndex((text) => text.startsWith(`#${tooth} `));
  assert.notEqual(position, -1, `tooth ${tooth} is not offered: ${rows.join(' | ')}`);
  assert.ok(
    rows.length < MENU_ROWS_PICKED_BY_ONE_DIGIT,
    `${rows.length} rows are offered, and a row is picked by one digit, so the menu must stay under ${MENU_ROWS_PICKED_BY_ONE_DIGIT} rows`,
  );
  await page.press(String(position + 1));
  await answer(page, 'Reason', '');
  await answer(page, 'Follow up', '');
  await expect(page.getByTestId('menu-title')).toHaveText('Decline');
  return page.locator('[data-testid^="menu-row-"] .label').text();
}

function shownMoney(item: SummaryPlanItemPayload): { feeCents: number; patientCents: number } {
  if (item.fee_cents === null || item.estimate === null) {
    throw new Error(`tooth ${item.target} is missing a fee or a patient portion`);
  }
  const feeCents = item.fee_cents;
  const patientCents = item.estimate.patient_cents;
  assert.equal(item.estimate_basis?.kind, 'estimate');
  assert.notEqual(feeCents, 0);
  assert.notEqual(patientCents, 0);
  assert.notEqual(feeCents, patientCents);
  return { feeCents, patientCents };
}

function decisionCommand(entry: Awaited<ReturnType<Browser['fetchLog']>>[number]): Record<string, unknown> {
  const body = requestJson<{ commands: Array<Record<string, unknown>> }>(entry);
  assert.equal(body.commands.length, 1);
  return body.commands[0] ?? {};
}

test('accepting an item whose patient portion changed since the sentence was shown is refused, redrawn with the new figures, and accepted once chosen again', async () => {
  await signInClinician(page);
  const today = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(today);
  await openChartAsClinician(page, COVERAGE_PATIENT);
  await setPrimaryCoverage('Cigna', 'PPO', COVERAGE_BEGAN);
  await page.startKeyboardOnly();
  await planOwn('15');
  const before = (await liveItems()).find((item) => item.target === '15');
  assert.ok(before);
  assert.notEqual(before.estimate, null);
  assert.notEqual(before.fee_cents, null);
  const shown = await chooseToAccept('15');
  assert.ok(before.estimate);
  assert.match(shown, new RegExp(`^Accept #15 .*\\(\\${dollars(before.fee_cents ?? 0)}, patient \\${dollars(before.estimate.patient_cents)}\\) for ${COVERAGE_PATIENT}\\?$`));
  await setPrimaryCoverage('Delta', 'HMO', today);
  const after = (await liveItems()).find((item) => item.target === '15');
  assert.ok(after);
  assert.equal(after.estimate, null);
  assert.equal(after.fee_cents, before.fee_cents);
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText(ESTIMATE_CHANGED);
  assert.equal((await liveItems()).find((item) => item.target === '15')?.decision, null);
  const index = (await liveItems()).findIndex((item) => item.target === '15');
  await expect(page.getByTestId('plan-item').nth(index)).toContainText(`${itemText(after)} · patient unknown`);
  await expect(page.getByTestId('plan-item').nth(index)).toHaveAttribute('data-state', 'planned');
  const current = await chooseToAccept('15');
  assert.equal(current.includes('patient'), false);
  assert.match(current, new RegExp(`^Accept #15 .*\\(\\${dollars(before.fee_cents ?? 0)}\\) for ${COVERAGE_PATIENT}\\?$`));
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Accepted #15 ');
  assert.equal((await liveItems()).find((item) => item.target === '15')?.decision?.decision, 'accepted');
});

const RELOAD_FAILED_SENTENCE =
  'The chart could not be read again, so what it shows may be out of date. Reopen the chart to read it again.';

const PLAN_NOT_AVAILABLE_TEXT = 'Plan, fees and acceptance are not available yet.';

async function waitForSummaryRead(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = (await page.fetchLog()).slice(cursor);
    if (log.some((entry) => entry.method === 'GET' && entry.url.includes('/summary') && entry.done)) return;
    await delay(50);
  }
  throw new Error('the summary re-read did not settle');
}

async function waitForEntriesRead(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const log = (await page.fetchLog()).slice(cursor);
    if (log.some((entry) => entry.method === 'GET' && entry.url.includes('/entries') && entry.done)) return;
    await delay(50);
  }
  throw new Error('the chart reload did not settle');
}

function referPosts(log: Awaited<ReturnType<Browser['fetchLog']>>) {
  return log.filter(
    (entry) => entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('set_plan_item_referred'),
  );
}

test('a plan item whose summary re-read answers 500 shows its notice alone and marks the plan card unavailable', async () => {
  await openChartAsClinician(page, COVERAGE_PATIENT);
  await page.startKeyboardOnly();
  const [planned] = await planOwn('18');
  await chooseToAccept('18');
  await page.evalScript('globalThis.__pkPlanBefore500 = true');
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/summary', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('y');
    await waitForSummaryRead(cursor);
    await expect(page.getByTestId('chart-toast')).toHaveText(
      `Recorded: Accepted #18 ${planned.code} ${planned.label} for ${COVERAGE_PATIENT}`,
    );
    await expect(page.getByTestId('plan-empty')).toHaveText(PLAN_NOT_AVAILABLE_TEXT);
    await expect(page.getByTestId('plan-item')).toHaveCount(0);
    await expect(page.getByTestId('chart')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkPlanBefore500 === true')).result, true);
    assert.equal(acceptPosts((await page.fetchLog()).slice(cursor)).length, 1);
    assert.deepEqual((await page.run(['errors'])).errors ?? [], []);
    await page.setFetchRules([]);
    assert.equal((await liveItems()).find((item) => item.plan_item_id === planned.plan_item_id)?.decision?.decision, 'accepted');
  } finally {
    await page.setFetchRules([]);
  }
});

test('a plan item whose summary re-read fails keeps its notice and says the chart is out of date (401)', async () => {
  await openChartAsClinician(page, COVERAGE_PATIENT);
  await page.startKeyboardOnly();
  const [planned] = await planOwn('19');
  const shownCount = await page.getByTestId('plan-item').count();
  await chooseToAccept('19');
  await page.evalScript('globalThis.__pkPlanBefore401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/summary', respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('y');
    await waitForSummaryRead(cursor);
    await expect(page.getByTestId('chart-toast')).toHaveText(
      `Recorded: Accepted #19 ${planned.code} ${planned.label} for ${COVERAGE_PATIENT}. ${RELOAD_FAILED_SENTENCE}`,
    );
    await expect(page.getByTestId('plan-item')).toHaveCount(shownCount);
    await expect(page.getByTestId('chart')).toBeVisible();
    await expect(demoRole(page, 'Dentist')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkPlanBefore401 === true')).result, true);
    assert.equal(acceptPosts((await page.fetchLog()).slice(cursor)).length, 1);
    assert.deepEqual((await page.run(['errors'])).errors ?? [], []);
    await page.setFetchRules([]);
    assert.equal((await liveItems()).find((item) => item.plan_item_id === planned.plan_item_id)?.decision?.decision, 'accepted');
  } finally {
    await page.setFetchRules([]);
  }
});

test('a referred plan item whose summary re-read succeeds and chart reload answers 500 keeps its notice and says the chart is out of date', async () => {
  await openChartAsClinician(page, COVERAGE_PATIENT);
  await page.startKeyboardOnly();
  const [planned] = await planOwn('20');
  assert.equal(planned.allowed_actions.includes('refer'), true);
  await pressSequence(page, ['Control+k', 'r', 'j']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to refer');
  const rows = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  const position = rows.findIndex((text) => text.startsWith('#20 '));
  assert.notEqual(position, -1, `tooth 20 is not offered: ${rows.join(' | ')}`);
  assert.ok(
    rows.length < MENU_ROWS_PICKED_BY_ONE_DIGIT,
    `${rows.length} rows are offered, and a row is picked by one digit, so the menu must stay under ${MENU_ROWS_PICKED_BY_ONE_DIGIT} rows`,
  );
  await page.press(String(position + 1));
  await expect(page.getByTestId('menu-title')).toHaveText('Refer');
  await page.evalScript('globalThis.__pkReferReload500 = true');
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/entries', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('y');
    await waitForSummaryRead(cursor);
    await waitForEntriesRead(cursor);
    await expect(page.getByTestId('chart-toast')).toHaveText(
      `Recorded: Marked #20 ${planned.code} ${planned.label} referred for ${COVERAGE_PATIENT}. ${RELOAD_FAILED_SENTENCE}`,
    );
    await expect(page.getByTestId('chart')).toBeVisible();
    await expect(demoRole(page, 'Dentist')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkReferReload500 === true')).result, true);
    const settled = (await page.fetchLog()).slice(cursor);
    assert.equal(referPosts(settled).length, 1);
    assert.equal(
      settled.some((entry) => entry.method === 'GET' && entry.url.includes('/summary') && entry.done && entry.ok),
      true,
    );
    assert.equal(
      settled.some((entry) => entry.method === 'GET' && entry.url.includes('/entries') && entry.done && entry.status === 500),
      true,
    );
    assert.deepEqual((await page.run(['errors'])).errors ?? [], []);
    await page.setFetchRules([]);
    assert.equal(
      (await liveItems()).find((item) => item.plan_item_id === planned.plan_item_id)?.allowed_actions.includes('unrefer'),
      true,
    );
  } finally {
    await page.setFetchRules([]);
  }
});

test('a refused plan item whose summary re-read answers 401 signs out', async () => {
  await openChartAsClinician(page, COVERAGE_PATIENT);
  await page.startKeyboardOnly();
  const [planned] = await planOwn('21');
  await chooseToAccept('21');
  await acceptElsewhere(planned);
  await page.evalScript('globalThis.__pkPlanRefused401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/summary', holdFirst: true, holdUntilReleased: true, respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('y');
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const slice = (await page.fetchLog()).slice(cursor);
      const posts = acceptPosts(slice).filter((entry) => entry.done);
      const summaryStarted = slice.some((entry) => entry.method === 'GET' && entry.url.includes('/summary'));
      if (posts.length >= 1 && summaryStarted) break;
      await delay(50);
    }
    const posts = acceptPosts((await page.fetchLog()).slice(cursor));
    assert.equal(posts.length, 1);
    assert.equal(posts[0].status, 409);
    await page.releaseHold();
    await expect(demoRole(page, 'Dentist')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkPlanRefused401 === true')).result, false);
  } finally {
    await page.releaseHold().catch(() => undefined);
    await page.setFetchRules([]);
  }
});

test('declining an item whose patient portion changed since the sentence was shown is refused and no decline is recorded, and choosing it again records the decline', async () => {
  await signInClinician(page);
  const today = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(today);
  await openChartAsClinician(page, DECLINE_PATIENT);
  await expect(page.getByTestId('chart-patient')).toHaveText(DECLINE_PATIENT);
  await setPrimaryCoverage('Cigna', 'PPO', COVERAGE_BEGAN, DECLINE_PATIENT);
  await page.startKeyboardOnly();
  await planOwn(DECLINE_TOOTH);
  const before = (await liveItems()).find((item) => item.target === DECLINE_TOOTH);
  assert.ok(before);
  const shownMoneyBefore = shownMoney(before);
  const shown = await chooseToDecline(DECLINE_TOOTH);
  assert.equal(
    shown,
    `Decline #${DECLINE_TOOTH} ${before.code} ${before.label} (${dollars(shownMoneyBefore.feeCents)}, patient ${dollars(shownMoneyBefore.patientCents)}) for ${DECLINE_PATIENT}?`,
  );
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await setPrimaryCoverage('Delta', 'HMO', today, DECLINE_PATIENT);
  const changed = (await liveItems()).find((item) => item.target === DECLINE_TOOTH);
  assert.ok(changed);
  assert.equal(changed.fee_cents, shownMoneyBefore.feeCents);
  assert.equal(changed.estimate, null);
  const cursor = await page.fetchCursor();
  await page.press('y');
  const refused = await waitForCommand(page, cursor, (entry) => entry.requestBody.includes('decline_plan_item'));
  assert.equal(refused.status, 409);
  assert.equal(refused.ok, false);
  const refusedCommand = decisionCommand(refused);
  assert.equal(refusedCommand.command, 'decline_plan_item');
  assert.equal(refusedCommand.plan_item_id, before.plan_item_id);
  assert.equal(refusedCommand.expected_fee_cents, shownMoneyBefore.feeCents);
  assert.equal(refusedCommand.expected_patient_cents, shownMoneyBefore.patientCents);
  await expect(page.getByTestId('chart-status')).toHaveText(ESTIMATE_CHANGED);
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  assert.equal((await liveItems()).find((item) => item.target === DECLINE_TOOTH)?.decision, null);
  const currentItem = (await liveItems()).find((item) => item.target === DECLINE_TOOTH);
  assert.ok(currentItem);
  assert.equal(currentItem.fee_cents, shownMoneyBefore.feeCents);
  assert.equal(currentItem.estimate, null);
  const current = await chooseToDecline(DECLINE_TOOTH);
  assert.equal(
    current,
    `Decline #${DECLINE_TOOTH} ${currentItem.code} ${currentItem.label} (${dollars(shownMoneyBefore.feeCents)}) for ${DECLINE_PATIENT}?`,
  );
  assert.equal(current.includes('patient'), false);
  assert.notEqual(current, shown);
  const retry = await page.fetchCursor();
  await page.press('y');
  const recorded = await waitForCommand(page, retry, (entry) => entry.ok && entry.requestBody.includes('decline_plan_item'));
  const recordedCommand = decisionCommand(recorded);
  assert.equal(recordedCommand.command, 'decline_plan_item');
  assert.equal(recordedCommand.plan_item_id, before.plan_item_id);
  assert.equal(recordedCommand.expected_fee_cents, shownMoneyBefore.feeCents);
  assert.equal('expected_patient_cents' in recordedCommand, false);
  await expect(page.getByTestId('chart-toast')).toHaveText(
    `Recorded: Declined #${DECLINE_TOOTH} ${currentItem.code} ${currentItem.label} for ${DECLINE_PATIENT}`,
  );
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  assert.equal((await liveItems()).find((item) => item.target === DECLINE_TOOTH)?.decision?.decision, 'declined');
});

test('a decision sent with the figures the plan shows is accepted when the chart has a secondary coverage', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, SECONDARY_PATIENT);
  await expect(page.getByTestId('chart-patient')).toHaveText(SECONDARY_PATIENT);
  await setPrimaryCoverage('Cigna', 'PPO', COVERAGE_BEGAN, SECONDARY_PATIENT);
  const plans = await frontDeskJson<InsurancePlanPayload[]>('/api/insurance-plans');
  const primary = plans.find((entry) => entry.carrier_name === 'Cigna' && entry.name === 'PPO');
  assert.ok(primary);
  const secondary = plans.find((entry) => entry.insurance_plan_id !== primary.insurance_plan_id);
  assert.ok(secondary);
  assert.equal(plans.filter((entry) => entry.insurance_plan_id === primary.insurance_plan_id).length, 1);
  await setSecondaryCoverage(SECONDARY_PATIENT, secondary.carrier_name, secondary.name, COVERAGE_BEGAN);
  await page.startKeyboardOnly();
  await planOwn(SECONDARY_TOOTH);
  const before = (await liveItems()).find((item) => item.target === SECONDARY_TOOTH);
  assert.ok(before);
  const money = shownMoney(before);
  const coverage = (await liveSummary()).coverage.map((row) => [row.ordinal, row.carrier, row.plan_name]);
  assert.deepEqual(
    [...coverage].sort(),
    [
      ['primary', 'Cigna', 'PPO'],
      ['secondary', secondary.carrier_name, secondary.name],
    ].sort(),
  );
  const cursor = await page.fetchCursor();
  const shown = await chooseToAccept(SECONDARY_TOOTH);
  assert.equal(
    shown,
    `Accept #${SECONDARY_TOOTH} ${before.code} ${before.label} (${dollars(money.feeCents)}, patient ${dollars(money.patientCents)}) for ${SECONDARY_PATIENT}?`,
  );
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await page.press('y');
  const posted = await waitForCommand(page, cursor, (entry) => entry.requestBody.includes('accept_plan_item'));
  const command = decisionCommand(posted);
  assert.equal(command.command, 'accept_plan_item');
  assert.equal(command.plan_item_id, before.plan_item_id);
  assert.equal(command.expected_fee_cents, money.feeCents);
  assert.equal(command.expected_patient_cents, money.patientCents);
  assert.equal(posted.ok, true);
  await expect(page.getByTestId('chart-toast')).toHaveText(
    `Recorded: Accepted #${SECONDARY_TOOTH} ${before.code} ${before.label} for ${SECONDARY_PATIENT}`,
  );
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  assert.equal((await liveItems()).find((item) => item.target === SECONDARY_TOOTH)?.decision?.decision, 'accepted');
});
