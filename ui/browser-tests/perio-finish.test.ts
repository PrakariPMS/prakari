import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload, PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { recallDay } from '../src/lib/chart/banner.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  delay,
  dropChartRecord,
  officeLocal,
  openChartAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { demoRole } from './demo-users.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-perio-finish', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Owen Mbeki';
const FIRST_DEPTH = 3;
const REVISED_DEPTH = 6;
const FINISHED_SENTENCE = 'This exam is finished. Revise it with a reason.';
const NO_EXAM_SENTENCE = 'No perio exam to finish.';
const ALL_SITES = ['DB', 'B', 'MB', 'DL', 'L', 'ML'];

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

async function record(entries: Array<Record<string, unknown>>): Promise<void> {
  await postCommand({
    command: 'record_perio_readings',
    input: { chart_id: chartId, exam_on: await today(), entries },
  });
}

function oneSite(tooth: number, site: string, depth: number): Record<string, unknown> {
  return { teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: depth, bleeding: null };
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

async function listedExam(): Promise<PerioExamSummaryPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.ok, true);
  const listed = (response.body as PerioExamSummaryPayload[]).find((exam) => exam.id !== undefined && exam.status !== 'entered_in_error');
  assert.ok(listed);
  return listed;
}

async function depthAt(tooth: number, site: string): Promise<number | null> {
  const found = (await liveExam()).sites.find((reading) => reading.tooth === tooth && reading.site === site);
  return found?.depth_mm ?? null;
}

async function recordWholeMouth(): Promise<void> {
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  const absent = (await liveExam()).absent_teeth;
  const eligible = Array.from({ length: 32 }, (_, index) => index + 1).filter((tooth) => !absent.includes(tooth));
  await record(eligible.map((tooth) => ({ teeth: { first: tooth, last: tooth }, sites: ALL_SITES, depth_mm: FIRST_DEPTH, bleeding: null })));
}

async function markInError(): Promise<void> {
  const exam = await currentExam();
  if (exam === null || exam.status === 'entered_in_error') return;
  await postCommand({ command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' });
}

async function openPerio(): Promise<void> {
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

async function dayLabel(): Promise<string> {
  return recallDay((await liveExam()).exam_on, await today());
}

async function prepare(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [markInError]));
}

async function cardState(): Promise<{ text: string; bottom: number }> {
  const card = page.getByTestId('perio-card');
  return {
    text: (await card.evaluate((element) => element.textContent ?? '')) as string,
    bottom: (await card.evaluate((element) => element.getBoundingClientRect().bottom)) as number,
  };
}

test('an incomplete exam is finished by keys after a confirm that says it will be marked incomplete, and the heading, the picker and the read-only grid say so while the Perio card stays as it was', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  const before = await cardState();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  const counts = await listedExam();
  assert.equal(counts.sites_assessed, 1);
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await confirmWithY(
    page,
    'Finish exam',
    `Finish ${PATIENT}'s ${await dayLabel()} exam? 1 of ${counts.sites_eligible} sites assessed. It will be marked incomplete.`,
  );
  await expect(page.getByTestId('chart-toast')).toContainText(`Finished ${PATIENT}'s ${await dayLabel()} exam as incomplete`);
  await expect(page.getByTestId('chart-undo')).toHaveCount(0);
  assert.equal((await liveExam()).status, 'finished');
  const day = shortDate((await liveExam()).exam_on);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`Exam ${day} · Finished · incomplete`);
  await expect(page.getByTestId('perio-exam')).toHaveText(`${day} · Finished · incomplete · 1/${counts.sites_eligible} sites assessed`);
  await expect(page.getByTestId('perio-readonly')).toBeVisible();
  assert.equal(await page.getByTestId('quick-line').evaluate((element) => (element as HTMLInputElement).readOnly), true);
  await expect(page.getByTestId('perio-exam-new')).toHaveCount(0);
  await page.press('p');
  await expect(page.getByTestId('odontogram')).toBeVisible();
  assert.deepEqual(await cardState(), before);
});

test('a whole-mouth exam is finished by keys after a confirm that names the counts and not an incompleteness', async () => {
  await prepare();
  await recordWholeMouth();
  await openPerio();
  const counts = await listedExam();
  assert.equal(counts.coverage, 'complete');
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await confirmWithY(
    page,
    'Finish exam',
    `Finish ${PATIENT}'s ${await dayLabel()} exam? ${counts.sites_eligible} of ${counts.sites_eligible} sites assessed.`,
  );
  await expect(page.getByTestId('chart-toast')).toContainText(`Finished ${PATIENT}'s ${await dayLabel()} exam`);
  await expect(page.getByTestId('chart-toast')).not.toContainText('incomplete');
  const day = shortDate((await liveExam()).exam_on);
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`Exam ${day} · Finished`);
  await expect(page.getByTestId('perio-exam')).toHaveText(`${day} · Finished · ${counts.sites_eligible}/${counts.sites_eligible} sites assessed`);
});

test('a whole-mouth exam whose last site is under threshold is complete, finishes with no incompleteness and shows the site as a dash', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  const absent = (await liveExam()).absent_teeth;
  const eligible = Array.from({ length: 32 }, (_, index) => index + 1).filter((tooth) => !absent.includes(tooth));
  const entries = eligible.map((tooth) => ({
    teeth: { first: tooth, last: tooth },
    sites: tooth === 14 ? ALL_SITES.filter((site) => site !== 'MB') : ALL_SITES,
    depth_mm: FIRST_DEPTH,
    bleeding: null,
  }));
  await record([
    ...entries,
    { teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: null, under_threshold: true, bleeding: null },
  ]);
  await openPerio();
  const counts = await listedExam();
  assert.equal(counts.sites_assessed, counts.sites_eligible);
  assert.equal(counts.coverage, 'complete');
  assert.equal(await depthAt(14, 'MB'), null);
  const cell = page.getByTestId('perio-site-14-MB');
  await expect(cell).toHaveAttribute('data-under', 'true');
  await expect(cell.locator('.depth')).toHaveText('–');
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await confirmWithY(
    page,
    'Finish exam',
    `Finish ${PATIENT}'s ${await dayLabel()} exam? ${counts.sites_eligible} of ${counts.sites_eligible} sites assessed.`,
  );
  const day = shortDate((await liveExam()).exam_on);
  await expect(page.getByTestId('perio-exam')).toHaveText(`${day} · Finished · ${counts.sites_eligible}/${counts.sites_eligible} sites assessed`);
});

test('Escape at the finish confirm posts nothing and leaves the exam open for readings', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Finish exam');
  await page.press('Escape');
  await assertNoCommandPosts(page, cursor);
  assert.equal((await liveExam()).status, 'recorded');
  await expect(page.getByTestId('perio-readonly')).toHaveCount(0);
});

test('Delete on a site of a finished exam shows the finished sentence and posts nothing, and r s says the exam is already finished', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await postCommand({ command: 'finish_perio_exam', exam_id: (await liveExam()).id, acknowledge_incomplete: true });
  await openPerio();
  const cell = page.getByTestId('perio-site-14-MB');
  await page.press('Enter');
  for (let guard = 0; guard < 60; guard += 1) {
    if ((await cell.evaluate((element) => element === document.activeElement)) === true) break;
    await page.press('ArrowRight');
  }
  await page.press('Enter');
  await expect(cell).toHaveAttribute('aria-pressed', 'true');
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(FINISHED_SENTENCE);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await depthAt(14, 'MB'), FIRST_DEPTH);
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await expect(page.getByTestId('chart-status')).toHaveText('This exam is already finished.');
  await assertNoCommandPosts(page, cursor);
});

test('a finished exam is revised by keys with a reason and stays finished', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await postCommand({ command: 'finish_perio_exam', exam_id: (await liveExam()).id, acknowledge_incomplete: true });
  await openPerio();
  const cell = page.getByTestId('perio-site-14-MB');
  await page.press('Enter');
  for (let guard = 0; guard < 60; guard += 1) {
    if ((await cell.evaluate((element) => element === document.activeElement)) === true) break;
    await page.press('ArrowRight');
  }
  await page.press('Enter');
  await pressSequence(page, ['Control+Space', 'r', 'v']);
  await answer(page, 'Corrected values', String(REVISED_DEPTH));
  await answer(page, 'Reason', 'probe slipped');
  await confirmWithY(page, 'Revise perio values', `Revise #14 MB to ${REVISED_DEPTH} on ${PATIENT}'s ${await dayLabel()} exam?`);
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', String(REVISED_DEPTH));
  assert.equal((await liveExam()).status, 'finished');
  assert.equal(await depthAt(14, 'MB'), REVISED_DEPTH);
});

test('a patient with no perio exam sees the finish row disabled with the no-exam sentence and nothing posts', async () => {
  await signInClinician(page);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.finish')).toContainText(NO_EXAM_SENTENCE);
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  await assertNoCommandPosts(page, cursor);
});

test('the finish row is not listed on the odontogram tab', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.stage')).toBeVisible();
  await expect(page.getByTestId('menu-row-record.finish')).toHaveCount(0);
});

test('a user without chart.record sees the finish row dimmed naming the permission, and nothing posts', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await dropChartRecord(page);
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.finish')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.finish')).toContainText('Needs clinical charting access');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  await assertNoCommandPosts(page, cursor);
  assert.equal((await liveExam()).status, 'recorded');
});

const RELOAD_FAILED_SENTENCE =
  'Could not refresh the chart, so what it shows may be out of date. Reopen the chart to refresh it.';

function finishPosts(log: Awaited<ReturnType<Browser['fetchLog']>>) {
  return log.filter(
    (entry) => entry.method === 'POST' && entry.url.includes('/commands') && entry.requestBody.includes('finish_perio_exam'),
  );
}

test('a refused finish whose chart reload answers 401 signs out', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await openPerio();
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Finish exam');
  await postCommand({ command: 'finish_perio_exam', exam_id: (await liveExam()).id, acknowledge_incomplete: true });
  await page.evalScript('globalThis.__pkPerioFinishRefused401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/entries', holdFirst: true, holdUntilReleased: true, respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('y');
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const slice = (await page.fetchLog()).slice(cursor);
      const posts = finishPosts(slice).filter((entry) => entry.done);
      const reloadStarted = slice.some((entry) => entry.method === 'GET' && entry.url.includes('/entries'));
      if (posts.length >= 1 && reloadStarted) break;
      await delay(50);
    }
    const posts = finishPosts((await page.fetchLog()).slice(cursor));
    assert.equal(posts.length, 1);
    assert.equal(posts[0].status, 409);
    await page.setFetchRules([{ method: 'GET', urlIncludes: '/api/session', respond: unauthenticated }]);
    await page.releaseHold();
    await expect(demoRole(page, 'Dentist')).toBeVisible();
    assert.equal((await page.evalScript('globalThis.__pkPerioFinishRefused401 === true')).result, false);
  } finally {
    await page.releaseHold().catch(() => undefined);
    await page.setFetchRules([]);
  }
});

test('a finished exam whose chart reload answers 401 keeps its notice and stays signed in', async () => {
  await prepare();
  await record([oneSite(14, 'MB', FIRST_DEPTH)]);
  await openPerio();
  const day = await dayLabel();
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Finish exam');
  await page.evalScript('globalThis.__pkPerioFinishLanded401 = true');
  const unauthenticated = { status: 401, body: { error: 'unauthenticated', message: null } };
  await page.setFetchRules([
    { method: 'GET', urlIncludes: '/entries', respond: unauthenticated },
    { method: 'GET', urlIncludes: '/api/session', respond: unauthenticated },
  ]);
  const cursor = await page.fetchCursor();
  try {
    await page.press('y');
    const deadline = Date.now() + waitDeadline();
    while (Date.now() < deadline) {
      const slice = (await page.fetchLog()).slice(cursor);
      if (slice.some((entry) => entry.method === 'GET' && entry.url.includes('/entries') && entry.done)) break;
      await delay(50);
    }
    await expect(page.getByTestId('chart-toast')).toHaveText(
      `Recorded: Finished ${PATIENT}'s ${day} exam as incomplete. ${RELOAD_FAILED_SENTENCE}`,
    );
    await expect(page.getByTestId('chart')).toBeVisible();
    await expect(demoRole(page, 'Dentist')).toHaveCount(0);
    assert.equal((await page.evalScript('globalThis.__pkPerioFinishLanded401 === true')).result, true);
    const posts = finishPosts((await page.fetchLog()).slice(cursor));
    assert.equal(posts.length, 1);
    assert.equal(posts[0].ok, true);
    await page.setFetchRules([]);
    assert.equal((await liveExam()).status, 'finished');
  } finally {
    await page.setFetchRules([]);
  }
});
