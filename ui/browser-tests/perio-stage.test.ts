import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ChartSummaryPayload } from '../src/lib/api/types.ts';
import { romanStage } from '../src/lib/chart/perioSummary.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, delay, dropChartRecord, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { pressSequence, runKeyboardTest, untilRequestsSettle } from './keyboard.ts';
import { confirmWithY } from './notes.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-perio-stage', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>, cleanup: Parameters<typeof runKeyboardTest>[3] = undefined): void {
  it(name, () => runKeyboardTest(page, name, run, cleanup));
}

const NOTHING_TO_UNDO = () => [];

const STAGED_PATIENT = 'Leilani Kahale';
const NO_EXAM_PATIENT = 'Owen Mbeki';
const MARISOL = 'Marisol Vega';
const NO_EXAM_SENTENCE = 'No perio exam to stage.';

async function liveSummary(name: string): Promise<ChartSummaryPayload> {
  const response = await pageJson(page, `/api/charts/${await chartIdNamed(page, name)}/summary`);
  assert.equal(response.ok, true);
  return response.body as ChartSummaryPayload;
}

async function examDay(examOn: string): Promise<string> {
  const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const text = shortDate(examOn);
  return examOn.slice(0, 4) === today.slice(0, 4) ? text.slice(0, text.lastIndexOf(',')) : text;
}

test('chairside staff stage the latest perio exam from the menu and the card shows the stage in roman numerals', async () => {
  await signInClinician(page);
  const before = (await liveSummary(STAGED_PATIENT)).perio_exams;
  const stage = before[0].stage === 2 ? 3 : 2;
  const grade = before[0].grade === 'C' ? 'B' : 'C';
  await openChartAsClinician(page, STAGED_PATIENT);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'r', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Stage');
  await page.press(String(stage));
  await expect(page.getByTestId('menu-title')).toHaveText('Grade');
  await page.press(grade.toLowerCase());
  await confirmWithY(
    page,
    'Stage and grade',
    `Stage ${romanStage(stage)} grade ${grade} periodontitis on ${STAGED_PATIENT}'s ${await examDay(before[0].exam_on)} exam?`,
  );
  await expect(page.getByTestId('chart-toast')).toContainText(`Staged ${STAGED_PATIENT}: stage ${romanStage(stage)} grade ${grade}`);
  const after = (await liveSummary(STAGED_PATIENT)).perio_exams;
  assert.deepEqual([after[0].id, after[0].stage, after[0].grade], [before[0].id, stage, grade]);
  await expect(page.getByTestId('perio-card-facts')).toHaveText(`Stage ${romanStage(stage)} · Grade ${grade}`);
}, NOTHING_TO_UNDO);

test('a patient with no perio exam sees the stage row disabled with the no-exam sentence and nothing posts', async () => {
  await signInClinician(page);
  assert.deepEqual((await liveSummary(NO_EXAM_PATIENT)).perio_exams, []);
  await openChartAsClinician(page, NO_EXAM_PATIENT);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r']);
  await expect(page.getByTestId('menu-row-record.stage')).toContainText(NO_EXAM_SENTENCE);
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
  assert.deepEqual(posted, []);
});

test('a user without chart.record sees the stage row dimmed naming the permission, and nothing posts', async () => {
  await signInClinician(page);
  await dropChartRecord(page);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r']);
  await expect(page.getByTestId('menu-row-record.stage')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.stage')).toContainText('Needs chart.record');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  const posted = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes('/commands'));
  assert.deepEqual(posted, []);
});

test('the Perio card on Marisol shows mobility, furcation and the stage of her latest exam, and the grid marks the same facts', async () => {
  await signInClinician(page);
  const exams = (await liveSummary(MARISOL)).perio_exams;
  assert.deepEqual([exams[0].worst_mobility, exams[0].worst_furcation, exams[0].stage, exams[0].grade], [1, 2, 3, 'B']);
  await openChartAsClinician(page, MARISOL);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('perio-card-facts')).toHaveText('Mobility 1 · #3 · Furcation 2 · #3 B · Stage III · Grade B');
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await pressSequence(page, ['Control+k', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('1');
  await expect(page.getByTestId('perio-furc-3-B')).toHaveText('2');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-furcation', '2');
  await expect(page.getByTestId('perio-site-3-L')).toHaveAttribute('data-furcation', '');
  await expect(page.getByTestId('perio-mob-3')).toHaveText('1');
  await expect(page.getByTestId('perio-mob-4')).toHaveCount(0);
});

async function chooseAnotherStage(patient: string): Promise<{ stage: number; grade: string; examId: string }> {
  const latest = (await liveSummary(patient)).perio_exams[0];
  const stage = latest.stage === 2 ? 3 : 2;
  const grade = latest.grade === 'C' ? 'B' : 'C';
  await pressSequence(page, ['Control+k', 'r', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText('Stage');
  await page.press(String(stage));
  await expect(page.getByTestId('menu-title')).toHaveText('Grade');
  await page.press(grade.toLowerCase());
  await expect(page.getByTestId('menu-title')).toHaveText('Stage and grade');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(
    `Stage ${romanStage(stage)} grade ${grade} periodontitis on ${patient}'s ${await examDay(latest.exam_on)} exam?`,
  );
  return { stage, grade, examId: latest.id };
}

async function untilHeld(cursor: number, urlPart: string): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (!(await page.fetchLog()).slice(cursor).some((logged) => logged.url.includes(urlPart) && !logged.done)) {
    assert.ok(Date.now() < deadline, `the read of ${urlPart} was not held`);
    await delay(50);
  }
}

async function switchTo(patient: string): Promise<void> {
  const id = await chartIdNamed(page, patient);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#chart=${encodeURIComponent(id)}`)}`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
}

async function showFirstExam(): Promise<void> {
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await pressSequence(page, ['Control+k', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('1');
  const deadline = Date.now() + waitDeadline();
  while (!/\d/.test(await gridDepths())) {
    assert.ok(Date.now() < deadline, 'the exam was not drawn');
    await delay(50);
  }
}

async function gridDepths(): Promise<string> {
  return page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-testid^="perio-site-"]'))
      .map((site) => (site as HTMLElement).dataset.depth ?? '')
      .join(','),
  );
}

async function holdThenStage(patient: string, held: { urlIncludes: string; method: string }): Promise<{ stage: number; grade: string; examId: string }> {
  const chosen = await chooseAnotherStage(patient);
  await page.setFetchRules([{ ...held, holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await page.press('y');
  await untilHeld(cursor, held.urlIncludes);
  return chosen;
}

async function expectStagedOnServer(patient: string, chosen: { stage: number; grade: string; examId: string }): Promise<void> {
  const latest = (await liveSummary(patient)).perio_exams[0];
  assert.deepEqual([latest.id, latest.stage, latest.grade], [chosen.examId, chosen.stage, chosen.grade]);
}

const MARISOL_FACTS = 'Mobility 1 · #3 · Furcation 2 · #3 B · Stage III · Grade B';

test('a stage post with the chart unchanged reads the shown exam again, so the report head carries the new stage and grade', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, STAGED_PATIENT);
  await page.startKeyboardOnly();
  await showFirstExam();
  const cursor = await page.fetchCursor();
  const chosen = await chooseAnotherStage(STAGED_PATIENT);
  await page.press('y');
  const staged = `Stage ${romanStage(chosen.stage)} · Grade ${chosen.grade} (as entered; not computed)`;
  await expect(page.getByTestId('perio-report')).toContainText(staged);
  await untilRequestsSettle(page);
  const reads = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'GET' && entry.url.includes(`/perio/exams/${chosen.examId}`));
  assert.equal(reads.length, 1);
  await expectStagedOnServer(STAGED_PATIENT, chosen);
}, NOTHING_TO_UNDO);

test('a summary re-read after a stage post, still in flight when the chart changes, is dropped, so the other chart keeps its own summary while the stage went through', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, STAGED_PATIENT);
  await page.startKeyboardOnly();
  const chosen = await holdThenStage(STAGED_PATIENT, { urlIncludes: '/summary', method: 'GET' });
  await switchTo(MARISOL);
  await expect(page.getByTestId('perio-card-facts')).toHaveText(MARISOL_FACTS);
  await page.releaseHold();
  await untilRequestsSettle(page);
  await page.setFetchRules([]);
  await expect(page.getByTestId('perio-card-facts')).toHaveText(MARISOL_FACTS);
  await expectStagedOnServer(STAGED_PATIENT, chosen);
  await switchTo(STAGED_PATIENT);
  await expect(page.getByTestId('perio-card-facts')).toHaveText(`Stage ${romanStage(chosen.stage)} · Grade ${chosen.grade}`);
}, NOTHING_TO_UNDO);

test('an exam re-read after a stage post, still in flight when the chart changes, is dropped, so the other chart keeps its own exam while the stage went through', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, STAGED_PATIENT);
  await page.startKeyboardOnly();
  await showFirstExam();
  const stagedDepths = await gridDepths();
  const chosen = await holdThenStage(STAGED_PATIENT, { urlIncludes: '/perio/exams/', method: 'GET' });
  await switchTo(MARISOL);
  await showFirstExam();
  const marisolDepths = await gridDepths();
  assert.notEqual(marisolDepths, stagedDepths);
  await page.releaseHold();
  await untilRequestsSettle(page);
  await page.setFetchRules([]);
  assert.equal(await gridDepths(), marisolDepths);
  await expectStagedOnServer(STAGED_PATIENT, chosen);
}, NOTHING_TO_UNDO);

test('a stage post still in flight when the chart changes goes through on its own chart and leaves the other chart as it was', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, STAGED_PATIENT);
  await page.startKeyboardOnly();
  const chosen = await holdThenStage(STAGED_PATIENT, { urlIncludes: '/commands', method: 'POST' });
  await switchTo(MARISOL);
  await expect(page.getByTestId('perio-card-facts')).toHaveText(MARISOL_FACTS);
  await page.releaseHold();
  await untilRequestsSettle(page);
  await page.setFetchRules([]);
  await expect(page.getByTestId('perio-card-facts')).toHaveText(MARISOL_FACTS);
  await expectStagedOnServer(STAGED_PATIENT, chosen);
}, NOTHING_TO_UNDO);
