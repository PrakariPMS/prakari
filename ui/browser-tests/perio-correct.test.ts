import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  officeLocal,
  openChartAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-perio-correct', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Owen Mbeki';
const FIRST_DEPTH = 3;
const SECOND_DEPTH = 4;
const REVISED_DEPTH = 7;
const STAGED_SENTENCE = "This exam has been staged, so its readings can't be undone. Revise the value with a reason.";
const REVISED_SENTENCE = 'This value was revised. Revise it again with a reason, or mark the exam entered in error.';
const NO_EXAM_REVISE_REASON = 'No perio exam to revise.';
const NO_EXAM_MARK_REASON = 'No perio exam to mark.';

type ContextMenuRowState = {
  id: string;
  label: string;
  dimmed: boolean;
  disabled: boolean;
  active: boolean;
  hints: string[];
};

async function readContextMenuRows(): Promise<ContextMenuRowState[]> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-testid="chart-context-menu"] [data-testid="context-row"]')).map(
      (row) => ({
        id: row.getAttribute('data-row') ?? '',
        label: row.querySelector('.label')?.textContent?.trim() ?? '',
        dimmed: row.classList.contains('dimmed'),
        disabled: row instanceof HTMLButtonElement && row.disabled,
        active: row.getAttribute('data-active') === 'true',
        hints: Array.from(row.querySelectorAll('.hint')).map((hint) => hint.textContent?.trim() ?? ''),
      }),
    ),
  );
}

async function dropChartCorrectOwn(): Promise<void> {
  await page.setFetchRules([
    { urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'chart.correct_own' },
  ]);
}

async function assertNoSummaryPerioExams(): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/summary`);
  assert.equal(response.ok, true);
  assert.deepEqual((response.body as { perio_exams: unknown[] }).perio_exams, []);
}

async function openPerioTab(): Promise<void> {
  await openChartAsClinician(page, PATIENT);
  await page.waitForPermissions();
  await expect(page.getByTestId('chart-patient')).toContainText(PATIENT);
  await page.getByTestId('perio-tab').click();
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

let chartId = '';

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function postCommand(command: Record<string, unknown>): Promise<string> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
  return (response.body as { command_id: string }).command_id;
}

async function record(tooth: number, site: string, depth: number): Promise<string> {
  return postCommand({
    command: 'record_perio_readings',
    input: {
      chart_id: chartId,
      exam_on: await today(),
      entries: [{ teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: depth, bleeding: null }],
    },
  });
}

async function currentExam(): Promise<PerioExamPayload | null> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  return response.body as PerioExamPayload | null;
}

async function liveExam(): Promise<PerioExamPayload> {
  const exam = await currentExam();
  assert.ok(exam);
  return exam;
}

async function depthAt(tooth: number, site: string): Promise<number | null> {
  const found = (await liveExam()).sites.find((reading) => reading.tooth === tooth && reading.site === site);
  return found?.depth_mm ?? null;
}

async function markInError(): Promise<void> {
  const exam = await currentExam();
  if (exam === null || exam.status !== 'recorded') return;
  await postCommand({ command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' });
}

async function openPerio(): Promise<void> {
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

async function pick(tooth: number, site: string): Promise<void> {
  const cell = page.getByTestId(`perio-site-${tooth}-${site}`);
  await page.press('Enter');
  for (let guard = 0; guard < 60; guard += 1) {
    if ((await cell.evaluate((element) => element === document.activeElement)) === true) break;
    await page.press('ArrowRight');
  }
  await page.press('Enter');
  await expect(cell).toHaveAttribute('aria-pressed', 'true');
}

async function prepare(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [markInError]));
}

test('chairside staff select a perio site, type the corrected depth and a reason by keys, and the depth is revised', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await openPerio();
  await pick(14, 'MB');
  await pressSequence(page, ['Control+k', 'r', 'v']);
  await answer(page, 'Corrected values', String(REVISED_DEPTH));
  await answer(page, 'Reason', 'probe slipped');
  await confirmWithY(page, 'Revise perio values', `Revise #14 MB to ${REVISED_DEPTH} on ${PATIENT}'s ${await dayLabel()} exam?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Revised ${PATIENT}: #14 MB to ${REVISED_DEPTH}`);
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(REVISED_DEPTH));
  assert.equal(await depthAt(14, 'MB'), REVISED_DEPTH);
});

test('the revise row refuses with no site selected and posts nothing', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'v']);
  await expect(page.getByTestId('chart-status')).toHaveText('Select the perio sites to revise.');
  await assertNoCommandPosts(page, cursor);
  assert.equal(await depthAt(14, 'MB'), FIRST_DEPTH);
});

test('Escape at the values, the reason and the confirm step posts nothing and keeps the depth', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await openPerio();
  await pick(14, 'MB');
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'v']);
  await expect(page.getByTestId('menu-title')).toHaveText('Corrected values');
  await page.press('Escape');
  await pressSequence(page, ['Control+k', 'r', 'v']);
  await answer(page, 'Corrected values', String(REVISED_DEPTH));
  await expect(page.getByTestId('menu-title')).toHaveText('Reason');
  await page.press('Escape');
  await pressSequence(page, ['Control+k', 'r', 'v']);
  await answer(page, 'Corrected values', String(REVISED_DEPTH));
  await answer(page, 'Reason', 'probe slipped');
  await expect(page.getByTestId('menu-title')).toHaveText('Revise perio values');
  await page.press('Escape');
  await assertNoCommandPosts(page, cursor);
  assert.equal(await depthAt(14, 'MB'), FIRST_DEPTH);
});

test('Escape on the grid clears the selected sites first and does not leave the chart', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await openPerio();
  await pick(14, 'MB');
  await page.press('Escape');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
});

test('a whole exam is marked entered in error from the perio tab menu after a reason', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  const examId = (await liveExam()).id;
  const day = await dayLabel();
  await openPerio();
  await pressSequence(page, ['Control+k', 'r', 'x']);
  await answer(page, 'Reason', 'wrong patient');
  await confirmWithY(page, 'Exam entered in error', `Mark ${PATIENT}'s ${day} exam entered in error?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Marked ${PATIENT}'s ${day} exam entered in error`);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${examId}`);
  assert.equal((response.body as PerioExamPayload).status, 'entered_in_error');
});

test('Escape at the reason of the exam-in-error row posts nothing', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reason');
  await page.press('Escape');
  await assertNoCommandPosts(page, cursor);
  assert.equal((await liveExam()).status, 'recorded');
});

test('Delete on a selected perio site undoes the entry that wrote it, long after any toast, and keeps the earlier reading', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await record(14, 'DB', SECOND_DEPTH);
  await openPerio();
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await pick(14, 'DB');
  await page.press('Delete');
  await expect(page.getByTestId('perio-site-14-DB')).toHaveAttribute('data-depth', '');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(FIRST_DEPTH));
  assert.deepEqual([await depthAt(14, 'DB'), await depthAt(14, 'MB')], [null, FIRST_DEPTH]);
});

test('Delete on a site of a staged exam shows the staff sentence and posts nothing', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await postCommand({ command: 'stage_perio_exam', exam_id: (await liveExam()).id, stage: 2, grade: 'B' });
  await openPerio();
  await pick(14, 'MB');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(STAGED_SENTENCE);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await depthAt(14, 'MB'), FIRST_DEPTH);
});

test('Delete on a site whose value was revised shows the revised sentence and posts nothing', async () => {
  await prepare();
  await record(14, 'MB', FIRST_DEPTH);
  await postCommand({
    command: 'revise_perio_exam',
    exam_id: (await liveExam()).id,
    entries: [{ teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: REVISED_DEPTH, bleeding: null }],
    reason: 'probe slipped',
  });
  await openPerio();
  await pick(14, 'MB');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(REVISED_SENTENCE);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await depthAt(14, 'MB'), REVISED_DEPTH);
});

it('the context menu on a perio site lists Undo, Revise and Exam entered in error and Undo removes the entry', async () => {
  await prepare();
  try {
    await record(14, 'MB', FIRST_DEPTH);
    await record(14, 'DB', SECOND_DEPTH);
    await openPerioTab();
    await page.getByTestId('perio-site-14-DB').click({ button: 'right' });
    const menu = page.getByTestId('chart-context-menu');
    const active = menu.locator('[data-testid="context-row"][data-active="true"]');
    const rowLabels = page.locator('[data-testid="context-row"] .label');
    await expect(rowLabels.nth(0)).toHaveText('Undo');
    await expect(rowLabels.nth(1)).toHaveText('Revise perio values');
    await expect(rowLabels.nth(2)).toHaveText('Exam entered in error');
    await expect(rowLabels).toHaveCount(3);
    await expect(active).toHaveCount(1);
    await expect(active).toHaveAttribute('data-row', 'undo');
    await page.press('ArrowDown');
    await expect(active).toHaveAttribute('data-row', 'record.revise');
    await page.press('ArrowDown');
    await expect(active).toHaveAttribute('data-row', 'record.exam_error');
    await page.press('ArrowDown');
    await expect(active).toHaveAttribute('data-row', 'undo');
    await page.press('ArrowUp');
    await expect(active).toHaveAttribute('data-row', 'record.exam_error');
    await page.press('ArrowUp');
    await expect(active).toHaveAttribute('data-row', 'record.revise');
    await page.press('ArrowUp');
    await expect(active).toHaveAttribute('data-row', 'undo');
    await page.press('Enter');
    await expect(page.getByTestId('perio-site-14-DB')).toHaveAttribute('data-depth', '');
    assert.equal(await depthAt(14, 'MB'), FIRST_DEPTH);
  } finally {
    await markInError();
  }
});

it('with no perio exam the perio context rows show their reason, none is active, arrows and Enter do nothing and no request is sent', async () => {
  await prepare();
  await assertNoSummaryPerioExams();
  await openPerioTab();
  await page.getByTestId('perio-site-14-MB').click({ button: 'right' });
  const menu = page.getByTestId('chart-context-menu');
  await expect(menu).toBeVisible();
  await expect(menu).toBeFocused();
  assert.deepEqual(await readContextMenuRows(), [
    {
      id: 'record.revise',
      label: 'Revise perio values',
      dimmed: true,
      disabled: true,
      active: false,
      hints: [NO_EXAM_REVISE_REASON],
    },
    {
      id: 'record.exam_error',
      label: 'Exam entered in error',
      dimmed: true,
      disabled: true,
      active: false,
      hints: [NO_EXAM_MARK_REASON],
    },
  ]);
  for (const key of ['ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowUp']) {
    await page.press(key);
    const rows = await readContextMenuRows();
    assert.deepEqual(
      rows.filter((row) => row.active).map((row) => row.id),
      [],
      `${key} highlighted a disabled perio context row`,
    );
  }
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await assertNoCommandPosts(page, cursor);
});

it('a click on a disabled perio context row leaves the menu open, opens no command menu and posts nothing; Escape closes it and returns focus to the chart', async () => {
  await prepare();
  await assertNoSummaryPerioExams();
  await openPerioTab();
  await page.getByTestId('perio-site-14-MB').click({ button: 'right' });
  const menu = page.getByTestId('chart-context-menu');
  await expect(menu).toBeVisible();
  const cursor = await page.fetchCursor();
  await menu.locator('[data-row="record.revise"]').click();
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await menu.locator('[data-row="record.exam_error"]').click();
  await expect(menu).toBeVisible();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
  await expect(menu).toHaveCount(0);
  await expect(page.getByTestId('chart')).toBeFocused();
});

it('a reader lacking chart.correct_own with no exam sees both Needs chart.correct_own and the reason, and a click shows no refusal', async () => {
  await prepare();
  await assertNoSummaryPerioExams();
  await dropChartCorrectOwn();
  try {
    await openPerioTab();
    await page.getByTestId('perio-site-14-MB').click({ button: 'right' });
    const menu = page.getByTestId('chart-context-menu');
    await expect(menu).toBeVisible();
    assert.deepEqual(await readContextMenuRows(), [
      {
        id: 'record.revise',
        label: 'Revise perio values',
        dimmed: true,
        disabled: true,
        active: false,
        hints: ['Needs own chart correction access', NO_EXAM_REVISE_REASON],
      },
      {
        id: 'record.exam_error',
        label: 'Exam entered in error',
        dimmed: true,
        disabled: true,
        active: false,
        hints: ['Needs own chart correction access', NO_EXAM_MARK_REASON],
      },
    ]);
    const cursor = await page.fetchCursor();
    await menu.locator('[data-row="record.revise"]').click();
    await expect(menu).toBeVisible();
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('chart-status')).toHaveCount(0);
    await assertNoCommandPosts(page, cursor);
  } finally {
    await page.setFetchRules([]);
  }
});

it('with a mixed perio menu the highlight opens on Undo, arrows never land on a row that cannot act, and Enter runs Undo', async () => {
  await prepare();
  try {
    await record(14, 'MB', FIRST_DEPTH);
    await record(14, 'DB', SECOND_DEPTH);
    await dropChartCorrectOwn();
    await openPerioTab();
    await page.getByTestId('perio-site-14-DB').click({ button: 'right' });
    const menu = page.getByTestId('chart-context-menu');
    await expect(menu).toBeVisible();
    await expect(menu).toBeFocused();
    assert.deepEqual(await readContextMenuRows(), [
      {
        id: 'undo',
        label: 'Undo',
        dimmed: false,
        disabled: false,
        active: true,
        hints: [],
      },
      {
        id: 'record.revise',
        label: 'Revise perio values',
        dimmed: true,
        disabled: false,
        active: false,
        hints: ['Needs own chart correction access'],
      },
      {
        id: 'record.exam_error',
        label: 'Exam entered in error',
        dimmed: true,
        disabled: false,
        active: false,
        hints: ['Needs own chart correction access'],
      },
    ]);
    for (const key of ['ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowUp']) {
      await page.press(key);
      const rows = await readContextMenuRows();
      assert.deepEqual(
        rows.filter((row) => row.active).map((row) => row.id),
        ['undo'],
        `${key} moved highlight onto a row that cannot act`,
      );
    }
    await page.press('Enter');
    await expect(page.getByTestId('perio-site-14-DB')).toHaveAttribute('data-depth', '');
    assert.equal(await depthAt(14, 'MB'), FIRST_DEPTH);
  } finally {
    await page.setFetchRules([]);
    await markInError();
  }
});

async function dayLabel(): Promise<string> {
  const exam = await liveExam();
  const date = new Date(`${exam.exam_on}T00:00:00Z`);
  const text = date.toLocaleDateString('en-US', { month: 'short', day: 'numeric', timeZone: 'UTC' });
  const year = (await today()).slice(0, 4);
  return exam.exam_on.slice(0, 4) === year ? text : `${text}, ${exam.exam_on.slice(0, 4)}`;
}
