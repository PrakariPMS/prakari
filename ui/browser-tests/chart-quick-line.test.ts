import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import { Browser, type FetchEntry, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  bindChartTests,
  chartIdNamed,
  chartIdOf,
  commandPostsSince,
  delay,
  DENTIST_ID,
  differentId,
  failTodaysVisit,
  firstOfficeId,
  holdFirstChartPost,
  NO_EDITION,
  openChart,
  openMarisolAsClinician,
  openNamedChart,
  PLANNED_EXTRACTION,
  postQuickLine,
  requestJson,
  signInClinician,
  stubTodaysVisit,
  typeText,
  VISIT_READ_FAILED,
  waitForCommand,
  waitForCommands,
  withNoEditionInForce,
} from './chart.ts';
import { expectFixtureFinding, type FixtureFinding } from './usability-fixture.ts';

const page = new Browser('prakari-chart-quick-line', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

async function feedbackSitsAboveTheLine(testId: string): Promise<void> {
  const feedback = await page.getByTestId(testId).boundingBox();
  const input = await page.getByTestId('quick-line').boundingBox();
  const bar = await page.getByTestId('command-bar').boundingBox();
  assert.equal(feedback.y + feedback.height <= input.y + 1, true);
  assert.equal(feedback.y >= bar.y - 1, true);
  assert.equal(input.y + input.height <= bar.y + bar.height + 1, true);
}

const test = bindChartTests(page);

type CommandInput = {
  provider_id?: string;
  office_id?: string;
  code_edition?: string;
  target?: { tooth?: string };
};

type CommandPost = {
  commands: Array<{
    command: string;
    input?: CommandInput;
  }>;
};

function findingTooth(entry: FetchEntry): string {
  const body = requestJson<CommandPost>(entry);
  const command = body.commands[0];
  if (!command || command.command !== 'record_finding') return '';
  return command.input?.target?.tooth ?? '';
}

test('typing m 28 previews Missing #28 and Enter records the usability fixture finding for tooth 28', async (ids) => {
  await openMarisolAsClinician(page);
  const cursor = await page.fetchCursor();
  await postQuickLine(page, 'm 28', 'Missing #28', ids);
  const posted = requestJson<{ commands: Array<{ input: FixtureFinding }> }>((await commandPostsSince(page, cursor))[0]);
  expectFixtureFinding(
    posted.commands[0].input,
    1,
    await chartIdOf(page),
    (await page.getByTestId('chart-history').attribute('data-today')) ?? '',
  );
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #28 · Ctrl+Z Undo');
  const toastBox = await page.getByTestId('chart-toast').boundingBox();
  const barBox = await page.getByTestId('command-bar').boundingBox();
  assert.equal(toastBox.y + toastBox.height <= barBox.y + 1, true);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
}, true);

test('feedback rows sit above the quick line: a plan preview, a bridge error that blocks Enter, and a perio warning', async () => {
  await openMarisolAsClinician(page);
  const cursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), '28 x');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan extraction #28');
  await feedbackSitsAboveTheLine('quick-line-preview');
  for (let index = 0; index < '28 x'.length; index += 1) await page.press('Backspace');
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await typeText(page, page.getByTestId('quick-line'), '3,5,7 b');
  await expect(page.getByTestId('quick-line-error')).toContainText('A bridge takes a span like 3-7.');
  await feedbackSitsAboveTheLine('quick-line-error');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line')).toHaveValue('3,5,7 b');
  await expect(page.getByTestId('quick-line-error')).toContainText('A bridge takes a span like 3-7.');
  await delay(400);
  await assertNoCommandPosts(page, cursor);
  for (let index = 0; index < '3,5,7 b'.length; index += 1) await page.press('Backspace');
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await page.getByTestId('chart').focus();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await typeText(page, page.getByTestId('quick-line'), '1-8 b 2');
  await expect(page.getByTestId('quick-line-warning')).toHaveText('Skipped missing #1, #6.');
  await feedbackSitsAboveTheLine('quick-line-warning');
});

test('a dot repeats the last entry on the new selection', async (ids) => {
  await openMarisolAsClinician(page);
  await postQuickLine(page, 'm 28', 'Missing #28', ids);
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
  await page.getByTestId('tooth-27').click();
  await postQuickLine(page, '.', 'Missing #27', ids);
  await expect(page.getByTestId('glyph-27-missing')).toHaveCount(1);
}, true);

test('typing a digit on a past stop snaps back to today and keeps the digit', async () => {
  await openMarisolAsClinician(page);
  await page.getByTestId('chart').focus();
  await page.press('[');
  await expect(page.getByTestId('chart-readonly')).toBeVisible();
  await page.press('2');
  await expect(page.getByTestId('chart-readonly')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue('2');
  await expect(page.getByTestId('chart-history')).toHaveAttribute('data-past', 'false');
});

test('Space focuses the quick line and Control+k opens the menu instead', async () => {
  await openMarisolAsClinician(page);
  await page.getByTestId('tooth-28').click();
  await page.getByTestId('chart').focus();
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await page.getByTestId('chart').focus();
  await page.press('Control+k');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-row-goto')).toBeVisible();
  await expect(page.getByTestId('quick-line')).not.toBeFocused();
});

test('d 32 asks to confirm before completing the planned extraction, escape keeps the line and posts nothing, and the next Enter posts it', async (ids) => {
  await openMarisolAsClinician(page);
  const cursor = await page.fetchCursor();
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await typeText(page, page.getByTestId('quick-line'), 'd 32');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Complete planned extraction #32');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toBeVisible();
  await expect(page.getByTestId('quick-line-confirm')).toHaveText(PLANNED_EXTRACTION);
  await feedbackSitsAboveTheLine('quick-line-confirm');
  await expect(page.getByTestId('quick-line')).toHaveValue('d 32');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
  await expect(page.getByTestId('quick-line-confirm')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue('d 32');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await delay(400);
  await assertNoCommandPosts(page, cursor);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toBeVisible();
  await page.press('Enter');
  const entry = await waitForCommand(page, cursor);
  assert.equal(entry.ok, true);
  const sent = requestJson<CommandPost>(entry);
  assert.equal(sent.commands.length, 1);
  assert.equal(sent.commands[0].command, 'complete_procedure');
  assert.equal(sent.commands[0].input?.code_edition, undefined);
  assert.equal(sent.commands[0].input?.provider_id, DENTIST_ID);
  ids.push(...((JSON.parse(entry.responseBody) as { command_ids: string[] }).command_ids));
  await expect(page.getByTestId('glyph-32-extraction')).toHaveCount(0);
  await expect(page.getByTestId('glyph-32-missing')).toHaveAttribute('stroke-dasharray', 'none');
  await expect(page.getByTestId('tooth-32')).toContainText('MISS');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Complete planned extraction #32');
  await expect(page.getByTestId('quick-line-confirm')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
}, true);

test('d 14 DEMO-NEXT shows the code is not valid on the date of service in the preview, Enter posts nothing, and a code in force previews without the refusal', async () => {
  await openMarisolAsClinician(page);
  const cursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), 'd 14 DEMO-NEXT');
  await expect(page.getByTestId('quick-line-error')).toHaveText(
    'That code was not valid on the date of service. Choose a code that was.',
  );
  await expect(page.getByTestId('quick-line-preview')).toHaveCount(0);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line')).toHaveValue('d 14 DEMO-NEXT');
  await delay(400);
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
  await typeText(page, page.getByTestId('quick-line'), 'd 14 DEMO-OLD');
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await expect(page.getByTestId('quick-line-preview')).toContainText('#14');
}, true);

test('d 32 is blocked when no code edition is in force, Enter posts nothing, and escape clears the line', async () => {
  await withNoEditionInForce(page);
  await openMarisolAsClinician(page);
  const cursor = await page.fetchCursor();
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await typeText(page, page.getByTestId('quick-line'), 'd 32');
  await expect(page.getByTestId('quick-line-error')).toHaveText(NO_EDITION);
  await expect(page.getByTestId('quick-line-confirm')).toHaveCount(0);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line')).toHaveValue('d 32');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await delay(400);
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
  await expect(page.getByTestId('quick-line-confirm')).toHaveCount(0);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await delay(400);
  await assertNoCommandPosts(page, cursor);
});

test('Undo of a two-finding entry retracts both teeth with the quick line reason, and the toast of a plan entry undoes that entry', async (ids) => {
  await openMarisolAsClinician(page);
  const cursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), 'm 27 26');
  await page.press('Enter');
  const entry = await waitForCommand(page, cursor, (item) => item.ok);
  const commandIds = (JSON.parse(entry.responseBody) as { command_ids: string[] }).command_ids;
  ids.push(...commandIds);
  await expect(page.getByTestId('glyph-27-missing')).toHaveCount(1);
  await expect(page.getByTestId('glyph-26-missing')).toHaveCount(1);
  const undoCursor = await page.fetchCursor();
  await page.getByTestId('chart-undo').click();
  const undo = await waitForCommand(page, undoCursor, (item) => item.requestBody.includes('"undo"'));
  const sent = requestJson<{ commands: Array<{ undone_command_id: string; reason: string }> }>(undo);
  assert.deepEqual(
    sent.commands.map((command) => command.undone_command_id),
    [...commandIds].reverse(),
  );
  assert.deepEqual(
    sent.commands.map((command) => command.reason),
    commandIds.map(() => 'Undone from the chart quick line'),
  );
  await expect(page.getByTestId('glyph-27-missing')).toHaveCount(0);
  await expect(page.getByTestId('glyph-26-missing')).toHaveCount(0);
  ids.splice(0, ids.length);
  const planCursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), '28 x');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Plan extraction #28');
  await page.press('Enter');
  const planned = await waitForCommand(page, planCursor, (item) => item.ok);
  const planId = (JSON.parse(planned.responseBody) as { command_id: string }).command_id;
  ids.push(planId);
  await expect(page.getByTestId('chart-toast')).toHaveText('Recorded: Plan extraction #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('chart-undo')).toHaveCount(1);
  await expect(page.getByTestId('glyph-28-extraction')).toHaveCount(1);
  const planUndoCursor = await page.fetchCursor();
  await page.getByTestId('chart-undo').click();
  const planUndo = await waitForCommand(page, planUndoCursor, (item) => item.requestBody.includes('"undo"'));
  const planSent = requestJson<{ commands: Array<{ command: string; undone_command_id: string }> }>(planUndo);
  assert.equal(planSent.commands[0].command, 'undo');
  assert.equal(planSent.commands[0].undone_command_id, planId);
  await expect(page.getByTestId('glyph-28-extraction')).toHaveCount(0);
  ids.pop();
}, true);

test('m 28 and m 27 entered back to back both record in that order and undo retracts the later tooth', async (ids) => {
  await openMarisolAsClinician(page);
  await holdFirstChartPost(page);
  const cursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), 'm 28');
  await page.press('Enter');
  await typeText(page, page.getByTestId('quick-line'), 'm 27');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Waiting…');
  await expect(page.getByTestId('quick-line')).toHaveValue('m 27');
  await page.releaseHold();
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
  await expect(page.getByTestId('glyph-27-missing')).toHaveCount(1);
  const posts = await waitForCommands(page, cursor, 2);
  const findings = posts.filter((entry) => findingTooth(entry) !== '');
  assert.deepEqual(
    findings.map((entry) => findingTooth(entry)),
    ['28', '27'],
  );
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #27 · Ctrl+Z Undo');
  const recorded = findings.map((entry) => (JSON.parse(entry.responseBody) as { command_ids?: string[] }).command_ids?.[0] ?? '');
  assert.equal(recorded.length, 2);
  assert.equal(recorded.every((id) => id !== ''), true);
  ids.push(...recorded);
  const undoCursor = await page.fetchCursor();
  await page.getByTestId('chart-undo').click();
  const undo = await waitForCommand(page, undoCursor, (item) => item.requestBody.includes('"undo"'));
  const sent = requestJson<{ commands: Array<{ undone_command_id: string }> }>(undo);
  assert.deepEqual(
    sent.commands.map((command) => command.undone_command_id),
    [recorded[1]],
  );
  ids.pop();
  await expect(page.getByTestId('glyph-27-missing')).toHaveCount(0);
  await expect(page.getByTestId('glyph-28-missing')).toHaveCount(1);
}, true);

test('with no visit today a clinician linked to a provider records a procedure under that provider', async (ids) => {
  await signInClinician(page);
  await openNamedChart(page, 'Wren');
  await typeText(page, page.getByTestId('quick-line'), 'd 14 x');
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const entry = await waitForCommand(page, cursor);
  assert.equal(entry.ok, true);
  const sent = requestJson<CommandPost>(entry);
  assert.equal(sent.commands[0].input?.provider_id, DENTIST_ID);
  ids.push(...((JSON.parse(entry.responseBody) as { command_ids: string[] }).command_ids));
}, true);

test("completing a procedure posts the office and provider from today's visit", async (ids) => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol');
  const visitOffice = differentId(await firstOfficeId(page));
  const visitProvider = differentId(DENTIST_ID);
  await stubTodaysVisit(page, {
    appointment_id: '01JAVISITTODAY0000000000001',
    office_id: visitOffice,
    chart_id: chartId,
    provider_segments: [
      {
        role: 'dentist',
        provider_id: visitProvider,
        provider_name: 'Dr. Imani Cole',
        starts_local: '2026-11-08T09:00:00',
        ends_local: '2026-11-08T10:00:00',
      },
    ],
  });
  await openChart(page, chartId);
  const cursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), 'd 32');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Complete planned extraction #32');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toBeVisible();
  await page.press('Enter');
  const entry = await waitForCommand(page, cursor);
  const sent = requestJson<CommandPost>(entry);
  assert.equal(sent.commands.length, 1);
  assert.equal(sent.commands[0].command, 'complete_procedure');
  assert.equal(sent.commands[0].input?.provider_id, visitProvider);
  assert.equal(sent.commands[0].input?.office_id, visitOffice);
  if (entry.ok) ids.push(...((JSON.parse(entry.responseBody) as { command_ids: string[] }).command_ids));
}, true);

test('a today-visit failure stays on the status line and blocks a completed procedure for a linked provider', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol');
  await failTodaysVisit(page);
  await openChart(page, chartId);
  const cursor = await page.fetchCursor();
  await expect(page.getByTestId('chart-status')).toHaveText(VISIT_READ_FAILED);
  await typeText(page, page.getByTestId('quick-line'), 'd 32');
  await expect(page.getByTestId('quick-line-error')).toHaveText(VISIT_READ_FAILED);
  await expect(page.getByTestId('chart-status')).toHaveText(VISIT_READ_FAILED);
  await expect(page.getByTestId('quick-line-confirm')).toHaveCount(0);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line')).toHaveValue('d 32');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await delay(400);
  await assertNoCommandPosts(page, cursor);
});


test('a hovered toast keeps Undo past six seconds and expires after the pointer leaves', async (ids) => {
  await openMarisolAsClinician(page);
  await page.timecop.installBrowser();
  await postQuickLine(page, 'm 28', 'Missing #28', ids);
  const toast = page.getByTestId('chart-toast');
  const box = await toast.boundingBox();
  await page.mouseMove(box.x + box.width / 2, box.y + box.height / 2);
  await page.timecop.advanceBrowser(7000);
  await expect(toast).toHaveText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('chart-undo')).toBeVisible();
  await page.mouseMove(0, 0);
  await page.timecop.advanceBrowser(2500);
  await expect(toast).toHaveText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('chart-undo')).toBeVisible();
  await page.timecop.advanceBrowser(4500);
  await expect(toast).toHaveCount(0);
}, true);

test('keyboard focus keeps Undo when the pointer leaves and expires after focus leaves', async (ids) => {
  await openMarisolAsClinician(page);
  await page.timecop.installBrowser();
  await postQuickLine(page, 'm 28', 'Missing #28', ids);
  const toast = page.getByTestId('chart-toast');
  const box = await toast.boundingBox();
  await page.mouseMove(box.x + box.width / 2, box.y + box.height / 2);
  await page.getByTestId('chart-undo').focus();
  await page.mouseMove(0, 0);
  await page.timecop.advanceBrowser(7000);
  await expect(toast).toHaveText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('chart-undo')).toBeFocused();
  await page.getByTestId('quick-line').focus();
  await page.timecop.advanceBrowser(2500);
  await expect(toast).toHaveText('Recorded: Missing #28 · Ctrl+Z Undo');
  await expect(page.getByTestId('chart-undo')).toBeVisible();
  await page.timecop.advanceBrowser(4500);
  await expect(toast).toHaveCount(0);
}, true);
