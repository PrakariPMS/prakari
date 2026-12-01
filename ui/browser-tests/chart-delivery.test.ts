import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';
import type { ChartEntryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { assertNoCommandPosts, chartIdOf, commandIdsOf, delay, openChart, openChartAsClinician, pageJson, requestJson, settleAndUndo, signInClinician, waitForCommands } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { isApplePlatform, undoKeyLabel } from '../src/lib/undoKey.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-chart-delivery', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => { await page.reset(); });
after(async () => { await page.close(); });
const test = bindKeyboardTests(page);

async function entries(): Promise<ChartEntryPayload[]> {
  const result = await pageJson(page, `/api/charts/${await chartIdOf(page)}/entries`);
  assert.equal(result.ok, true);
  return result.body as ChartEntryPayload[];
}

async function prepare(): Promise<number> {
  await signInClinician(page);
  const visit = (await liveBook(page)).appointments.find((visit) => visit.chart_id);
  assert.ok(visit);
  await openChart(page, visit.chart_id);
  const current = await entries();
  const tooth = Array.from({ length: 32 }, (_, index) => index + 1).find((tooth) => !current.some((entry) => entry.tooth === String(tooth)));
  assert.ok(tooth);
  await page.startKeyboardOnly();
  await page.press('Space');
  return tooth;
}

async function enter(tooth: number): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('quick-line'), `m ${tooth}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`Missing #${tooth}`);
  await page.press('Enter');
}

async function oneEntry(tooth: number): Promise<void> {
  assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth)).length, 1);
  await expect(page.getByTestId(`tooth-${tooth}`)).toContainText('MISS');
}

const NO_ANSWER_SEND = 'The server did not answer, so this entry may not be saved. Send it again.';

async function undoKey(): Promise<string> {
  const source = await page.evaluate(() => ({
    platform: navigator.platform,
    userAgentData: (navigator as { userAgentData?: { platform?: string } }).userAgentData,
  }));
  return undoKeyLabel(isApplePlatform(source));
}

async function serverErrorUndo(): Promise<string> {
  return `The server had an error, so the undo may not have gone through. Press ${await undoKey()} to undo again.`;
}

const RELOAD_FAILED_SENTENCE =
  'The chart could not be read again, so what it shows may be out of date. Reopen the chart to read it again.';

async function oneEntryGone(tooth: number): Promise<void> {
  assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth) && entry.status !== 'undone').length, 0);
}

async function undoRecorded(cursor: number): Promise<void> {
  const [post] = await waitForCommands(page, cursor, 1);
  await undoIds(commandIdsOf(post));
}

async function undoIds(ids: string[]): Promise<void> {
  const commands = ids.map((id) => ({ command: 'undo', undone_command_id: id, reason: 'test cleanup' }));
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands },
  });
  assert.equal(response.ok, true);
}

async function failReload(): Promise<void> {
  await page.setFetchRules([{ method: 'GET', urlIncludes: '/entries', respond: internalError() }]);
}

async function assertReloadFailure(tooth: number): Promise<void> {
  await expect(page.getByTestId('quick-line')).toHaveCount(1);
  await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Missing #${tooth} · Ctrl+Z Undo`);
  await expect(page.getByTestId('chart-undo')).toHaveText('Ctrl+Z Undo');
  await page.waitUntilAll([`document.body.textContent.includes('The chart could not be loaded.')`], 'reload failure');
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
  await expect(page.getByTestId('quick-line-error')).not.toContainText('internal');
}

test('a dropped committed response retries with the same key and shows exactly one entry', async () => {
  const tooth = await prepare();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', dropFirstResponse: true, skipBodyIncludes: '"undo"' }]);
  const cursor = await page.fetchCursor();
  await enter(tooth);
  await expect(page.getByTestId('quick-line-error')).toHaveText(NO_ANSWER_SEND);
  await expect(page.getByTestId('quick-line')).toHaveValue(`m ${tooth}`);
  await page.press('Enter');
  const posts = await waitForCommands(page, cursor, 2);
  const keys = posts.map((post) => requestJson<{ idempotency_key: string }>(post).idempotency_key);
  assert.equal(typeof keys[0], 'string');
  assert.ok(keys[0].length > 0);
  assert.equal(keys[1], keys[0]);
  await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Missing #${tooth} · Ctrl+Z Undo`);
  await oneEntry(tooth);
});

test('a committed post with a failed reload keeps its toast and Undo and Ctrl-Z retracts the entry', async () => {
  const tooth = await prepare();
  await failReload();
  await enter(tooth);
  await assertReloadFailure(tooth);
  await page.setFetchRules([]);
  const cursor = await page.fetchCursor();
  await page.press('Escape');
  await page.press('Escape');
  await page.pressUndo();
  const [undo] = await waitForCommands(page, cursor, 1);
  assert.equal(requestJson<{ commands: Array<{ command: string }> }>(undo).commands[0].command, 'undo');
  assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth)).length, 0);
  await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
});

const ABORT_ENTRIES_ROUTE = ['network', 'route', '**/api/charts/*/entries*', '--abort'];

async function recordThenUndoWith(tooth: number, breakRule: () => Promise<void>): Promise<void> {
  await enter(tooth);
  await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Missing #${tooth} · Ctrl+Z Undo`);
  await breakRule();
  await page.press('Escape');
  await page.press('Escape');
  await page.pressUndo();
}

test('an aborted reload after a recorded entry shows the reload sentence and no code', async () => {
  const tooth = await prepare();
  const cursor = await page.fetchCursor();
  await page.run(ABORT_ENTRIES_ROUTE);
  try {
    await enter(tooth);
    await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Missing #${tooth} · Ctrl+Z Undo`);
    await page.waitUntilAll([`document.body.textContent.includes('The chart could not be loaded.')`], 'reload failure');
    await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
    await expect(page.getByTestId('quick-line-error')).not.toContainText('request_failed');
  } finally {
    await page.run(['network', 'unroute']);
    await undoRecorded(cursor);
  }
  await oneEntryGone(tooth);
});

test('a failed reload after a successful undo shows the reload sentence', async () => {
  const tooth = await prepare();
  try {
    await recordThenUndoWith(tooth, failReload);
    await page.waitUntilAll([`document.body.textContent.includes('The chart could not be loaded.')`], 'reload failure');
    await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
    await page.setFetchRules([]);
    assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth) && entry.status !== 'undone').length, 0);
  } finally {
    await page.setFetchRules([]);
  }
});

test('a failed undo post keeps its own refusal and not the reload sentence', async () => {
  const tooth = await prepare();
  const cursor = await page.fetchCursor();
  const failUndo = () =>
    page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', respond: internalError() }]);
  try {
    await recordThenUndoWith(tooth, failUndo);
    await expect(page.getByTestId('quick-line-error')).toHaveText(await serverErrorUndo());
    await expect(page.getByTestId('quick-line-error')).not.toContainText('could not be read again');
  } finally {
    await page.setFetchRules([]);
    await undoRecorded(cursor);
  }
  await oneEntryGone(tooth);
});

test('reopening the chart after a failed reload reads the entry again and clears the notice', async () => {
  const tooth = await prepare();
  const chartId = await chartIdOf(page);
  const cursor = await page.fetchCursor();
  const recorded: string[] = [];
  await failReload();
  try {
    await enter(tooth);
    recorded.push(...commandIdsOf((await waitForCommands(page, cursor, 1))[0]));
    await assertReloadFailure(tooth);
    await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
    await page.setFetchRules([]);
    await page.open('/');
    await openChart(page, chartId);
    await expect(page.getByTestId(`tooth-${tooth}`)).toContainText('MISS');
    await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
    await page.waitUntilAll([`!document.body.textContent.includes('The chart could not be loaded.')`], 'notice cleared');
  } finally {
    await page.setFetchRules([]);
    if (recorded.length > 0) await undoIds(recorded);
  }
});

test('retyping an identical line after a committed post and failed reload reuses the key and shows exactly one entry', async () => {
  const tooth = await prepare();
  await failReload();
  const cursor = await page.fetchCursor();
  await enter(tooth);
  await assertReloadFailure(tooth);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await page.setFetchRules([]);
  await enter(tooth);
  const posts = await waitForCommands(page, cursor, 2);
  const keys = posts.map((post) => requestJson<{ idempotency_key: string }>(post).idempotency_key);
  assert.equal(typeof keys[0], 'string');
  assert.ok(keys[0].length > 0);
  assert.equal(keys[1], keys[0]);
  await oneEntry(tooth);
});

test('retyping after a failed reload and successful undo reload records a fresh entry', async () => {
  const tooth = await prepare();
  await failReload();
  const cursor = await page.fetchCursor();
  await enter(tooth);
  await assertReloadFailure(tooth);
  await expect(page.getByTestId('chart-board')).toBeVisible();
  await page.setFetchRules([]);
  await page.press('Escape');
  await page.press('Escape');
  await page.pressUndo();
  await waitForCommands(page, cursor, 2);
  await page.waitUntilAll([`!document.body.textContent.includes('The chart could not be loaded.')`], 'undo reload clears the notice');
  await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
  assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth)).length, 0);
  await page.press('Space');
  await enter(tooth);
  const posts = await waitForCommands(page, cursor, 3);
  const firstKey = requestJson<{ idempotency_key: string }>(posts[0]).idempotency_key;
  const retypedKey = requestJson<{ idempotency_key: string }>(posts[2]).idempotency_key;
  assert.equal(typeof firstKey, 'string');
  assert.ok(firstKey.length > 0);
  assert.equal(typeof retypedKey, 'string');
  assert.ok(retypedKey.length > 0);
  assert.notEqual(retypedKey, firstKey);
  await oneEntry(tooth);
  assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth) && entry.status !== 'undone').length, 1);
});

test('a successful quick-line date jump clears the reload notice and keeps the chart usable', async () => {
  const tooth = await prepare();
  const current = await entries();
  const past = current.map((entry) => entry.date).sort()[0];
  assert.ok(past);
  const nextTooth = Array.from({ length: 32 }, (_, index) => index + 1).find(
    (candidate) => candidate !== tooth && !current.some((entry) => entry.tooth === String(candidate)),
  );
  assert.ok(nextTooth);
  await failReload();
  await enter(tooth);
  await assertReloadFailure(tooth);
  await expect(page.getByTestId('chart-board')).toBeVisible();
  await page.setFetchRules([]);
  await typeIntoFocused(page, page.getByTestId('quick-line'), `@${past}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`View ${past}`);
  await page.press('Enter');
  await page.waitUntilAll([`!document.body.textContent.includes('The chart could not be loaded.')`], 'date jump clears the notice');
  await expect(page.getByTestId('chart-board')).toBeVisible();
  await expect(page.getByTestId('quick-line')).toBeVisible();
  const cursor = await page.fetchCursor();
  await enter(nextTooth);
  await waitForCommands(page, cursor, 1);
  await oneEntry(nextTooth);
});

test('retyping after a failed reload and successful date jumps uses a fresh key and records two entries', async () => {
  const tooth = await prepare();
  const state = await pageJson(page, `/api/charts/${await chartIdOf(page)}/state`);
  assert.equal(state.ok, true);
  const today = (state.body as { as_of: string }).as_of;
  const past = (await entries()).map((entry) => entry.date).filter((date) => date < today).sort()[0];
  assert.ok(past);
  await failReload();
  const cursor = await page.fetchCursor();
  await enter(tooth);
  await assertReloadFailure(tooth);
  await page.setFetchRules([]);
  await typeIntoFocused(page, page.getByTestId('quick-line'), `@${past}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`View ${past}`);
  await page.press('Enter');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', past);
  await page.waitUntilAll([`!document.body.textContent.includes('The chart could not be loaded.')`], 'date jump clears the notice');
  await typeIntoFocused(page, page.getByTestId('quick-line'), `@${today}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`View ${today}`);
  await page.press('Enter');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-date', today);
  await enter(tooth);
  const posts = await waitForCommands(page, cursor, 2);
  const firstKey = requestJson<{ idempotency_key: string }>(posts[0]).idempotency_key;
  const retypedKey = requestJson<{ idempotency_key: string }>(posts[1]).idempotency_key;
  assert.equal(typeof firstKey, 'string');
  assert.ok(firstKey.length > 0);
  assert.equal(typeof retypedKey, 'string');
  assert.ok(retypedKey.length > 0);
  assert.notEqual(retypedKey, firstKey);
  assert.equal((await entries()).filter((entry) => entry.tooth === String(tooth) && entry.status !== 'undone').length, 2);
});

const ABORT_COMMANDS_ROUTE = ['network', 'route', '**/api/charts/*/commands*', '--abort'];

async function stubCommands(status: number, error: string): Promise<void> {
  const respond = error === 'internal' ? internalError() : { status, body: { error, message: null } };
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', respond }]);
}

async function clearStubs(): Promise<void> {
  await page.setFetchRules([]);
  await page.run(['network', 'unroute']);
}

type Failure = { code: string; apply: () => Promise<void>; send: string; undo: () => Promise<string> };

const FAILURES: Failure[] = [
  {
    code: 'request_failed',
    apply: () => page.run(ABORT_COMMANDS_ROUTE).then(() => undefined),
    send: NO_ANSWER_SEND,
    undo: async () => `The server did not answer, so the undo may not have gone through. Press ${await undoKey()} to undo again.`,
  },
  {
    code: 'internal',
    apply: () => stubCommands(500, 'internal'),
    send: 'The server had an error, so this entry may not be saved. Send it again.',
    undo: serverErrorUndo,
  },
  {
    code: 'forbidden',
    apply: () => stubCommands(403, 'forbidden'),
    send: 'You do not have permission to record this, so it was not saved.',
    undo: async () => 'You do not have permission to undo this entry, so it stays on the chart.',
  },
  {
    code: 'not_found',
    apply: () => stubCommands(404, 'not_found'),
    send: 'Something this entry names could not be found, so it was not saved. Reopen the chart to read it again.',
    undo: async () => 'The entry to undo could not be found, so nothing was changed. Reopen the chart to read it again.',
  },
];

async function enterRecorded(tooth: number): Promise<string[]> {
  const cursor = await page.fetchCursor();
  await enter(tooth);
  const ids = commandIdsOf((await waitForCommands(page, cursor, 1))[0]);
  await expect(page.getByTestId('chart-toast')).toHaveText(`Recorded: Missing #${tooth} · ${await undoKey()} Undo`);
  return ids;
}

async function leaveQuickLine(): Promise<void> {
  await page.press('Escape');
  await page.press('Escape');
}

test('a failed typed send shows a sentence for what failed, keeps the line in the input and never shows the code', async () => {
  const tooth = await prepare();
  await typeIntoFocused(page, page.getByTestId('quick-line'), `m ${tooth}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`Missing #${tooth}`);
  try {
    for (const failure of FAILURES) {
      await failure.apply();
      await page.press('Enter');
      await expect(page.getByTestId('quick-line-error')).toHaveText(failure.send);
      await expect(page.getByTestId('quick-line-error')).not.toContainText(failure.code);
      await expect(page.getByTestId('quick-line')).toHaveValue(`m ${tooth}`);
      await clearStubs();
    }
  } finally {
    await clearStubs();
  }
});

test('sending a failed line again posts with the same key, records it once and clears the notice', async () => {
  const tooth = await prepare();
  await stubCommands(500, 'internal');
  const cursor = await page.fetchCursor();
  await enter(tooth);
  await expect(page.getByTestId('quick-line-error')).toHaveText(
    'The server had an error, so this entry may not be saved. Send it again.',
  );
  await expect(page.getByTestId('quick-line')).toHaveValue(`m ${tooth}`);
  await clearStubs();
  await page.press('Enter');
  const posts = await waitForCommands(page, cursor, 2);
  assert.equal(requestJson<{ idempotency_key: string }>(posts[1]).idempotency_key, requestJson<{ idempotency_key: string }>(posts[0]).idempotency_key);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await oneEntry(tooth);
});

test('a failed Ctrl+Z shows a sentence for what failed, naming the undo key where it asks for another press, and never shows the code', async () => {
  const tooth = await prepare();
  await enterRecorded(tooth);
  await leaveQuickLine();
  try {
    for (const failure of FAILURES) {
      await failure.apply();
      await page.pressUndo();
      await expect(page.getByTestId('quick-line-error')).toHaveText(await failure.undo());
      await expect(page.getByTestId('quick-line-error')).not.toContainText(failure.code);
      await clearStubs();
    }
  } finally {
    await clearStubs();
  }
  await oneEntry(tooth);
});

test('pressing the undo key again after a failed undo posts an undo and clears the notice', async () => {
  const tooth = await prepare();
  const recorded = await enterRecorded(tooth);
  await leaveQuickLine();
  await stubCommands(500, 'internal');
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveText(await serverErrorUndo());
  await clearStubs();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await page.releaseHold();
  const [undo] = await waitForCommands(page, cursor, 1);
  assert.equal(requestJson<{ commands: Array<{ command: string; undone_command_id: string }> }>(undo).commands[0].undone_command_id, recorded[0]);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
});

test('after a failed reload a successful undo clears the reload notice from the bar', async () => {
  const tooth = await prepare();
  await failReload();
  await enterRecorded(tooth);
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
  await page.setFetchRules([]);
  await leaveQuickLine();
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
});

test('stepping to another date leaves a send notice up', async () => {
  const tooth = await prepare();
  await failReload();
  await enterRecorded(tooth);
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
  await page.setFetchRules([]);
  await leaveQuickLine();
  await page.press('[');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'true');
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
  await page.press(']');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
});

test('reopening the chart from the patient menu while it is open reads it again and clears the notice', async () => {
  const tooth = await prepare();
  await failReload();
  await enterRecorded(tooth);
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
  await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
  await page.setFetchRules([]);
  await leaveQuickLine();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'c']);
  await expect(page.getByTestId(`tooth-${tooth}`)).toContainText('MISS');
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  const urls = (await page.fetchLog()).slice(cursor).map((entry) => entry.url);
  assert.equal(urls.some((url) => url.includes('/entries')), true);
  assert.equal(urls.some((url) => url.includes('/state')), true);
});

test('reopening the chart after an undo that could not find its entry clears the notice', async () => {
  const tooth = await prepare();
  const chartId = await chartIdOf(page);
  const recorded = await enterRecorded(tooth);
  let logLost = false;
  try {
    await leaveQuickLine();
    await stubCommands(404, 'not_found');
    await page.pressUndo();
    await expect(page.getByTestId('quick-line-error')).toHaveText(
      'The entry to undo could not be found, so nothing was changed. Reopen the chart to read it again.',
    );
    await clearStubs();
    logLost = true;
    await page.open('/');
    await openChart(page, chartId);
    await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  } finally {
    await clearStubs();
    if (logLost) await undoIds(recorded);
  }
});

test('after an undo that worked Ctrl+Z posts nothing and the undo row is not offered', async () => {
  const tooth = await prepare();
  await enterRecorded(tooth);
  await leaveQuickLine();
  await page.pressUndo();
  await expect(page.getByTestId(`tooth-${tooth}`)).not.toContainText('MISS');
  await untilRequestsSettle(page);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await untilRequestsSettle(page);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await pressSequence(page, ['Control+Space']);
  await expect(page.getByTestId('menu-row-undo')).toHaveCount(0);
  await untilRequestsSettle(page);
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
});

test('undoing the same entry twice through the API refuses the second with a sentence the bar can show', async () => {
  const tooth = await prepare();
  const recorded = await enterRecorded(tooth);
  await undoIds(recorded);
  const command = { command: 'undo', undone_command_id: recorded[0], reason: 'test cleanup' };
  const second = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(second.status, 409);
  assert.deepEqual(second.body, {
    error: 'entry_entered_in_error',
    message: 'That entry has already been marked as entered in error.',
  });
});

const primaryUndoName = 'after a primary teeth undo that worked Ctrl+Z posts nothing and the undo row is not offered';
it(primaryUndoName, () => runKeyboardTest(page, primaryUndoName, async () => {
  await openChartAsClinician(page, 'Theo Lindqvist');
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'v', 't']);
  await expect(page.getByTestId('primary-teeth-toast')).toBeVisible();
  await expect(page.getByTestId('tooth-A')).toHaveCount(1);
  await page.pressUndo();
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await untilRequestsSettle(page);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await untilRequestsSettle(page);
  await expect(page.getByTestId('tooth-A')).toHaveCount(0);
  await pressSequence(page, ['Control+Space']);
  await expect(page.getByTestId('menu-row-undo')).toHaveCount(0);
  await untilRequestsSettle(page);
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
}, () => []));

test('a 401 on the reload after a committed send keeps the toast and Undo and the next request signs out', async () => {
  const tooth = await prepare();
  const chartId = await chartIdOf(page);
  await page.evalScript('globalThis.__pkQuickLineBefore401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/entries', respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  let recorded: string[] = [];
  try {
    await enter(tooth);
    const posts = await waitForCommands(page, cursor, 1);
    assert.equal(posts.length, 1);
    recorded = commandIdsOf(posts[0]);
    await assertReloadFailure(tooth);
    await expect(page.getByTestId('chart')).toBeVisible();
    await expect(demoRole(page, 'Dentist')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkQuickLineBefore401 === true')).result, true);
    await page.press('Escape');
    await page.press('Escape');
    await pressSequence(page, ['Control+Space', 'p', 'c']);
    await expect(demoRole(page, 'Dentist')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkQuickLineBefore401 === true')).result, false);
  } finally {
    await page.setFetchRules([]);
    if (recorded.length > 0) {
      const session = await page.request('/api/demo/session', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ user_id: DEMO_USERS.clinician }),
      });
      const cookie = session.headers.getSetCookie()[0]?.split(';')[0] ?? '';
      await page.request(`/api/charts/${chartId}/commands`, {
        method: 'POST',
        headers: { cookie, 'content-type': 'application/json' },
        body: JSON.stringify({
          idempotency_key: crypto.randomUUID(),
          commands: recorded.map((id) => ({ command: 'undo', undone_command_id: id, reason: 'test cleanup' })),
        }),
      });
    }
  }
});

test('a 401 on the reload after a committed undo keeps the reload sentence and stays signed in', async () => {
  const tooth = await prepare();
  await page.evalScript('globalThis.__pkUndoReloadBefore401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  const failUndoReload401 = () =>
    page.setFetchRules([
      { method: 'GET', urlIncludes: '/entries', respond: unauthenticated },
      { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
    ]);
  try {
    await recordThenUndoWith(tooth, failUndoReload401);
    await page.waitUntilAll([`document.body.textContent.includes('The chart could not be loaded.')`], 'reload failure');
    await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
    await expect(page.getByTestId('chart')).toBeVisible();
    await expect(demoRole(page, 'Dentist')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkUndoReloadBefore401 === true')).result, true);
    await page.setFetchRules([]);
    await oneEntryGone(tooth);
  } finally {
    await page.setFetchRules([]);
  }
});

test('an ordinary chart load that answers 401 still signs out', async () => {
  await signInClinician(page);
  const visit = (await liveBook(page)).appointments.find((appointment) => appointment.chart_id);
  assert.ok(visit?.chart_id);
  await page.startKeyboardOnly();
  await page.evalScript('globalThis.__pkOrdinaryChartLoad401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/entries', respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  try {
    await page.evalScript(`window.location.hash = ${JSON.stringify(`#chart=${encodeURIComponent(visit.chart_id)}`)}`);
    await expect(demoRole(page, 'Dentist')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkOrdinaryChartLoad401 === true')).result, false);
    assert.equal(await page.evaluate(() => window.location.hash), '');
  } finally {
    await page.setFetchRules([]);
  }
});

test('a typed entry sent on a dead session signs out and records nothing', async () => {
  const tooth = await prepare();
  const chartId = await chartIdOf(page);
  await typeIntoFocused(page, page.getByTestId('quick-line'), `m ${tooth}`);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(`Missing #${tooth}`);
  await page.evalScript(`(() => {
    globalThis.__pkQuickLinePost401 = true;
    sessionStorage.setItem('__pkPost401Errors', '[]');
    const note = () => {
      const node = document.querySelector('[data-testid="quick-line-error"]');
      const text = node === null ? '' : (node.textContent ?? '').trim();
      if (text !== '') {
        const seen = JSON.parse(sessionStorage.getItem('__pkPost401Errors') ?? '[]');
        if (!seen.includes(text)) {
          seen.push(text);
          sessionStorage.setItem('__pkPost401Errors', JSON.stringify(seen));
        }
      }
    };
    new MutationObserver(note).observe(document.body, { subtree: true, childList: true, characterData: true });
  })()`);
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'POST', urlIncludes: '/commands', holdFirst: true, holdUntilReleased: true, respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('Enter');
    const deadline = Date.now() + waitDeadline();
    let posts = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
    while (posts.length < 1 && Date.now() < deadline) {
      await delay(50);
      posts = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
    }
    assert.equal(posts.length, 1);
    await page.releaseHold();
    await expect(demoRole(page, 'Dentist')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkQuickLinePost401 === true')).result, false);
    const errors = (await page.evalScript(`JSON.parse(sessionStorage.getItem('__pkPost401Errors') ?? '[]')`)).result as string[];
    assert.equal(errors.some((line) => line.includes('may not be saved')), false);
    assert.deepEqual(errors, []);
    await page.setFetchRules([]);
    const session = await page.request('/api/session', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ user_id: DEMO_USERS.clinician }),
    });
    assert.equal(session.ok, true);
    const cookie = session.headers.getSetCookie()[0]?.split(';')[0] ?? '';
    const listed = await page.request(`/api/charts/${chartId}/entries`, { headers: { cookie } });
    assert.equal(listed.ok, true);
    const rows = (await listed.json()) as ChartEntryPayload[];
    assert.equal(rows.filter((entry) => entry.tooth === String(tooth) && entry.status !== 'undone').length, 0);
  } finally {
    await page.releaseHold().catch(() => undefined);
    await page.setFetchRules([]);
  }
});
