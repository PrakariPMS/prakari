import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload, PerioExamSummaryPayload, PerioSiteReadingPayload } from '../src/lib/api/types.ts';
import type { FetchEntry } from './browser.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { demoRole } from './demo-users.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  commandIdsOf,
  commandPostsSince,
  delay,
  officeLocal,
  openChartAsClinician,
  pageJson,
  reloadIntoPerio,
  requestJson,
  settleAndUndo,
  signInClinician,
  waitForCommands,
} from './chart.ts';
import { longDate, shortDate } from '../src/lib/time.ts';
import { confirmWithY } from './notes.ts';
import type { Picture } from './png.ts';
import { decodePng } from './png.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-perio-unsaved', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Marisol Vega';
const KEEP_PROBING_MANY = 'Keep probing to send them again, or Ctrl+Space r u. Leaving this chart loses them.';
const KEEP_PROBING_ONE = 'Keep probing to send it again, or Ctrl+Space r u. Leaving this chart loses it.';
const SIGNED_OUT_TWO = 'Signed out. 2 readings are not saved and stay on the grid: note them, then Ctrl+Space r u to sign in again.';
const FINISHED_SENTENCE = 'This exam is finished. Revise it with a reason.';

let chartId = '';

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function exams(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function markEveryExamInError(): Promise<void> {
  for (const row of await exams()) {
    if (row.status === 'entered_in_error') continue;
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' }],
      },
    });
    assert.equal(response.ok, true, JSON.stringify(response.body));
  }
}

async function postCommand(command: Record<string, unknown>): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function clearRules(): Promise<void> {
  await page.setFetchRules([]);
}

async function sites(): Promise<PerioSiteReadingPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  return ((response.body as PerioExamPayload | null)?.sites ?? []);
}

async function depths(): Promise<Array<[number, string, number | null]>> {
  return (await sites()).map((reading): [number, string, number | null] => [reading.tooth, reading.site, reading.depth_mm]).sort();
}

async function ensureNoSavedExams(): Promise<void> {
  await markEveryExamInError();
  assert.deepEqual(
    (await exams()).filter((row) => row.status !== 'entered_in_error'),
    [],
  );
  assert.deepEqual(await depths(), []);
}

async function openPerio(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
  await ensureNoSavedExams();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [clearRules, markEveryExamInError]));
}

function testUndoing(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [clearRules, () => settleAndUndo(page, []), markEveryExamInError]));
}

async function onCell(): Promise<boolean> {
  return page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid?.startsWith('perio-site-') ?? false);
}

async function leaveGrid(): Promise<void> {
  await page.press('Escape');
  await expect(page.locator('[data-testid^="perio-site-"]:focus')).toHaveCount(0);
}

async function openQuickLine(): Promise<void> {
  await untilRequestsSettle(page);
  if (await onCell()) await leaveGrid();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
}

async function startAt(tooth: number, site: string): Promise<void> {
  await openQuickLine();
  await typeIntoFocused(page, page.getByTestId('quick-line'), `${tooth} ${site.toLowerCase()}`);
  await page.press('Enter');
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

async function unloadPrevented(): Promise<boolean> {
  return page.evaluate(() => {
    const event = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  });
}

async function expectUnloadPrevented(expected: boolean): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while ((await unloadPrevented()) !== expected && Date.now() < deadline) await delay(50);
  assert.equal(await unloadPrevented(), expected);
}

function postedDepths(post: FetchEntry): Array<number | null> {
  const body = requestJson<{ commands: Array<{ input: { entries: Array<{ depth_mm: number | null }> } }> }>(post);
  return body.commands.flatMap((command) => command.input.entries.map((entry) => entry.depth_mm));
}

function keyOf(post: FetchEntry): string {
  return requestJson<{ idempotency_key: string }>(post).idempotency_key;
}

const NETWORK_DOWN = [{ method: 'POST', urlIncludes: '/commands', failRequest: true, skipBodyIncludes: '"undo"' }];

test('a reading whose answer was lost is held and sent again with the same key and body, and the server stores it once', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', dropFirstResponse: true, skipBodyIncludes: '"undo"' }]);
  const cursor = await page.fetchCursor();
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await page.press('4');
  const posts = await waitForCommands(page, cursor, 3);
  assert.deepEqual(posts.map((post) => post.signalled), [true, true, true]);
  assert.equal(keyOf(posts[1]), keyOf(posts[0]));
  assert.equal(posts[1].requestBody, posts[0].requestBody);
  assert.notEqual(keyOf(posts[2]), keyOf(posts[0]));
  assert.deepEqual(commandIdsOf(posts[1]), commandIdsOf(posts[0]));
  assert.deepEqual(postedDepths(posts[2]), [4]);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  assert.deepEqual(await depths(), [
    [3, 'B', 4],
    [3, 'DB', 3],
  ]);
});

test('a probe post answered 200 with a non-JSON body holds every queued reading and resends the head with the same key and body', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true, skipBodyIncludes: '"undo"' }]);
  await page.evalScript(`(() => {
    const inner = window.fetch.bind(window);
    globalThis.__pkRestoreFetch = () => {
      window.fetch = inner;
    };
    window.fetch = async (...args) => {
      const url = typeof args[0] === 'string' ? args[0] : args[0] instanceof Request ? args[0].url : String(args[0]);
      const method = (args[1]?.method ?? (args[0] instanceof Request ? args[0].method : 'GET')).toUpperCase();
      const body = typeof args[1]?.body === 'string' ? args[1].body : '';
      const response = await inner(...args);
      if (method === 'POST' && url.includes('/commands') && !body.includes('"undo"') && response.ok) {
        window.fetch = inner;
        return new Response('<html>proxy ok</html>', { status: 200, headers: { 'content-type': 'text/html' } });
      }
      return response;
    };
  })()`);
  const cursor = await page.fetchCursor();
  try {
    await page.press('3');
    await expectPendingCells(['perio-site-3-DB']);
    await page.press('4');
    await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
    await page.releaseHold();
    await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
    await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
    await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
    await clearRules();
    await page.press('5');
    const posts = await waitForCommands(page, cursor, 4);
    assert.deepEqual(posts.map((post) => post.signalled), [true, true, true, true]);
    assert.equal(keyOf(posts[1]), keyOf(posts[0]));
    assert.equal(posts[1].requestBody, posts[0].requestBody);
    assert.deepEqual(commandIdsOf(posts[1]), commandIdsOf(posts[0]));
    assert.notEqual(keyOf(posts[2]), keyOf(posts[0]));
    assert.notEqual(keyOf(posts[3]), keyOf(posts[2]));
    assert.deepEqual(posts.map(postedDepths), [[3], [3], [4], [5]]);
    await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
    await expectPendingCells([]);
    assert.deepEqual(await depths(), [
      [3, 'B', 4],
      [3, 'DB', 3],
      [3, 'MB', 5],
    ]);
  } finally {
    await page.releaseHold();
    await page.evalScript('if (typeof globalThis.__pkRestoreFetch === "function") globalThis.__pkRestoreFetch()');
  }
});

test('readings keyed while the connection is down stack in order under their own keys and all send, in key order, on the next key once it is back', async () => {
  await openPerio();
  await startAt(3, 'DB');
  assert.equal(await unloadPrevented(), false);
  await page.setFetchRules(NETWORK_DOWN);
  const cursor = await page.fetchCursor();
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await page.press('5');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`3 readings not saved. ${KEEP_PROBING_MANY}`);
  const failed = await waitForCommands(page, cursor, 3);
  assert.deepEqual(failed.map(postedDepths), [[3], [3], [3]]);
  assert.equal(new Set(failed.map(keyOf)).size, 1);
  assert.equal(failed.every((post) => !post.ok), true);
  assert.equal(await unloadPrevented(), true);
  assert.deepEqual(await depths(), []);
  await clearRules();
  await page.press('6');
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  const sent = (await waitForCommands(page, cursor, 7)).slice(3);
  assert.deepEqual(sent.map(postedDepths), [[3], [4], [5], [6]]);
  assert.equal(new Set(sent.map(keyOf)).size, 4);
  assert.equal(keyOf(sent[0]), keyOf(failed[0]));
  assert.equal(sent.every((post) => post.ok), true);
  await expectUnloadPrevented(false);
  assert.deepEqual(await depths(), [
    [3, 'B', 4],
    [3, 'DB', 3],
    [3, 'MB', 5],
    [4, 'DB', 6],
  ]);
});

test('a server refusal while flushing drops the refused reading and the later ones and says how many later readings were not sent', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await page.press('4');
  await page.press('5');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`3 readings not saved. ${KEEP_PROBING_MANY}`);
  await clearRules();
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: await today(), entries: [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: 2, bleeding: null }] } });
  const [exam] = (await exams()).filter((row) => row.status !== 'entered_in_error');
  await postCommand({ command: 'finish_perio_exam', exam_id: exam.id, acknowledge_incomplete: true });
  const cursor = await page.fetchCursor();
  await page.press('6');
  await expect(page.getByTestId('quick-line-error')).toHaveText(`${FINISHED_SENTENCE} 3 later readings were not sent.`);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expectUnloadPrevented(false);
  await delay(300);
  assert.equal((await commandPostsSince(page, cursor)).length, 1);
  assert.deepEqual(await depths(), [[14, 'MB', 2]]);
});

test('a 403 answer to a probe post shows the forbidden sentence with the later readings note and leaves the queue idle', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await page.press('4');
  await page.press('5');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`3 readings not saved. ${KEEP_PROBING_MANY}`);
  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/commands', respond: { status: 403, body: { error: 'forbidden', message: null } } },
  ]);
  const cursor = await page.fetchCursor();
  await page.press('6');
  await expect(page.getByTestId('quick-line-error')).toHaveText(
    'You do not have permission to record this, so it was not saved. 3 later readings were not sent.',
  );
  await expect(page.getByTestId('quick-line-error')).not.toContainText('forbidden');
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expectPendingCells([]);
  await expectUnloadPrevented(false);
  await delay(300);
  assert.equal((await commandPostsSince(page, cursor)).length, 1);
  assert.deepEqual(await depths(), []);
});

test('a signed-out answer keeps the chart open and the readings held, and blocks further probe keys without posting', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/commands', respond: { status: 401, body: { error: 'unauthenticated', message: null } } },
  ]);
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(SIGNED_OUT_TWO);
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '3');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '4');
  const signedOut = SIGNED_OUT_TWO;
  await expect(page.getByTestId('chart-status')).toHaveText(`Probe · #3 MB · ${signedOut} · Esc ends`);
  const cursor = await page.fetchCursor();
  await page.press('5');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(signedOut);
  await expect(page.getByTestId('chart-status')).toHaveText(`Probe · #3 MB · ${signedOut} · Esc ends`);
  await expect(page.getByTestId('perio-site-3-MB')).toBeFocused();
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '');
  await expect(page.getByTestId('perio-site-4-DB')).toHaveAttribute('data-depth', '');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await unloadPrevented(), true);
  await expect(page.getByTestId('chart')).toBeVisible();
});

test('a 500 answer holds the reading like a lost connection', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/commands', respond: internalError() },
  ]);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await clearRules();
  const cursor = await page.fetchCursor();
  await page.press('4');
  await waitForCommands(page, cursor, 2);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  assert.deepEqual(await depths(), [
    [3, 'B', 4],
    [3, 'DB', 3],
  ]);
});

const TYPED_LINE = '1 b 2';

async function waitTypedLineBehindHeldProbe(): Promise<void> {
  await page.press('3');
  await expectPendingCells(['perio-site-3-DB']);
  await leaveGrid();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), TYPED_LINE);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Waiting…');
}

test('a typed line waiting behind a probe post that gets a 500 is put back in the input and not posted', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true, respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  await waitTypedLineBehindHeldProbe();
  await page.releaseHold();
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await expect(page.getByTestId('quick-line')).toHaveValue(TYPED_LINE);
  await delay(300);
  const posts = await commandPostsSince(page, cursor);
  assert.equal(posts.length, 1);
  assert.deepEqual(postedDepths(posts[0]), [3]);
  assert.deepEqual(await depths(), []);
});

test('a typed line waiting behind a probe post the server refuses is put back in the input beside the refusal and not posted', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: await today(), entries: [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: 2, bleeding: null }] } });
  const [exam] = (await exams()).filter((row) => row.status !== 'entered_in_error');
  await postCommand({ command: 'finish_perio_exam', exam_id: exam.id, acknowledge_incomplete: true });
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await waitTypedLineBehindHeldProbe();
  await page.releaseHold();
  await expect(page.getByTestId('quick-line-error')).toHaveText(FINISHED_SENTENCE);
  await expect(page.getByTestId('quick-line')).toHaveValue(TYPED_LINE);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await delay(300);
  const posts = await commandPostsSince(page, cursor);
  assert.equal(posts.length, 1);
  assert.deepEqual(postedDepths(posts[0]), [3]);
});

const PAST_EXAM_DAYS_BEFORE = 3;

async function pendingCells(): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>('[data-pending="true"]')].map((element) => element.dataset.testid ?? ''),
  );
}

async function expectPendingCells(expected: string[]): Promise<void> {
  await expect(page.locator('[data-pending="true"]')).toHaveCount(expected.length);
  assert.deepEqual(await pendingCells(), expected);
}

async function recordExamOn(daysBefore: number, entries: Array<Record<string, unknown>>): Promise<string> {
  const day = new Date(`${await today()}T00:00:00Z`);
  day.setUTCDate(day.getUTCDate() - daysBefore);
  const examOn = day.toISOString().slice(0, 10);
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: examOn, entries } });
  const recorded = (await exams()).find((row) => row.exam_on === examOn);
  assert.ok(recorded);
  return recorded.id;
}

async function chooseExam(key: string): Promise<void> {
  await untilRequestsSettle(page);
  if (await onCell()) await leaveGrid();
  for (const step of ['Control+Space', 'v', 'e']) await page.press(step);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press(key);
}

async function finishTodaysExam(): Promise<void> {
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: await today(), entries: [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: 2, bleeding: null }] } });
  const [exam] = (await exams()).filter((row) => row.status !== 'entered_in_error');
  await postCommand({ command: 'finish_perio_exam', exam_id: exam.id, acknowledge_incomplete: true });
}

test('a reading sent but not yet answered, and each reading held after a lost connection, is drawn pending on its own cell with its depth and a not saved yet label, and the marks go once the resend is acknowledged', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await expectPendingCells([]);
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await page.press('4');
  await page.press('5');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`3 readings not saved. ${KEEP_PROBING_MANY}`);
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B', 'perio-site-3-MB']);
  for (const [site, depth] of [['DB', '3'], ['B', '4'], ['MB', '5']]) {
    const cell = page.getByTestId(`perio-site-3-${site}`);
    await expect(cell).toHaveAttribute('data-depth', depth);
    await expect(cell).toHaveAttribute('aria-label', `Tooth 3 ${site}, ${depth} mm, not saved yet`);
  }
  assert.deepEqual(await depths(), []);
  await clearRules();
  await page.press('6');
  await expectPendingCells([]);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-label', 'Tooth 3 DB, 3 mm');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '3');
  assert.deepEqual(await depths(), [
    [3, 'B', 4],
    [3, 'DB', 3],
    [3, 'MB', 5],
    [4, 'DB', 6],
  ]);
});

test('a reading in flight is drawn pending before the server answers and stops being pending once it is acknowledged', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true, skipBodyIncludes: '"undo"' }]);
  await page.press('7');
  await expectPendingCells(['perio-site-3-DB']);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  assert.deepEqual(await depths(), []);
  await page.releaseHold();
  await expectPendingCells([]);
  assert.deepEqual(await depths(), [[3, 'DB', 7]]);
});

test('an under-threshold mark is drawn as the figure of its pending cell, and a bleeding mark held for a site with a pending depth leaves the cell showing no bleeding yet', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('u');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  const under = page.getByTestId('perio-site-3-DB');
  await expect(under).toHaveAttribute('data-under', 'true');
  await expect(under).toHaveAttribute('data-depth', '');
  await expectPendingCells(['perio-site-3-DB']);
  await page.press('5');
  await page.press('b');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`3 readings not saved. ${KEEP_PROBING_MANY}`);
  const bleeding = page.getByTestId('perio-site-3-B');
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  await expect(bleeding).toHaveAttribute('data-bleeding', 'false');
  await expect(bleeding).toHaveAttribute('data-depth', '5');
  await expect(bleeding).toHaveAttribute('aria-label', 'Tooth 3 B, 5 mm, not saved yet');
});

test('a refusal while the held readings flush clears every pending mark and the cells show what the server holds', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await page.press('4');
  await page.press('5');
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B', 'perio-site-3-MB']);
  await clearRules();
  await finishTodaysExam();
  await page.press('6');
  await expect(page.getByTestId('quick-line-error')).toHaveText(`${FINISHED_SENTENCE} 3 later readings were not sent.`);
  await expectPendingCells([]);
  for (const site of ['DB', 'B', 'MB']) await expect(page.getByTestId(`perio-site-3-${site}`)).toHaveAttribute('data-depth', '');
  assert.deepEqual(await depths(), [[14, 'MB', 2]]);
});

test('held readings are not drawn on a past exam, and come back when the exam that takes readings is shown again', async () => {
  await openPerio();
  await recordExamOn(PAST_EXAM_DAYS_BEFORE, [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: 2, bleeding: null }]);
  await reloadIntoPerio(page);
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await expectPendingCells(['perio-site-3-DB']);
  await chooseExam('1');
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-readonly', 'true');
  await expectPendingCells([]);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '');
  await chooseExam('Enter');
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-readonly', 'false');
  await expectPendingCells(['perio-site-3-DB']);
});

const FURCATION = 2;

type Placement = {
  furcLeftGap: number | null;
  ringOffsetFromCentre: number | null;
  bleedRightGap: number | null;
  siteBottom: number | null;
  depthTop: number | null;
  depthBottom: number | null;
  marksTop: number | null;
  dotsBottom: number | null;
  dashesTop: number;
};

type Look = {
  width: number;
  height: number;
  scrollWidth: number;
  clientWidth: number;
  scrollHeight: number;
  clientHeight: number;
  markStyle: string;
  markWidth: string;
  markColor: string;
  outline: string;
  present: string[];
  overlapsMark: string[];
  bandOverlap: Record<string, number>;
  pastContentBox: string[];
  pastDashes: string[];
  glyphDescent: Record<string, number>;
  crowded: string[];
  depthClearance: number | null;
  placement: Placement;
  boxes: Record<string, number[]>;
  sizes: Record<string, number[]>;
};

const FIGURES = ['.depth', '.bleed', '.pus', '.furc'];

function measureCell(element: Element): Look {
  const figures = ['.depth', '.bleed', '.pus', '.furc'];
  const glyphFigures = ['.depth', '.furc'];
  const dashBand = 2;
  const glyphBox = (figure: HTMLElement) => {
    const style = getComputedStyle(figure);
    const context = document.createElement('canvas').getContext('2d');
    if (context === null) throw new Error('no canvas');
    context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
    const text = (figure.textContent ?? '').trim();
    const metrics = context.measureText(text);
    const line = figure.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(figure);
    const run = range.getBoundingClientRect();
    const content = metrics.fontBoundingBoxAscent + metrics.fontBoundingBoxDescent;
    const baseline = line.top + (Number.parseFloat(style.lineHeight) - content) / 2 + metrics.fontBoundingBoxAscent;
    return {
      left: run.left,
      right: run.right,
      top: baseline - metrics.actualBoundingBoxAscent,
      bottom: baseline + metrics.actualBoundingBoxDescent,
    };
  };
  const cell = element as HTMLElement;
  const mark = getComputedStyle(cell, '::after');
  const box = cell.getBoundingClientRect();
  const border = Number.parseFloat(getComputedStyle(cell).borderTopWidth);
  const content = {
    left: box.left + border,
    top: box.top + border,
    right: box.right - border,
    bottom: box.bottom - border,
  };
  const bands = [
    { left: content.left, top: content.top, right: content.right, bottom: content.top + Number.parseFloat(mark.borderTopWidth) },
    { left: content.left, top: content.bottom - Number.parseFloat(mark.borderBottomWidth), right: content.right, bottom: content.bottom },
    { left: content.left, top: content.top, right: content.left + Number.parseFloat(mark.borderLeftWidth), bottom: content.bottom },
    { left: content.right - Number.parseFloat(mark.borderRightWidth), top: content.top, right: content.right, bottom: content.bottom },
  ].filter((band) => band.right - band.left > 0 && band.bottom - band.top > 0);
  const present: string[] = [];
  const bandOverlap: Record<string, number> = {};
  const pastContentBox: string[] = [];
  const pastDashes: string[] = [];
  const glyphDescent: Record<string, number> = {};
  const drawn: Array<{ selector: string; rect: { left: number; right: number; top: number; bottom: number } }> = [];
  const boxes: Record<string, number[]> = {};
  const sizes: Record<string, number[]> = {};
  for (const selector of figures) {
    const figure = cell.querySelector(selector);
    if (figure === null) continue;
    const rect = glyphFigures.includes(selector) ? glyphBox(figure as HTMLElement) : figure.getBoundingClientRect();
    present.push(selector);
    drawn.push({ selector, rect });
    boxes[selector] = [rect.left - box.left, rect.top - box.top, rect.right - box.left, rect.bottom - box.top].map((value) => Math.round(value * 100) / 100);
    const size = figure.getBoundingClientRect();
    sizes[selector] = [Math.round(size.width * 100) / 100, Math.round(size.height * 100) / 100];
    const belowDashes = rect.bottom - (content.bottom - dashBand);
    if (glyphFigures.includes(selector)) glyphDescent[selector] = belowDashes;
    else if (belowDashes > 0) pastDashes.push(selector);
    if (rect.top < content.top + dashBand && !pastDashes.includes(selector)) pastDashes.push(selector);
    const inside =
      rect.left >= content.left - 0.01 && rect.right <= content.right + 0.01 && rect.top >= content.top - 0.01 && rect.bottom <= content.bottom + 0.01;
    if (!inside) pastContentBox.push(selector);
    bandOverlap[selector] = Math.max(
      0,
      ...bands.map((band) =>
        Math.max(0, Math.min(Math.min(rect.right, band.right) - Math.max(rect.left, band.left), Math.min(rect.bottom, band.bottom) - Math.max(rect.top, band.top))),
      ),
    );
  }
  const crowded: string[] = [];
  for (const [index, first] of drawn.entries()) {
    for (const second of drawn.slice(index + 1)) {
      const meets =
        first.rect.left < second.rect.right - 0.01 && first.rect.right > second.rect.left + 0.01 && first.rect.top < second.rect.bottom - 0.01 && first.rect.bottom > second.rect.top + 0.01;
      if (meets) crowded.push(`${first.selector} ${second.selector}`);
    }
  }
  const depth = drawn.find((item) => item.selector === '.depth');
  const marksBelow = drawn.filter((item) => item.selector !== '.depth').map((item) => item.rect.top);
  const depthClearance = depth && marksBelow.length > 0 ? Math.round((Math.min(...marksBelow) - depth.rect.bottom) * 100) / 100 : null;
  const rectOf = (selector: string) => drawn.find((item) => item.selector === selector)?.rect ?? null;
  const round = (value: number) => Math.round(value * 100) / 100;
  const furc = rectOf('.furc');
  const ring = rectOf('.pus');
  const dot = rectOf('.bleed');
  const siteElement = cell.querySelector('.site');
  const site = siteElement === null ? null : glyphBox(siteElement as HTMLElement);
  const dots = drawn.filter((item) => item.selector === '.bleed' || item.selector === '.pus');
  const placement = {
    furcLeftGap: furc === null ? null : round(furc.left - content.left),
    ringOffsetFromCentre: ring === null ? null : round((ring.left + ring.right) / 2 - (box.left + box.right) / 2),
    bleedRightGap: dot === null ? null : round(content.right - dot.right),
    siteBottom: site === null ? null : round(site.bottom - box.top),
    depthTop: depth === undefined ? null : round(depth.rect.top - box.top),
    depthBottom: depth === undefined ? null : round(depth.rect.bottom - box.top),
    marksTop: marksBelow.length === 0 ? null : round(Math.min(...marksBelow) - box.top),
    dotsBottom: dots.length === 0 ? null : round(Math.max(...dots.map((item) => item.rect.bottom)) - box.top),
    dashesTop: round(content.bottom - Number.parseFloat(mark.borderBottomWidth) - box.top),
  };
  return {
    width: box.width,
    height: box.height,
    scrollWidth: cell.scrollWidth,
    clientWidth: cell.clientWidth,
    scrollHeight: cell.scrollHeight,
    clientHeight: cell.clientHeight,
    markStyle: mark.borderTopStyle,
    markWidth: mark.borderTopWidth,
    markColor: mark.borderTopColor,
    outline: getComputedStyle(cell).outlineStyle,
    present,
    overlapsMark: [],
    bandOverlap,
    pastContentBox,
    pastDashes,
    glyphDescent,
    crowded,
    depthClearance,
    placement,
    boxes,
    sizes,
  };
}

const ROUND_DIGIT_DESCENT = 0.071;
const BOX_TOUCH_SLACK = 0.01;
const GLYPH_SELECTORS = ['.depth', '.furc'];

function allowingDigitDescent(seen: Look): Look {
  const past = Object.entries(seen.glyphDescent)
    .filter(([, descent]) => descent > ROUND_DIGIT_DESCENT)
    .map(([selector]) => selector);
  const overlapping = Object.entries(seen.bandOverlap)
    .filter(([selector, overlap]) => overlap > (GLYPH_SELECTORS.includes(selector) ? ROUND_DIGIT_DESCENT : BOX_TOUCH_SLACK))
    .map(([selector]) => selector);
  return { ...seen, pastDashes: [...seen.pastDashes, ...past], overlapsMark: overlapping };
}

async function look(testId: string): Promise<Look> {
  return allowingDigitDescent(await page.getByTestId(testId).evaluate(measureCell));
}

async function lookUnderPrint(testId: string): Promise<Look> {
  const inspect = `(${measureCell.toString()})(document.querySelector('[data-testid="${testId}"]'))`;
  return allowingDigitDescent((await page.evalScript(underPrintRules(inspect))).result as Look);
}

async function neutralInk(): Promise<string> {
  return page.getByTestId('perio-grid').evaluate((element) => {
    const probe = document.createElement('span');
    probe.style.color = 'var(--ink)';
    element.appendChild(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  });
}

async function focusedTestId(): Promise<string> {
  return page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? '');
}

async function stepPerioFocus(arrow: 'ArrowLeft' | 'ArrowRight', before: string): Promise<void> {
  await page.press(arrow);
  await page.run([
    'wait',
    '--fn',
    `((document.activeElement && document.activeElement.dataset && document.activeElement.dataset.testid) || '') !== ${JSON.stringify(before)}`,
  ]);
}

async function focusByArrows(testId: string): Promise<void> {
  for (const arrow of ['ArrowLeft', 'ArrowLeft', 'ArrowLeft', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight'] as const) {
    const current = await focusedTestId();
    if (current === testId) break;
    await stepPerioFocus(arrow, current);
  }
  await expect(page.getByTestId(testId)).toBeFocused();
}

async function cellColor(testId: string): Promise<string> {
  return page.getByTestId(testId).evaluate((element) => getComputedStyle(element).color);
}

test('the pending mark is the same neutral ink on a 3 mm, a 5 mm and a 6 mm cell, and is not the cell colour on the deeper ones', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await page.press('5');
  await page.press('6');
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B', 'perio-site-3-MB']);
  const ink = await neutralInk();
  const looks = [await look('perio-site-3-DB'), await look('perio-site-3-B'), await look('perio-site-3-MB')];
  assert.deepEqual(
    looks.map((item) => item.markColor),
    [ink, ink, ink],
  );
  assert.notEqual(await cellColor('perio-site-3-MB'), ink);
  assert.notEqual(await cellColor('perio-site-3-B'), ink);
});

const SCALE = 4;
const COLOUR_TOLERANCE = 6;
const CORNER_MARGIN = 16;
const DASH_MARGIN = 8;
const MEASURED_WIDTHS = [1280, 980, 800];
const VIEWPORT_HEIGHT = 720;

type Colour = [number, number, number];
type Palette = { mark: Colour; selection: Colour; border: Colour; surface: Colour };
type Frame = { left: number; top: number; right: number; bottom: number };
type EdgeName = 'top' | 'bottom' | 'left' | 'right';
type Shot = { picture: Picture; frames: Map<string, Frame> };

const EDGES: EdgeName[] = ['top', 'bottom', 'left', 'right'];

function parseColour(text: string): Colour {
  const parts = text.match(/\d+(\.\d+)?/g) ?? [];
  return [Number(parts[0]), Number(parts[1]), Number(parts[2])];
}

function sameColour(found: Colour, wanted: Colour): boolean {
  return found.every((channel, index) => Math.abs(channel - wanted[index]) <= COLOUR_TOLERANCE);
}

async function inkColour(): Promise<Colour> {
  return parseColour(await neutralInk());
}

async function accentColour(): Promise<Colour> {
  const text = await page.getByTestId('perio-grid').evaluate((element) => {
    const probe = document.createElement('span');
    probe.style.color = 'var(--accent)';
    element.appendChild(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  });
  return parseColour(text);
}

async function shotAtScale(testIds: string[]): Promise<Shot> {
  const directory = mkdtempSync(join(tmpdir(), 'perio-pixels-'));
  const path = join(directory, 'page.png');
  const viewport = await page.evaluate(() => ({ width: window.innerWidth, height: window.innerHeight }));
  try {
    await page.run(['set', 'viewport', String(viewport.width), String(viewport.height), String(SCALE)]);
    await delay(300);
    await page.getByTestId(testIds[0]).evaluate((element) => element.scrollIntoView({ block: 'center' }));
    await delay(300);
    const frames = new Map<string, Frame>();
    for (const testId of testIds) {
      const box = await page.getByTestId(testId).boundingBox();
      frames.set(testId, {
        left: Math.round(box.x * SCALE),
        top: Math.round(box.y * SCALE),
        right: Math.round((box.x + box.width) * SCALE),
        bottom: Math.round((box.y + box.height) * SCALE),
      });
    }
    await page.run(['screenshot', path]);
    return { picture: decodePng(readFileSync(path)), frames };
  } finally {
    await page.run(['set', 'viewport', String(viewport.width), String(viewport.height), '1']);
    rmSync(directory, { recursive: true, force: true });
  }
}

function classify(found: Colour, palette: Palette): string {
  if (sameColour(found, palette.mark)) return 'I';
  if (sameColour(found, palette.selection)) return 'S';
  if (sameColour(found, palette.border)) return 'B';
  if (sameColour(found, palette.surface)) return 'F';
  return '.';
}

const ANCHOR_REACH = 16;

function anchored(picture: Picture, frame: Frame, palette: Palette): Frame {
  const onCell = (x: number, y: number) => 'SB'.includes(classify(picture.at(x, y), palette));
  const middleX = Math.round((frame.left + frame.right) / 2);
  const middleY = Math.round((frame.top + frame.bottom) / 2);
  const firstOnCell = (start: number, step: number, at: (position: number) => boolean): number => {
    for (let position = start, taken = 0; taken < ANCHOR_REACH; position += step, taken += 1) {
      if (at(position)) return position;
    }
    throw new Error(`no cell border within ${ANCHOR_REACH} device pixels of ${start}`);
  };
  const left = firstOnCell(frame.left - 3, 1, (x) => onCell(x, middleY));
  const right = firstOnCell(frame.right + 3, -1, (x) => onCell(x, middleY));
  const top = firstOnCell(frame.top - 3, 1, (y) => onCell(middleX, y));
  const bottom = firstOnCell(frame.bottom + 3, -1, (y) => onCell(middleX, y));
  return { left, top, right: right + 1, bottom: bottom + 1 };
}

function columns(picture: Picture, frame: Frame, palette: Palette, edge: EdgeName, margin = CORNER_MARGIN): string[] {
  const across = edge === 'top' || edge === 'bottom';
  const from = (across ? frame.left : frame.top) + margin;
  const to = (across ? frame.right : frame.bottom) - margin;
  const result: string[] = [];
  for (let position = from; position < to; position += 1) {
    let line = '';
    for (let depth = -SCALE; depth < SCALE * 3; depth += 1) {
      const x = edge === 'left' ? frame.left + depth : edge === 'right' ? frame.right - 1 - depth : position;
      const y = edge === 'top' ? frame.top + depth : edge === 'bottom' ? frame.bottom - 1 - depth : position;
      line += classify(picture.at(x, y), palette);
    }
    result.push(line);
  }
  return result;
}

const SELECTED_PENDING_COLUMN = /^\.{4}S{4}(I{8}|S{4}[FB.]{4}|\.{8})$/;
const UNSELECTED_PENDING_COLUMN = /^\.{4}B{4}(I{8}|[FB.]{8})$/;
const SELECTED_SAVED_COLUMN = /^\.{4}S{8}[FB.]{4}$/;
const UNSELECTED_BARE_COLUMN = /^\.{4}B{4}[FB.]{8}$/;

type EdgePatterns = Record<EdgeName, RegExp>;

const SELECTED_PENDING_EDGES: EdgePatterns = { top: SELECTED_PENDING_COLUMN, bottom: SELECTED_PENDING_COLUMN, left: SELECTED_SAVED_COLUMN, right: SELECTED_SAVED_COLUMN };
const UNSELECTED_PENDING_EDGES: EdgePatterns = { top: UNSELECTED_PENDING_COLUMN, bottom: UNSELECTED_PENDING_COLUMN, left: UNSELECTED_BARE_COLUMN, right: UNSELECTED_BARE_COLUMN };
const SELECTED_SAVED_EDGES: EdgePatterns = { top: SELECTED_SAVED_COLUMN, bottom: SELECTED_SAVED_COLUMN, left: SELECTED_SAVED_COLUMN, right: SELECTED_SAVED_COLUMN };
const QUIET_COLUMN = /^\.{4}B{4}[FB.]{4}/;

function inkMask(edgeColumns: string[]): string {
  return edgeColumns.map((column) => (column.includes('I') ? '1' : '0')).join('');
}

type Beside = { id: string; edge: EdgeName };
type Pixels = { own: Map<EdgeName, string[]>; dashes: Map<EdgeName, string[]>; beside: string[][] };

async function ownPalette(testId: string): Promise<Palette> {
  const own = await page.getByTestId(testId).evaluate((element) => {
    const style = getComputedStyle(element);
    return { border: style.borderTopColor, surface: style.backgroundColor };
  });
  return { mark: await inkColour(), selection: await accentColour(), border: parseColour(own.border), surface: parseColour(own.surface) };
}

async function pixelsOf(testId: string, beside: Beside[]): Promise<Pixels> {
  const palettes = new Map<string, Palette>();
  for (const id of [testId, ...beside.map((item) => item.id)]) palettes.set(id, await ownPalette(id));
  const shot = await shotAtScale([testId, ...beside.map((item) => item.id)]);
  const frameOf = (id: string) => anchored(shot.picture, shot.frames.get(id) as Frame, palettes.get(id) as Palette);
  const own = new Map<EdgeName, string[]>();
  const frame = frameOf(testId);
  for (const edge of EDGES) own.set(edge, columns(shot.picture, frame, palettes.get(testId) as Palette, edge));
  const dashes = new Map<EdgeName, string[]>();
  for (const edge of ['top', 'bottom'] as const) dashes.set(edge, columns(shot.picture, frame, palettes.get(testId) as Palette, edge, DASH_MARGIN));
  return {
    own,
    dashes,
    beside: beside.map((item) => columns(shot.picture, frameOf(item.id), palettes.get(item.id) as Palette, item.edge)),
  };
}

function expectEveryColumn(edges: Map<EdgeName, string[]>, patterns: EdgePatterns, what: string): void {
  for (const edge of EDGES) assert.deepEqual((edges.get(edge) ?? []).filter((column) => !patterns[edge].test(column)), [], `${what}, ${edge} edge`);
}

const DASHED_MASK = /1+0+1/;

function expectDashesOnTopAndBottomOnly(edges: Map<EdgeName, string[]>, dashes: Map<EdgeName, string[]>, what: string, gapShows: boolean): void {
  for (const edge of ['top', 'bottom'] as const) assert.equal(inkMask(edges.get(edge) ?? []).includes('1'), true, `${what}, ${edge} edge has a dash`);
  if (!gapShows) return;
  for (const edge of ['top', 'bottom'] as const) assert.match(inkMask(dashes.get(edge) ?? []), DASHED_MASK, `${what}, ${edge} edge is dashes with a gap, not a solid line`);
  for (const edge of ['left', 'right'] as const) assert.equal(inkMask(edges.get(edge) ?? []).includes('1'), false, `${what}, ${edge} edge has no ink`);
}

async function holdPendingBesideSavedSite(pendingDepth: number): Promise<void> {
  await openPerio();
  await saveReadingAndReopen(3, 'DB', 3);
  await saveReadingAndReopen(3, 'B', pendingDepth);
  await page.setFetchRules(NETWORK_DOWN);
  await selectCell(3, 'B');
  await page.press('b');
  await expectPendingCells(['perio-site-3-B']);
  await expect(page.getByTestId('perio-site-3-B').locator('.depth')).toHaveText(String(pendingDepth));
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-pressed', 'false');
}

async function expectSelectedPendingCellPixels(pendingDepth: number): Promise<void> {
  await holdPendingBesideSavedSite(pendingDepth);
  assert.deepEqual(await page.getByTestId('perio-site-3-B').evaluate((element) => getComputedStyle(element, '::after').borderTopColor), `rgb(${(await inkColour()).join(', ')})`);
  await leaveGrid();
  const quietNeighbours: Beside[] = [
    { id: 'perio-site-3-DB', edge: 'right' },
    { id: 'perio-site-3-MB', edge: 'left' },
  ];
  const unselected = new Map<number, Pixels>();
  for (const width of MEASURED_WIDTHS) {
    await page.setViewport(width, VIEWPORT_HEIGHT);
    const pixels = await pixelsOf('perio-site-3-B', quietNeighbours);
    expectEveryColumn(pixels.own, UNSELECTED_PENDING_EDGES, `unselected pending cell at ${width}`);
    expectDashesOnTopAndBottomOnly(pixels.own, pixels.dashes, `unselected pending cell at ${width}`, FIGURE_FITS_AT.includes(width));
    unselected.set(width, pixels);
  }
  await selectCell(3, 'B');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-pressed', 'true');
  for (const width of MEASURED_WIDTHS) {
    await page.setViewport(width, VIEWPORT_HEIGHT);
    const pixels = await pixelsOf('perio-site-3-B', quietNeighbours);
    expectEveryColumn(pixels.own, SELECTED_PENDING_EDGES, `selected pending cell at ${width}`);
    expectDashesOnTopAndBottomOnly(pixels.own, pixels.dashes, `selected pending cell at ${width}`, FIGURE_FITS_AT.includes(width));
    for (const edge of EDGES) {
      assert.equal(inkMask(pixels.own.get(edge) ?? []), inkMask(unselected.get(width)?.own.get(edge) ?? []), `dash of the selected cell is the dash of the unselected one, ${edge} edge at ${width}`);
    }
    for (const column of pixels.beside.flat()) assert.match(column, QUIET_COLUMN, `neighbour of the selected pending cell at ${width}`);
  }
  await page.press('ArrowLeft');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'true');
  for (const width of MEASURED_WIDTHS) {
    await page.setViewport(width, VIEWPORT_HEIGHT);
    const saved = await pixelsOf('perio-site-3-DB', []);
    expectEveryColumn(saved.own, SELECTED_SAVED_EDGES, `selected saved cell at ${width}`);
  }
}

test('a selected pending cell with a one-digit figure is drawn with the selection colour as a continuous band at the border and the dashes along its top and bottom edges in full stroke inside it, where an unselected pending cell shows the border and a selected saved cell shows no dashes, and nothing is drawn outside the cell or on its neighbours', async () => {
  await expectSelectedPendingCellPixels(6);
});

test('a selected pending cell with a two-digit figure is drawn with the selection colour as a continuous band at the border and the dashes along its top and bottom edges in full stroke inside it, where an unselected pending cell shows the border and a selected saved cell shows no dashes, and nothing is drawn outside the cell or on its neighbours', async () => {
  await expectSelectedPendingCellPixels(10);
});

const ONE_DIGIT_DEPTH = 6;
const TWO_DIGIT_DEPTH = 10;
const FIGURE_FITS_AT = [1280, 980, 800];

type Geometry = {
  width: number;
  height: number;
  scrollWidth: number;
  clientWidth: number;
  depthBox: number[];
  depthRun: number[];
};

async function geometryOf(testId: string): Promise<Geometry> {
  return page.getByTestId(testId).evaluate((element) => {
    const cell = element.getBoundingClientRect();
    const depth = element.querySelector('.depth') as HTMLElement;
    const box = depth.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(depth);
    const run = range.getBoundingClientRect();
    return {
      width: cell.width,
      height: cell.height,
      scrollWidth: element.scrollWidth,
      clientWidth: element.clientWidth,
      depthBox: [box.left - cell.left, box.top - cell.top, box.width, box.height],
      depthRun: [run.left - cell.left, run.top - cell.top, run.width, run.height],
    };
  });
}

test('a two-digit pending figure does not overlap the mark at 1280, 980 and 800 wide', async () => {
  await holdPendingBesideSavedSite(TWO_DIGIT_DEPTH);
  await leaveGrid();
  for (const width of FIGURE_FITS_AT) {
    await page.setViewport(width, VIEWPORT_HEIGHT);
    const seen = await look('perio-site-3-B');
    assert.deepEqual(seen.present, ['.depth'], `figures at ${width}`);
    assert.deepEqual(seen.overlapsMark, [], `overlap with the mark at ${width}`);
    assert.deepEqual(seen.pastContentBox, [], `past the content box at ${width}`);
  }
});

const FLOOR_WIDTH = 980;
const BELOW_FLOOR_WIDTH = 800;
const SUPPORTED_WIDTHS = [1280, FLOOR_WIDTH];
const FLOOR_CELL_TOLERANCE = 0.1;

test('below the 980 floor a two-digit pending cell keeps the width it has at 980 and its figure fits inside it', async () => {
  await holdPendingBesideSavedSite(TWO_DIGIT_DEPTH);
  await leaveGrid();
  await page.setViewport(FLOOR_WIDTH, VIEWPORT_HEIGHT);
  const atFloor = await look('perio-site-3-B');
  await page.setViewport(BELOW_FLOOR_WIDTH, VIEWPORT_HEIGHT);
  const below = await look('perio-site-3-B');
  assert.ok(Math.abs(below.width - atFloor.width) <= FLOOR_CELL_TOLERANCE, `cell is ${below.width} px at ${BELOW_FLOOR_WIDTH} and ${atFloor.width} px at ${FLOOR_WIDTH}`);
  assert.ok(below.scrollWidth <= below.clientWidth, `cell scrolls ${below.scrollWidth} in ${below.clientWidth} px`);
});

type PanelScroll = { scrollWidth: number; clientWidth: number; pageScrollWidth: number; innerWidth: number };

async function panelScroll(): Promise<PanelScroll> {
  return page.getByTestId('perio-grid').evaluate((element) => ({
    scrollWidth: element.scrollWidth,
    clientWidth: element.clientWidth,
    pageScrollWidth: document.documentElement.scrollWidth,
    innerWidth: window.innerWidth,
  }));
}

test('the perio panel scrolls sideways below the 980 floor without the page scrolling, and does not scroll at 980 and 1280', async () => {
  await openPerio();
  for (const width of SUPPORTED_WIDTHS) {
    await page.setViewport(width, VIEWPORT_HEIGHT);
    const seen = await panelScroll();
    assert.equal(seen.scrollWidth, seen.clientWidth, `panel at ${width}`);
    assert.ok(seen.pageScrollWidth <= seen.innerWidth, `page at ${width}`);
  }
  await page.setViewport(BELOW_FLOOR_WIDTH, VIEWPORT_HEIGHT);
  const below = await panelScroll();
  assert.ok(below.scrollWidth > below.clientWidth, `panel scrolls ${below.scrollWidth} in ${below.clientWidth} px`);
  assert.ok(below.pageScrollWidth <= below.innerWidth, `page is ${below.pageScrollWidth} px in ${below.innerWidth} px`);
});

const PENDING_ONE_DIGIT_DEPTH = 7;

type HeldKind = { what: string; saved: number; key: string; drawn: number };

const HELD_KINDS: HeldKind[] = [
  { what: `a pending ${PENDING_ONE_DIGIT_DEPTH} mm depth over a saved ${ONE_DIGIT_DEPTH} mm one`, saved: ONE_DIGIT_DEPTH, key: String(PENDING_ONE_DIGIT_DEPTH), drawn: PENDING_ONE_DIGIT_DEPTH },
  { what: `a pending bleeding mark over a saved ${TWO_DIGIT_DEPTH} mm depth`, saved: TWO_DIGIT_DEPTH, key: 'b', drawn: TWO_DIGIT_DEPTH },
];

for (const held of HELD_KINDS) {
  test(`${held.what} keeps the cell's size and its figure's box and does not scroll at 1280, 980 and 800 wide`, async () => {
    await openPerio();
    await saveReadingAndReopen(3, 'B', held.saved);
    const before = new Map<number, Geometry>();
    for (const width of MEASURED_WIDTHS) {
      await page.setViewport(width, VIEWPORT_HEIGHT);
      before.set(width, await geometryOf('perio-site-3-B'));
    }
    await page.setFetchRules(NETWORK_DOWN);
    await selectCell(3, 'B');
    await page.press(held.key);
    await expectPendingCells(['perio-site-3-B']);
    await expect(page.getByTestId('perio-site-3-B').locator('.depth')).toHaveText(String(held.drawn));
    for (const width of MEASURED_WIDTHS) {
      await page.setViewport(width, VIEWPORT_HEIGHT);
      const during = await geometryOf('perio-site-3-B');
      assert.deepEqual(during, before.get(width), `geometry while pending at ${width}`);
      if (FIGURE_FITS_AT.includes(width)) assert.equal(during.scrollWidth, during.clientWidth, `scroll width at ${width}`);
    }
  });
}

const CARRIED_FIGURES = ['.depth', '.bleed'];

test('a pending cell with a bleeding dot, a carried bleeding dot, a suppuration dot, a furcation figure, an under mark and the focus outline keeps its size and draws the dashed mark clear of each figure', async () => {
  await openPerio();
  const source = await recordExamOn(PAST_EXAM_DAYS_BEFORE, [
    { teeth: { first: 14, last: 14 }, sites: ['B'], depth_mm: 5, bleeding: null },
    { teeth: { first: 14, last: 14 }, sites: ['ML'], under_threshold: true, depth_mm: null, bleeding: null },
    { teeth: { first: 14, last: 14 }, sites: ['DL'], depth_mm: 4, bleeding: true },
  ]);
  await postCommand({ command: 'carry_forward_perio_exam', input: { chart_id: chartId, exam_on: await today(), from_exam_id: source } });
  await postCommand({
    command: 'record_perio_readings',
    input: {
      chart_id: chartId,
      exam_on: await today(),
      entries: [
        { teeth: { first: 14, last: 14 }, sites: ['B', 'ML'], depth_mm: null, bleeding: true, suppuration: true, furcation: FURCATION },
      ],
    },
  });
  await reloadIntoPerio(page);
  await expect(page.getByTestId('perio-site-14-ML')).toHaveAttribute('data-under', 'true');
  await expect(page.getByTestId('perio-site-14-DL')).toHaveAttribute('data-carried', 'true');
  const cells = [
    { testId: 'perio-site-14-B', figures: FIGURES },
    { testId: 'perio-site-14-ML', figures: FIGURES },
    { testId: 'perio-site-14-DL', figures: CARRIED_FIGURES },
  ];
  const before = new Map<string, Look>();
  for (const width of FIGURE_FITS_AT) {
    await page.setViewport(width, VIEWPORT_HEIGHT);
    for (const cell of cells) {
      before.set(`${width} ${cell.testId}`, await look(cell.testId));
      assert.deepEqual(before.get(`${width} ${cell.testId}`)?.present, cell.figures, `${cell.testId} at ${width}`);
    }
  }
  await startAt(14, 'MB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('2');
  await page.press('6');
  await startAt(14, 'ML');
  await page.press('u');
  await startAt(14, 'DL');
  await page.press('3');
  await expectPendingCells(['perio-site-14-MB', 'perio-site-14-B', 'perio-site-14-ML', 'perio-site-14-DL']);
  await expect(page.getByTestId('perio-site-14-B')).toHaveAttribute('data-depth', '6');
  await expect(page.getByTestId('perio-site-14-ML')).toHaveAttribute('data-under', 'true');
  await expect(page.getByTestId('perio-site-14-DL')).toHaveAttribute('data-carried', 'true');
  await expect(page.getByTestId('perio-furc-14-B')).toHaveText(String(FURCATION));
  await expect(page.getByTestId('perio-furc-14-ML')).toHaveText(String(FURCATION));
  for (const focus of [false, true]) {
    for (const cell of cells) {
      if (focus) {
        const [tooth, site] = cell.testId.replace('perio-site-', '').split('-');
        await startAt(Number(tooth), site === 'B' ? 'MB' : site);
        await focusByArrows(cell.testId);
      }
      for (const width of FIGURE_FITS_AT) {
        await page.setViewport(width, VIEWPORT_HEIGHT);
        const where = `${cell.testId} at ${width}`;
        const during = await look(cell.testId);
        const was = before.get(`${width} ${cell.testId}`);
        assert.equal(during.width, was?.width, where);
        assert.equal(during.height, was?.height, where);
        assert.equal(during.scrollWidth, during.clientWidth, where);
        assert.equal(during.scrollHeight, during.clientHeight, where);
        assert.equal(during.markStyle, 'dashed', where);
        assert.equal(during.markWidth, '2px', where);
        assert.deepEqual(during.present, cell.figures, where);
        assert.deepEqual(during.overlapsMark, [], where);
        assert.deepEqual(during.pastContentBox, [], where);
        assert.deepEqual(during.pastDashes, [], where);
        assert.deepEqual(during.crowded, [], where);
        if (focus) assert.equal(during.outline, 'solid', where);
      }
    }
  }
});

const CROWDED_TOOTH = 14;
const CROWDED_SITE = 'B';
const CROWDED_TEST_ID = `perio-site-${CROWDED_TOOTH}-${CROWDED_SITE}`;
const CROWDED_DEPTH = 12;
const CROWDED_FIGURES = ['.depth', '.bleed', '.pus', '.furc'];
const MIN_DEPTH_CLEARANCE = 0.75;
const MARK_SIDE = 4;
const PLACEMENT_TOLERANCE = 0.05;

function assertMarksPlaced(seen: Look, where: string): void {
  const { placement, boxes } = seen;
  assert.ok(Math.abs(placement.furcLeftGap ?? NaN) <= PLACEMENT_TOLERANCE, `${where}: the furcation figure is ${placement.furcLeftGap} px from the left of the content box`);
  assert.ok(Math.abs(placement.bleedRightGap ?? NaN) <= PLACEMENT_TOLERANCE, `${where}: the bleeding dot is ${placement.bleedRightGap} px from the right of the content box`);
  assert.ok(Math.abs(placement.ringOffsetFromCentre ?? NaN) <= PLACEMENT_TOLERANCE, `${where}: the ring centre is ${placement.ringOffsetFromCentre} px from the centre line`);
  assert.ok(boxes['.furc'][2] <= boxes['.pus'][0] && boxes['.pus'][2] <= boxes['.bleed'][0], `${where}: the marks are not furcation, ring, dot from left to right`);
  assert.ok((placement.siteBottom ?? NaN) < (placement.depthTop ?? NaN), `${where}: the site letter ends at ${placement.siteBottom}, the depth starts at ${placement.depthTop}`);
  assert.ok((placement.depthBottom ?? NaN) < (placement.marksTop ?? NaN), `${where}: the depth ends at ${placement.depthBottom}, the marks start at ${placement.marksTop}`);
}

async function recordCrowdedCell(furcation = FURCATION): Promise<void> {
  await openPerio();
  await postCommand({
    command: 'record_perio_readings',
    input: {
      chart_id: chartId,
      exam_on: await today(),
      entries: [
        { teeth: { first: CROWDED_TOOTH, last: CROWDED_TOOTH }, sites: [CROWDED_SITE], depth_mm: CROWDED_DEPTH, bleeding: true, suppuration: true },
        { teeth: { first: CROWDED_TOOTH, last: CROWDED_TOOTH }, sites: [CROWDED_SITE], depth_mm: null, bleeding: null, furcation },
      ],
    },
  });
  await reloadIntoPerio(page);
  await expect(page.getByTestId(CROWDED_TEST_ID)).toHaveAttribute('data-depth', String(CROWDED_DEPTH));
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  await expect(page.getByTestId(`perio-furc-${CROWDED_TOOTH}-${CROWDED_SITE}`)).toHaveText(String(furcation));
}

async function holdBleedOnCrowdedCell(): Promise<void> {
  await page.setFetchRules(NETWORK_DOWN);
  await selectCell(CROWDED_TOOTH, CROWDED_SITE);
  await page.press('b');
  await expectPendingCells([CROWDED_TEST_ID]);
}

async function focusCrowdedCell(): Promise<void> {
  await startAt(CROWDED_TOOTH, 'MB');
  await focusByArrows(CROWDED_TEST_ID);
}

type CrowdedState = { what: string; focused: boolean; held: boolean };

const CROWDED_STATES: CrowdedState[] = [
  { what: 'saved', focused: false, held: false },
  { what: 'saved and focused', focused: true, held: false },
  { what: 'held', focused: true, held: true },
  { what: 'held and not focused', focused: false, held: true },
];

const FURCATION_DIGITS = [1, 2, 3];

for (const furcation of FURCATION_DIGITS) {
  test(`a cell with a two-digit depth, bleeding, suppuration and furcation ${furcation} draws the four figures clear of one another, inside the content box and above the dashes at 1280, 980 and 800 wide, saved and held, focused or not, with the furcation figure at the left, the ring on the centre line and the dot at the right of the marks band under the depth under the site letter, where a saved cell has them`, async () => {
    await recordCrowdedCell(furcation);
    const saved = new Map<number, Look>();
    for (const state of CROWDED_STATES) {
      if (state.held && !(await pendingCells()).includes(CROWDED_TEST_ID)) await holdBleedOnCrowdedCell();
      if (!state.focused && (await onCell())) await leaveGrid();
      if (state.focused && !(await onCell())) await focusCrowdedCell();
      for (const width of FIGURE_FITS_AT) {
        await page.setViewport(width, VIEWPORT_HEIGHT);
        const seen = await look(CROWDED_TEST_ID);
        const where = `${state.what} at ${width}`;
        assert.deepEqual(seen.present, CROWDED_FIGURES, where);
        assert.deepEqual(seen.crowded, [], where);
        assert.deepEqual(seen.pastContentBox, [], where);
        assert.deepEqual(seen.pastDashes, [], where);
        assert.deepEqual(seen.overlapsMark, [], where);
        assert.equal(seen.scrollWidth, seen.clientWidth, where);
        assert.ok((seen.depthClearance ?? 0) >= MIN_DEPTH_CLEARANCE, `${where}: depth ink ends ${seen.depthClearance} px above the marks`);
        assert.deepEqual(seen.sizes['.bleed'], [MARK_SIDE, MARK_SIDE], where);
        assert.deepEqual(seen.sizes['.pus'], [MARK_SIDE, MARK_SIDE], where);
        assertMarksPlaced(seen, where);
        if (!state.held) saved.set(width, seen);
        else assert.deepEqual(seen.boxes, saved.get(width)?.boxes, `${where}: a held cell draws its figures where the saved cell does`);
      }
    }
  });
}

const ROW_FROM = 3;
const ROW_TO = 25;
const ROW_MARGIN = 2;
const THREE_BANDS = /^F*I+F+I+F+I+F*$/;

async function rowProfile(testId: string): Promise<string> {
  const palette = await ownPalette(testId);
  const shot = await shotAtScale([testId]);
  const frame = anchored(shot.picture, shot.frames.get(testId) as Frame, palette);
  let profile = '';
  for (let y = frame.top + ROW_FROM * SCALE; y < frame.top + ROW_TO * SCALE; y += 1) {
    let inked = false;
    for (let x = frame.left + ROW_MARGIN * SCALE; x < frame.right - ROW_MARGIN * SCALE; x += 1) {
      if (!sameColour(shot.picture.at(x, y), palette.surface)) inked = true;
    }
    profile += inked ? 'I' : 'F';
  }
  return profile;
}

test('the rows of a cell with a two-digit depth, bleeding, suppuration and furcation hold the site letter, the depth and the marks as three bands with a clear pixel row between each, saved and held, at 1280, 980 and 800 wide', async () => {
  await recordCrowdedCell();
  if (await onCell()) await leaveGrid();
  for (const held of [false, true]) {
    if (held) {
      await holdBleedOnCrowdedCell();
      await leaveGrid();
    }
    for (const width of FIGURE_FITS_AT) {
      await page.setViewport(width, VIEWPORT_HEIGHT);
      const profile = await rowProfile(CROWDED_TEST_ID);
      assert.match(profile, THREE_BANDS, `${held ? 'held' : 'saved'} at ${width}: ${profile}`);
    }
  }
});

const PRINT_HELD_WIDTHS = [980, 1280];
const PRINT_ALERT_BORDER = 2;

for (const furcation of FURCATION_DIGITS) {
  test(`under the print rules a held alert cell with furcation ${furcation}, suppuration and bleeding ends its marks above its pending dashes at 980 and 1280 wide`, async () => {
    await recordCrowdedCell(furcation);
    await holdBleedOnCrowdedCell();
    await leaveGrid();
    for (const width of PRINT_HELD_WIDTHS) {
      await page.setViewport(width, VIEWPORT_HEIGHT);
      const seen = await lookUnderPrint(CROWDED_TEST_ID);
      const where = `held alert cell under print at ${width}`;
      assert.equal(seen.markStyle, 'dashed', where);
      assert.equal(seen.markWidth, '2px', where);
      assert.equal(seen.placement.dashesTop, seen.height - PRINT_ALERT_BORDER - 2, where);
      assert.deepEqual(seen.present, CROWDED_FIGURES, where);
      assert.deepEqual(seen.crowded, [], where);
      assert.deepEqual(seen.pastContentBox, [], where);
      assert.deepEqual(seen.pastDashes, [], where);
      assert.deepEqual(seen.overlapsMark, [], where);
      assert.ok((seen.placement.dotsBottom ?? NaN) <= seen.placement.dashesTop, `${where}: the dots end at ${seen.placement.dotsBottom}, the dashes start at ${seen.placement.dashesTop}`);
      assert.ok((seen.depthClearance ?? 0) >= MIN_DEPTH_CLEARANCE, `${where}: depth ink ends ${seen.depthClearance} px above the marks`);
      assert.deepEqual(seen.sizes['.bleed'], [MARK_SIDE, MARK_SIDE], where);
      assert.deepEqual(seen.sizes['.pus'], [MARK_SIDE, MARK_SIDE], where);
      assertMarksPlaced(seen, where);
    }
  });
}

test('the CAL row is worked out from the depth a pending cell shows, then from the saved one once acknowledged', async () => {
  await openPerio();
  await postCommand({
    command: 'record_perio_readings',
    input: { chart_id: chartId, exam_on: await today(), entries: [{ teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 2, bleeding: null, recession_mm: 1 }] },
  });
  await reloadIntoPerio(page);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '2');
  await expect(page.getByTestId('perio-cal-3-DB')).toHaveText('3');
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('6');
  await expectPendingCells(['perio-site-3-DB']);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '6');
  await expect(page.getByTestId('perio-cal-3-DB')).toHaveText('7');
  await clearRules();
  await page.press('4');
  await expectPendingCells([]);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '6');
  await expect(page.getByTestId('perio-cal-3-DB')).toHaveText('7');
});

const SEND_OR_DISCARD = 'Send or discard the unsaved readings first (Ctrl+Space r u).';
const DISCARD_TWO = `Discard 2 unsaved readings for ${PATIENT}? The first may already be saved; the chart is read again.`;
const SIGNED_OUT_ONE = 'Signed out. 1 reading is not saved and stays on the grid: note it, then Ctrl+Space r u to sign in again.';
const GUARDED_LINE = '9 mb 2';
const SAVED_DEPTH = 2;
const PENDING_DEPTH = 6;
const SIGNED_OUT_RULE = [
  { method: 'POST', urlIncludes: '/commands', respond: { status: 401, body: { error: 'unauthenticated', message: null } } },
];

async function expireSession(): Promise<void> {
  await page.setFetchRules([
    ...SIGNED_OUT_RULE,
    { method: 'GET', urlIncludes: '/api/session', respond: { status: 401, body: { error: 'unauthenticated', message: null } } },
  ]);
}

async function openUnsavedMenu(): Promise<void> {
  await openRecordMenu();
  await expect(page.getByTestId('menu-row-record.unsaved')).toBeVisible();
  await page.press('u');
  await expect(page.getByTestId('menu-title')).toHaveText('Unsaved readings');
}

async function unsavedRows(): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll('[data-testid^="menu-row-record.unsaved."] .label')].map((element) => (element.textContent ?? '').trim()),
  );
}

async function openRecordMenu(): Promise<void> {
  if (await onCell()) await page.press('Escape');
  for (const key of ['Control+Space', 'r']) await page.press(key);
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
}

async function holdTwoReadings(): Promise<void> {
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
}

async function saveReadingAndReopen(tooth: number, site: string, depth: number): Promise<void> {
  await postCommand({
    command: 'record_perio_readings',
    input: { chart_id: chartId, exam_on: await today(), entries: [{ teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: depth, bleeding: null }] },
  });
  await reloadIntoPerio(page);
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toHaveAttribute('data-depth', String(depth));
}

async function selectCell(tooth: number, site: string): Promise<void> {
  const target = `perio-site-${tooth}-${site}`;
  const cell = page.getByTestId(target);
  if (!(await onCell())) {
    await page.press('Enter');
    await expect(page.locator('[data-testid^="perio-site-"]:focus')).toHaveCount(1);
  }
  for (let guard = 0; guard < 60; guard += 1) {
    const current = await focusedTestId();
    if (current === target) break;
    await stepPerioFocus('ArrowRight', current);
  }
  await page.press('Enter');
  await expect(cell).toHaveAttribute('aria-pressed', 'true');
}

test('r u is not offered while no reading is unsent or one is in flight, and is offered once readings are held', async () => {
  await openPerio();
  await openRecordMenu();
  await expect(page.getByTestId('menu-row-record.finish')).toBeVisible();
  await expect(page.getByTestId('menu-row-record.unsaved')).toHaveCount(0);
  await page.press('Escape');
  await page.press('Escape');
  await startAt(3, 'DB');
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true, skipBodyIncludes: '"undo"' }]);
  await page.press('3');
  await expectPendingCells(['perio-site-3-DB']);
  await openRecordMenu();
  await expect(page.getByTestId('menu-row-record.finish')).toBeVisible();
  await expect(page.getByTestId('menu-row-record.unsaved')).toHaveCount(0);
  await page.press('Escape');
  await page.press('Escape');
  await page.releaseHold();
  await expectPendingCells([]);
  await startAt(4, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await openRecordMenu();
  await expect(page.getByTestId('menu-row-record.unsaved')).toBeVisible();
});

test('r u s sends every held reading again with its own first key and body, in order, and the notice, the marks and the leave warning go', async () => {
  await openPerio();
  await holdTwoReadings();
  const heldPosts = (await commandPostsSince(page, 0)).filter((post) => !post.ok);
  assert.equal(new Set(heldPosts.map(keyOf)).size, 1);
  await clearRules();
  const cursor = await page.fetchCursor();
  await openUnsavedMenu();
  assert.deepEqual(await unsavedRows(), ['Send again', 'Discard']);
  await page.press('s');
  const sent = await waitForCommands(page, cursor, 2);
  assert.deepEqual(sent.map(postedDepths), [[3], [4]]);
  assert.equal(keyOf(sent[0]), keyOf(heldPosts[0]));
  assert.equal(sent[0].requestBody, heldPosts[0].requestBody);
  assert.notEqual(keyOf(sent[1]), keyOf(sent[0]));
  assert.equal(sent.every((post) => post.ok), true);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expectPendingCells([]);
  await expectUnloadPrevented(false);
  assert.deepEqual(await depths(), [
    [3, 'B', 4],
    [3, 'DB', 3],
  ]);
});

test('r u s while the connection is still down keeps every reading held and sends the head again under the same key and body', async () => {
  await openPerio();
  await holdTwoReadings();
  const before = (await commandPostsSince(page, 0)).filter((post) => !post.ok);
  const cursor = await page.fetchCursor();
  await openUnsavedMenu();
  await page.press('s');
  const again = await waitForCommands(page, cursor, 1);
  assert.equal(again.length, 1);
  assert.equal(keyOf(again[0]), keyOf(before[0]));
  assert.equal(again[0].requestBody, before[0].requestBody);
  assert.equal(again[0].ok, false);
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  await expectUnloadPrevented(true);
  assert.deepEqual(await depths(), []);
  await openUnsavedMenu();
  assert.deepEqual(await unsavedRows(), ['Send again', 'Discard']);
});

test('a typed line waiting behind a resend that fails again is put back in the input and not posted', async () => {
  await openPerio();
  await holdTwoReadings();
  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true, respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  await openUnsavedMenu();
  await page.press('s');
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), TYPED_LINE);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Waiting…');
  await page.releaseHold();
  await expect(page.getByTestId('quick-line')).toHaveValue(TYPED_LINE);
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await delay(300);
  const posts = await commandPostsSince(page, cursor);
  assert.equal(posts.length, 1);
  assert.deepEqual(postedDepths(posts[0]), [3]);
  assert.deepEqual(await depths(), []);
});

test('r u d asks to confirm with the count and patient, and Escape at the confirm keeps every reading held and posts nothing', async () => {
  await openPerio();
  await holdTwoReadings();
  const cursor = await page.fetchCursor();
  await openUnsavedMenu();
  await page.press('d');
  await expect(page.getByTestId('menu-title')).toHaveText('Discard readings');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(DISCARD_TWO);
  await page.press('Escape');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  await expectUnloadPrevented(true);
  await assertNoCommandPosts(page, cursor);
});

test('r u d after the confirm empties the queue, reads the chart again, and the cells show the values the server holds', async () => {
  await openPerio();
  await saveReadingAndReopen(3, 'DB', SAVED_DEPTH);
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press(String(PENDING_DEPTH));
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', String(PENDING_DEPTH));
  const cursor = await page.fetchCursor();
  await openUnsavedMenu();
  await page.press('d');
  await confirmWithY(page, 'Discard readings', DISCARD_TWO);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expectPendingCells([]);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', String(SAVED_DEPTH));
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '');
  const reads = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes(`/charts/${chartId}`));
  assert.ok(reads.length > 0);
  await expectUnloadPrevented(false);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.deepEqual(await depths(), [[3, 'DB', SAVED_DEPTH]]);
});

test('r u d after the confirm clears the notice in the quick-line bar while the refused line stays in the input', async () => {
  await openPerio();
  await holdTwoReadings();
  await openQuickLine();
  await typeIntoFocused(page, page.getByTestId('quick-line'), GUARDED_LINE);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-error')).toHaveText(SEND_OR_DISCARD);
  await openUnsavedMenu();
  await page.press('d');
  await confirmWithY(page, 'Discard readings', DISCARD_TWO);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue(GUARDED_LINE);
});

const UNLOAD_LOG = '__abUnloadPrevented';

async function recordUnloadAnswers(): Promise<void> {
  await page.evalScript(`(() => {
    sessionStorage.removeItem(${JSON.stringify(UNLOAD_LOG)});
    window.addEventListener('beforeunload', (event) => {
      const seen = JSON.parse(sessionStorage.getItem(${JSON.stringify(UNLOAD_LOG)}) || '[]');
      seen.push(event.defaultPrevented);
      sessionStorage.setItem(${JSON.stringify(UNLOAD_LOG)}, JSON.stringify(seen));
    });
    return true;
  })()`);
}

const POSTS_LOG = '__abPostsAtUnload';

async function recordCommandPostsAtUnload(): Promise<void> {
  await page.evalScript(`(() => {
    sessionStorage.removeItem(${JSON.stringify(POSTS_LOG)});
    const from = globalThis.__abFetchLog.length;
    window.addEventListener('pagehide', () => {
      const posts = globalThis.__abFetchLog.slice(from).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands')).map((entry) => entry.url);
      sessionStorage.setItem(${JSON.stringify(POSTS_LOG)}, JSON.stringify(posts));
    });
    return true;
  })()`);
}

async function commandPostsBeforeUnload(): Promise<string[]> {
  const raw = (await page.evalScript(`sessionStorage.getItem(${JSON.stringify(POSTS_LOG)}) || 'missing'`)).result;
  assert.notEqual(raw, 'missing');
  return JSON.parse(String(raw)) as string[];
}

async function unloadAnswers(): Promise<boolean[]> {
  const raw = (await page.evalScript(`sessionStorage.getItem(${JSON.stringify(UNLOAD_LOG)}) || '[]'`)).result;
  return JSON.parse(String(raw)) as boolean[];
}

test('Sign in again with readings held reloads to the sign-in screen without the leave warning', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(SIGNED_OUT_RULE);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(SIGNED_OUT_ONE);
  await openUnsavedMenu();
  await expireSession();
  await recordUnloadAnswers();
  await page.press('i');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  assert.deepEqual(await unloadAnswers(), [false]);
});

test('a 401 on a chart read with readings held reloads to the sign-in screen without the leave warning', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await page.setFetchRules([
    ...NETWORK_DOWN,
    { method: 'GET', urlIncludes: `/api/charts/${chartId}/entries`, respond: { status: 401, body: { error: 'unauthenticated', message: null } } },
    { method: 'GET', urlIncludes: '/api/session', respond: { status: 401, body: { error: 'unauthenticated', message: null } } },
  ]);
  await recordUnloadAnswers();
  await pressSequence(page, ['Control+Space', 'p', 'c']);
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  assert.deepEqual(await unloadAnswers(), [false]);
});

test('an ordinary reload with readings held is still stopped by the leave warning', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await recordUnloadAnswers();
  await page.evalScript('location.reload()');
  await expect(page.getByTestId('chart')).toBeVisible();
  assert.deepEqual(await unloadAnswers(), [true]);
});

test('after a signed-out answer r u offers only Sign in again, and it drops the readings and shows the sign-in screen without posting', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.setFetchRules(SIGNED_OUT_RULE);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(SIGNED_OUT_ONE);
  await expectPendingCells(['perio-site-3-DB']);
  await openUnsavedMenu();
  assert.deepEqual(await unsavedRows(), ['Sign in again']);
  await expireSession();
  await recordCommandPostsAtUnload();
  await page.press('i');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  assert.deepEqual(await commandPostsBeforeUnload(), []);
  await clearRules();
  assert.deepEqual(await depths(), []);
});

test('opening the open chart again from the menu while readings are held reads the chart, keeps the readings held and the pending cells drawn, and posts nothing', async () => {
  await openPerio();
  await holdTwoReadings();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'c']);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.ok((await page.fetchLog()).slice(cursor).some((logged) => logged.method === 'GET' && logged.url.includes(`/api/charts/${chartId}/entries`)));
  await untilRequestsSettle(page);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '3');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '4');
  await expectUnloadPrevented(true);
});

test('while readings are held a typed perio line is refused with the send or discard sentence, stays in the input and posts nothing', async () => {
  await openPerio();
  await holdTwoReadings();
  const cursor = await page.fetchCursor();
  await openQuickLine();
  await typeIntoFocused(page, page.getByTestId('quick-line'), GUARDED_LINE);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-error')).toHaveText(SEND_OR_DISCARD);
  await expect(page.getByTestId('quick-line')).toHaveValue(GUARDED_LINE);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`2 readings not saved. ${KEEP_PROBING_MANY}`);
});

test('while readings are held Delete on a saved site shows the send or discard sentence, keeps the site selected and focused, and posts nothing', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdTwoReadings();
  await selectCell(14, 'MB');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  await expect(page.getByTestId('perio-site-14-MB')).toBeFocused();
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'true');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(SAVED_DEPTH));
});

test('while readings are held Delete on a selection of a pending site and a saved site shows the send or discard sentence, since the no-reading refusal for the pending site would not stand after sending', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdTwoReadings();
  await page.press('ArrowLeft');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-pressed', 'true');
  await selectCell(14, 'MB');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  await expect(page.getByTestId('perio-site-14-MB')).toBeFocused();
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'true');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(SAVED_DEPTH));
});

it('while readings are held the cell menu Undo on a saved site shows the send or discard sentence and posts nothing', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await ensureNoSavedExams();
    await openChartAsClinician(page, PATIENT);
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
    await holdTwoReadings();
    await page.press('Escape');
    const cursor = await page.fetchCursor();
    await page.getByTestId('perio-site-14-MB').click({ button: 'right' });
    await expect(page.locator('[data-testid="context-row"] .label').nth(0)).toHaveText('Undo');
    await page.press('Enter');
    await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
    await delay(300);
    await assertNoCommandPosts(page, cursor);
    await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(SAVED_DEPTH));
  } finally {
    await clearRules();
    await markEveryExamInError();
  }
});

test('while readings are held r s Finish exam shows the send or discard sentence, leaves the exam open and posts nothing', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdTwoReadings();
  const cursor = await page.fetchCursor();
  await openRecordMenu();
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.deepEqual((await exams()).filter((row) => row.status !== 'entered_in_error').map((row) => row.status), ['recorded']);
});

test('while readings are signed out r s Finish exam shows the signed out sentence, since there is nothing to send or discard', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await startAt(3, 'DB');
  await page.setFetchRules(SIGNED_OUT_RULE);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(SIGNED_OUT_ONE);
  const cursor = await page.fetchCursor();
  await openRecordMenu();
  await page.press('s');
  await expect(page.getByTestId('chart-status')).toHaveText(SIGNED_OUT_ONE);
  await assertNoCommandPosts(page, cursor);
  assert.deepEqual((await exams()).filter((row) => row.status !== 'entered_in_error').map((row) => row.status), ['recorded']);
});

testUndoing('while readings are held Ctrl+Z still undoes a chart entry that is not a perio reading', async () => {
  await openPerio();
  await page.press('p');
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await openQuickLine();
  await typeIntoFocused(page, page.getByTestId('quick-line'), '28 missing');
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await untilRequestsSettle(page);
  await page.press('Escape');
  await page.press('Escape');
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await startAt(3, 'DB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  const cursor = await page.fetchCursor();
  await page.press('Escape');
  await page.pressUndo();
  const undone = await waitForCommands(page, cursor, 1);
  assert.equal(undone[0].requestBody.includes('"command":"undo"'), true);
  assert.equal(undone[0].ok, true);
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await expectPendingCells(['perio-site-3-DB']);
});

test('while readings are held Ctrl+Z of the last perio reading is refused with the send or discard sentence and posts nothing', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.press('3');
  await expect(page.getByTestId('perio-site-3-B')).toBeFocused();
  await expectPendingCells([]);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '3');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('4');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  const cursor = await page.fetchCursor();
  await page.press('Escape');
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveText(SEND_OR_DISCARD);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.deepEqual(await depths(), [[3, 'DB', 3]]);
});

test('a bleeding mark discarded with the unsaved readings is forgotten, so the next b at that site marks it instead of clearing it', async () => {
  await openPerio();
  await startAt(3, 'DB');
  await page.press('3');
  await expect(page.getByTestId('perio-site-3-B')).toBeFocused();
  await expectPendingCells([]);
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('b');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(`1 reading not saved. ${KEEP_PROBING_ONE}`);
  await openUnsavedMenu();
  await page.press('d');
  await confirmWithY(page, 'Discard readings', `Discard 1 unsaved reading for ${PATIENT}? It may already be saved; the chart is read again.`);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await clearRules();
  await startAt(3, 'DB');
  await page.press('3');
  await expect(page.getByTestId('perio-site-3-B')).toBeFocused();
  await expectPendingCells([]);
  const cursor = await page.fetchCursor();
  await page.press('b');
  const [post] = await waitForCommands(page, cursor, 1);
  assert.equal(requestJson<{ commands: Array<{ input: { entries: Array<{ bleeding: boolean }> } }> }>(post).commands[0].input.entries[0].bleeding, true);
});

const EARLIER_EXAM_DAYS_BEFORE = 6;
const CARRIED_DEPTH = 5;
const DISCARD_ONE = `Discard 1 unsaved reading for ${PATIENT}? It may already be saved; the chart is read again.`;
const HELD_STATES = [
  { name: 'with no answer', rules: NETWORK_DOWN, sentence: SEND_OR_DISCARD, notice: `1 reading not saved. ${KEEP_PROBING_ONE}` },
  { name: 'signed out', rules: SIGNED_OUT_RULE, sentence: SIGNED_OUT_ONE, notice: SIGNED_OUT_ONE },
];

type HeldState = (typeof HELD_STATES)[number];

async function holdOne(held: HeldState): Promise<void> {
  await startAt(3, 'DB');
  await page.setFetchRules(held.rules);
  await page.press('3');
  await expect(page.getByTestId('probe-unsaved')).toHaveText(held.notice);
  await expectPendingCells(['perio-site-3-DB']);
}

async function recordEarlierExam(): Promise<void> {
  await recordExamOn(EARLIER_EXAM_DAYS_BEFORE, [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: CARRIED_DEPTH, bleeding: null }]);
  await reloadIntoPerio(page);
}

async function recordKey(key: string): Promise<void> {
  for (const step of ['Control+Space', 'r', key]) await page.press(step);
}

async function discardHeld(): Promise<void> {
  await openUnsavedMenu();
  await page.press('d');
  await confirmWithY(page, 'Discard readings', DISCARD_ONE);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await untilRequestsSettle(page);
}

async function expectRefusedAndUntouched(sentence: string, cursor: number): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveText(sentence);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expectPendingCells(['perio-site-3-DB']);
}

for (const held of HELD_STATES) {
  test(`r t Carry forward is refused while a reading is held ${held.name}, since the carry would start an exam the held reading may already have started`, async () => {
    await openPerio();
    await recordEarlierExam();
    await holdOne(held);
    const cursor = await page.fetchCursor();
    await recordKey('t');
    await expectRefusedAndUntouched(held.sentence, cursor);
    await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
  });

  test(`r v Revise is refused while a reading is held ${held.name}, since the held reading would be sent over the revised value`, async () => {
    await openPerio();
    await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
    await holdOne(held);
    await selectCell(14, 'MB');
    const cursor = await page.fetchCursor();
    await recordKey('v');
    await expectRefusedAndUntouched(held.sentence, cursor);
    await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(SAVED_DEPTH));
  });

  test(`r x Exam entered in error is refused while a reading is held ${held.name}, since the resend would be refused and the reading lost`, async () => {
    await openPerio();
    await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
    await holdOne(held);
    const cursor = await page.fetchCursor();
    await recordKey('x');
    await expectRefusedAndUntouched(held.sentence, cursor);
    assert.deepEqual((await exams()).filter((row) => row.status !== 'entered_in_error').map((row) => row.status), ['recorded']);
  });
}

test('r t Carry forward asks to confirm again once the held reading is discarded', async () => {
  await openPerio();
  await recordEarlierExam();
  await holdOne(HELD_STATES[0]);
  await discardHeld();
  await recordKey('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Carry forward');
  await page.press('Escape');
});

test('r v Revise asks for the corrected values again once the held reading is discarded', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdOne(HELD_STATES[0]);
  await selectCell(14, 'MB');
  await discardHeld();
  await selectCell(14, 'MB');
  await recordKey('v');
  await expect(page.getByTestId('menu-title')).toHaveText('Corrected values');
  await page.press('Escape');
});

test('r x Exam entered in error asks for the reason again once the held reading is discarded', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdOne(HELD_STATES[0]);
  await discardHeld();
  await recordKey('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason');
  await page.press('Escape');
});

async function printKeys(): Promise<void> {
  for (const step of ['Control+Space', 'v', 'x']) await page.press(step);
}

async function printedCount(): Promise<number> {
  return (await page.evalScript('globalThis.__printed')).result as number;
}

async function waitForPrinted(expected: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await printedCount()) === expected) return;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(await printedCount(), expected);
}

for (const held of HELD_STATES) {
  test(`v x Print exam report is refused while a reading is held ${held.name}, since the page would print the pending mark and an unsaved figure`, async () => {
    await openPerio();
    await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
    await page.evalScript(COUNT_PRINTS);
    await holdOne(held);
    const cursor = await page.fetchCursor();
    await printKeys();
    await expectRefusedAndUntouched(held.sentence, cursor);
    assert.equal(await printedCount(), 0);
  });
}

async function sendHeld(): Promise<void> {
  await clearRules();
  await openUnsavedMenu();
  await page.press('s');
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
}

test('r t Carry forward is listed while a reading is held and gone once the send has started today exam, which is the reason the held refusal exists', async () => {
  await openPerio();
  await recordEarlierExam();
  await holdOne(HELD_STATES[0]);
  await openRecordMenu();
  await expect(page.getByTestId('menu-row-record.carry')).toBeVisible();
  await page.press('Escape');
  await sendHeld();
  await openRecordMenu();
  await expect(page.getByTestId('menu-row-record.carry')).toHaveCount(0);
  await page.press('Escape');
});

test('r v Revise asks for the corrected values again once the held reading is sent', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdOne(HELD_STATES[0]);
  await sendHeld();
  await selectCell(14, 'MB');
  await recordKey('v');
  await expect(page.getByTestId('menu-title')).toHaveText('Corrected values');
  await page.press('Escape');
});

test('v x Print exam report is refused while a reading is being sent, and prints once it is saved', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await page.evalScript(COUNT_PRINTS);
  await startAt(3, 'DB');
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true }]);
  await page.press('3');
  await expectPendingCells(['perio-site-3-DB']);
  const cursor = await page.fetchCursor();
  await printKeys();
  await expect(page.getByTestId('chart-status')).toHaveText('Wait for the readings to be saved.');
  assert.equal(await printedCount(), 0);
  await assertNoCommandPosts(page, cursor);
  await page.releaseHold();
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  await printKeys();
  await waitForPrinted(1);
});

test('v x Print exam report prints once the held reading is sent', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await page.evalScript(COUNT_PRINTS);
  await holdOne(HELD_STATES[0]);
  await printKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  await sendHeld();
  await printKeys();
  await waitForPrinted(1);
});

test('v x Print exam report prints once the held reading is discarded, with no pending mark left', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await page.evalScript(COUNT_PRINTS);
  await holdOne(HELD_STATES[0]);
  await printKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  assert.equal(await printedCount(), 0);
  await discardHeld();
  await clearRules();
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  await printKeys();
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await waitForPrinted(1);
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
});

test('r x Exam entered in error asks for the reason again once the held reading is sent', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdOne(HELD_STATES[0]);
  await sendHeld();
  await recordKey('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Reason');
  await page.press('Escape');
});

test('while a reading is held signed out Ctrl+Z of a carry-forward is refused with the signed out sentence and posts nothing', async () => {
  await openPerio();
  await recordEarlierExam();
  await recordKey('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Carry forward');
  await page.press('y');
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await holdOne(HELD_STATES[1]);
  const cursor = await page.fetchCursor();
  await page.press('Escape');
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveText(SIGNED_OUT_ONE);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
});

test('while a reading is held Ctrl+Z of a carry-forward is refused with the send or discard sentence, since undoing it would enter the exam in error under the held reading', async () => {
  await openPerio();
  await recordEarlierExam();
  await recordKey('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Carry forward');
  await page.press('y');
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await holdOne(HELD_STATES[0]);
  const cursor = await page.fetchCursor();
  await page.press('Escape');
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveText(SEND_OR_DISCARD);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
});

test('after Sign in again and reopening the chart no unsaved notice, pending cell or post is left from the dropped readings', async () => {
  await openPerio();
  await holdOne(HELD_STATES[1]);
  await openUnsavedMenu();
  await expireSession();
  await recordCommandPostsAtUnload();
  await page.press('i');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  assert.deepEqual(await commandPostsBeforeUnload(), []);
  await clearRules();
  await signInClinician(page);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expectPendingCells([]);
  await expectUnloadPrevented(false);
  await delay(300);
  await assertNoCommandPosts(page, 0);
  assert.deepEqual(await depths(), []);
});

test('while readings are held Delete on a selection of only pending sites shows the send or discard sentence and keeps the selection, where it used to return without a word', async () => {
  await openPerio();
  await holdTwoReadings();
  await page.press('ArrowLeft');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-pressed', 'true');
  await page.press('ArrowLeft');
  await expect(page.getByTestId('perio-site-3-DB')).toBeFocused();
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'true');
  await expectPendingCells(['perio-site-3-DB', 'perio-site-3-B']);
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'true');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.deepEqual(await depths(), []);
});

test('while a carried site is held pending Delete on it shows the send or discard sentence, not the carried-values refusal, since the held reading would replace the carried value', async () => {
  await openPerio();
  await recordEarlierExam();
  await recordKey('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Carry forward');
  await page.press('y');
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
  await startAt(14, 'MB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('6');
  await expectPendingCells(['perio-site-14-MB']);
  await focusByArrows('perio-site-14-MB');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'true');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(SEND_OR_DISCARD);
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'true');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
});

test('while readings are held Delete on a carried site shows the carried-values refusal, which would still stand after sending, not the send or discard sentence', async () => {
  await openPerio();
  await recordEarlierExam();
  await recordKey('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Carry forward');
  await page.press('y');
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
  await holdOne(HELD_STATES[0]);
  await selectCell(14, 'MB');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText('Carried values are not entries. Record a reading to replace them.');
  await expect(page.getByTestId('perio-site-14-MB')).toBeFocused();
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'true');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
});

it('while comparing with readings held the cell menu Undo shows the Compare sentence, not the send or discard sentence', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await ensureNoSavedExams();
    await openChartAsClinician(page, PATIENT);
    await page.getByTestId('perio-tab').click();
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    const previousId = await recordExamOn(EARLIER_EXAM_DAYS_BEFORE, [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: CARRIED_DEPTH, bleeding: null }]);
    const previousOn = (await exams()).find((row) => row.id === previousId)?.exam_on ?? '';
    await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
    await holdOne(HELD_STATES[0]);
    await page.press('Escape');
    for (const key of ['Control+Space', 'v', 'm']) await page.press(key);
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', 'true');
    const cursor = await page.fetchCursor();
    await page.getByTestId('perio-site-14-MB').click({ button: 'right' });
    await expect(page.locator('[data-testid="context-row"] .label').nth(0)).toHaveText('Undo');
    await page.press('Enter');
    await expect(page.getByTestId('chart-status')).toHaveText(`Comparing with the ${shortDate(previousOn)} exam. Turn Compare off to enter readings.`);
    await delay(300);
    await assertNoCommandPosts(page, cursor);
  } finally {
    await clearRules();
    await markEveryExamInError();
  }
});

test('while comparing, a cell with a held reading keeps its Compare label and adds not saved yet, so a reader of labels knows the reading is not on the server', async () => {
  await openPerio();
  const previousId = await recordExamOn(EARLIER_EXAM_DAYS_BEFORE, [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: CARRIED_DEPTH, bleeding: null }]);
  const previousOn = (await exams()).find((row) => row.id === previousId)?.exam_on ?? '';
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await startAt(14, 'MB');
  await page.setFetchRules(NETWORK_DOWN);
  await page.press('6');
  await expectPendingCells(['perio-site-14-MB']);
  await page.press('Escape');
  for (const key of ['Control+Space', 'v', 'm']) await page.press(key);
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', 'true');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute(
    'aria-label',
    `Tooth 14 MB, probing depth ${CARRIED_DEPTH} mm on ${shortDate(previousOn)}, ${SAVED_DEPTH} mm on ${shortDate(await today())}, change −3 mm, not saved yet`,
  );
});

test('leaving the chart with readings held and opening it again shows no pending cell, since the held readings are lost with the chart', async () => {
  await openPerio();
  await holdOne(HELD_STATES[0]);
  await page.press('Escape');
  await page.evaluate(() => {
    window.location.hash = '';
  });
  await expect(page.getByTestId('chart')).toHaveCount(0);
  await page.evaluate(() => {
    window.history.back();
  });
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expectPendingCells([]);
  await expect(page.getByTestId('probe-unsaved')).toHaveCount(0);
  await expectUnloadPrevented(false);
});

test('while readings are held Delete on a finished past exam shows that the exam is finished, which would still stand after sending, not the send or discard sentence', async () => {
  await openPerio();
  const finishedId = await recordExamOn(PAST_EXAM_DAYS_BEFORE, [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: SAVED_DEPTH, bleeding: null }]);
  await postCommand({ command: 'finish_perio_exam', exam_id: finishedId, acknowledge_incomplete: true });
  await reloadIntoPerio(page);
  await holdOne(HELD_STATES[0]);
  await chooseExam('1');
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-readonly', 'true');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(SAVED_DEPTH));
  await selectCell(14, 'MB');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(FINISHED_SENTENCE);
  await expect(page.getByTestId('perio-site-14-MB')).toBeFocused();
  await delay(300);
  await assertNoCommandPosts(page, cursor);
});

test('on a past date with readings held r x shows the read-only line, not the send or discard sentence', async () => {
  await openPerio();
  await saveReadingAndReopen(14, 'MB', SAVED_DEPTH);
  await holdOne(HELD_STATES[0]);
  if (await onCell()) await leaveGrid();
  await page.press('[');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  const earlier = (await page.getByTestId('chart-history').attribute('data-date')) ?? '';
  const cursor = await page.fetchCursor();
  await recordKey('x');
  await expect(page.getByTestId('chart-status')).toHaveText(`Viewing ${longDate(earlier)} · read-only`);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
});
