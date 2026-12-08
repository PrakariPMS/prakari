import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload, PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { recallDay } from '../src/lib/chart/banner.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  dropChartRecord,
  officeLocal,
  openChartAsClinician,
  pageJson,
  reloadIntoPerio,
  signInClinician,
} from './chart.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-perio-carry', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Owen Mbeki';
const CARRIED_DEPTH = 5;
const CARRIED_RECESSION = 2;
const MEASURED_DEPTH = 3;
const DAYS_BEFORE = 6;
const NO_EARLIER_SENTENCE = 'No earlier exam to carry forward.';
const BETWEEN_ARCHES_MIN_PX = 30;
const LEGEND_LINE_MAX_PX = 20;
const TRANSPARENT = 'rgba(0, 0, 0, 0)';

let chartId = '';

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function sourceDay(): Promise<string> {
  const date = new Date(`${await today()}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() - DAYS_BEFORE);
  return date.toISOString().slice(0, 10);
}

async function postCommand(command: Record<string, unknown>): Promise<string> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
  return (response.body as { command_id: string }).command_id;
}

async function recordOn(examOn: string, entries: Array<Record<string, unknown>>): Promise<void> {
  await postCommand({
    command: 'record_perio_readings',
    input: { chart_id: chartId, exam_on: examOn, entries },
  });
}

function entry(tooth: number, site: string, extra: Record<string, unknown>): Record<string, unknown> {
  return { teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: null, bleeding: null, ...extra };
}

async function recordSource(): Promise<void> {
  await recordOn(await sourceDay(), [
    entry(14, 'MB', { depth_mm: CARRIED_DEPTH, bleeding: true, recession_mm: CARRIED_RECESSION }),
    entry(14, 'DB', { under_threshold: true }),
    entry(3, 'B', { depth_mm: 4 }),
    entry(3, 'DB', { depth_mm: 4 }),
    entry(3, 'MB', { depth_mm: 4 }),
  ]);
}

async function exams(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function todaysExam(): Promise<PerioExamPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  const exam = response.body as PerioExamPayload | null;
  assert.ok(exam);
  assert.equal(exam.exam_on, await today());
  return exam;
}

async function markEveryExamInError(): Promise<void> {
  for (const row of await exams()) {
    if (row.status === 'entered_in_error') continue;
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
  }
}

async function openPerio(): Promise<void> {
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

async function prepare(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [markEveryExamInError]));
}

async function sourceLabel(): Promise<string> {
  return recallDay(await sourceDay(), await today());
}

async function carryByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'r', 't']);
  await confirmWithY(
    page,
    'Carry forward',
    `Start today's exam from the ${await sourceLabel()} exam? Depth, bleeding and recession are copied as carried values until remeasured.`,
  );
  await expect(page.getByTestId('chart-toast')).toContainText(`Carried forward the ${await sourceLabel()} exam`);
  await expect(page.getByTestId('perio-exam-date')).toContainText('carried from');
}

type Look = { fontStyle: string; color: string };

async function depthLook(tooth: number, site: string): Promise<Look> {
  return page.getByTestId(`perio-site-${tooth}-${site}`).locator('.depth').evaluate((element) => {
    const style = getComputedStyle(element);
    return { fontStyle: style.fontStyle, color: style.color };
  });
}

test('with no earlier exam the carry row is disabled with its sentence, and an exam entered in error is no source', async () => {
  await prepare();
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toContainText(NO_EARLIER_SENTENCE);
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  await assertNoCommandPosts(page, cursor);
  await page.press('Escape');
  await page.press('Escape');
  await recordSource();
  await markEveryExamInError();
  await reloadIntoPerio(page);
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toContainText(NO_EARLIER_SENTENCE);
});

test('an earlier exam that holds only carried values is no source, so the row falls back to the older measured exam and then goes disabled', async () => {
  await prepare();
  await recordSource();
  const source = (await exams()).filter((row) => row.status !== 'entered_in_error')[0];
  const middle = new Date(`${await today()}T00:00:00Z`);
  middle.setUTCDate(middle.getUTCDate() - 3);
  await postCommand({
    command: 'carry_forward_perio_exam',
    input: { chart_id: chartId, exam_on: middle.toISOString().slice(0, 10), from_exam_id: source.id },
  });
  const listed = (await exams()).filter((row) => row.status !== 'entered_in_error');
  assert.deepEqual(listed.map((row) => row.carry_source), [false, true]);
  await openPerio();
  await pressSequence(page, ['Control+Space', 'r', 't']);
  await confirmWithY(
    page,
    'Carry forward',
    `Start today's exam from the ${await sourceLabel()} exam? Depth, bleeding and recession are copied as carried values until remeasured.`,
  );
  await expect(page.getByTestId('perio-exam-date')).toContainText(`carried from ${await sourceLabel()}`);
  await page.pressUndo();
  await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
  await postCommand({ command: 'enter_in_error', stream: { perio_exam: source.id }, reason: 'test cleanup' });
  await reloadIntoPerio(page);
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toContainText(NO_EARLIER_SENTENCE);
});

test('carrying forward by keys starts today from the last exam, shows every carried part grey italic with a hollow bleeding dot and labels it, and counts none of it', async () => {
  await prepare();
  await recordSource();
  await openPerio();
  await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
  await carryByKeys();
  const day = await sourceLabel();
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`Exam ${shortDate(await today())} · carried from ${day}`);
  await expect(page.getByTestId('perio-carried-legend')).toHaveText(`grey italic = carried from the ${day} exam, not remeasured`);
  const cell = page.getByTestId('perio-site-14-MB');
  await expect(cell).toHaveAttribute('data-carried', 'true');
  await expect(cell).toHaveAttribute('data-depth', String(CARRIED_DEPTH));
  await expect(cell).toHaveAttribute('aria-label', `Tooth 14 MB, ${CARRIED_DEPTH} mm, bleeding, carried from ${day} exam, not remeasured`);
  await expect(page.getByTestId('perio-rec-14-MB')).toHaveText(String(CARRIED_RECESSION));
  await expect(page.getByTestId('perio-rec-14-MB')).toHaveAttribute('data-carried', 'true');
  await expect(page.getByTestId('perio-rec-14-MB')).toHaveAttribute(
    'aria-label',
    `Tooth 14 MB recession, carried from ${day} exam, not remeasured`,
  );
  await expect(page.getByTestId('perio-cal-14-MB')).toHaveText('');
  const dot = await page.getByTestId('perio-bleed-14-MB').evaluate((element) => {
    const style = getComputedStyle(element);
    return { fill: style.backgroundColor, ring: style.borderTopColor, width: style.borderTopWidth };
  });
  assert.equal(dot.fill, TRANSPARENT);
  assert.notEqual(dot.ring, TRANSPARENT);
  assert.notEqual(dot.width, '0px');
  const carried = await depthLook(14, 'MB');
  assert.equal(carried.fontStyle, 'italic');
  const under = page.getByTestId('perio-site-14-DB');
  await expect(under).toHaveAttribute('data-carried', 'true');
  await expect(under).toHaveAttribute('data-under', 'true');
  await expect(under.locator('.depth')).toHaveText('–');
  const exam = await todaysExam();
  assert.equal(exam.sites_assessed, 0);
  const listed = (await exams()).find((row) => row.id === exam.id);
  assert.equal(listed?.sites_assessed, 0);
  assert.equal(listed?.coverage, 'partial');
  assert.equal(await page.getByTestId('perio-card').locator('[data-carried]').count(), 0);
});

test('a measured reading replaces a carried part in plain ink, and what is not remeasured stays carried and uncounted', async () => {
  await prepare();
  await recordSource();
  await openPerio();
  await carryByKeys();
  await recordOn(await today(), [
    { teeth: { first: 3, last: 3 }, sites: ['DB', 'B', 'MB'], depth_mm: MEASURED_DEPTH, bleeding: null, fill_empty_only: true },
    entry(14, 'MB', { bleeding: false }),
  ]);
  await reloadIntoPerio(page);
  const day = await sourceLabel();
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`Exam ${shortDate(await today())} · carried from ${day}`);
  const measured = page.getByTestId('perio-site-3-B');
  await expect(measured).toHaveAttribute('data-carried', 'false');
  await expect(measured).toHaveAttribute('data-depth', String(MEASURED_DEPTH));
  await expect(measured).toHaveAttribute('aria-label', `Tooth 3 B, ${MEASURED_DEPTH} mm`);
  const replaced = await depthLook(3, 'B');
  const stillCarried = await depthLook(14, 'MB');
  assert.equal(replaced.fontStyle, 'normal');
  assert.equal(stillCarried.fontStyle, 'italic');
  assert.notEqual(replaced.color, stillCarried.color);
  const half = page.getByTestId('perio-site-14-MB');
  await expect(half).toHaveAttribute('data-depth', String(CARRIED_DEPTH));
  await expect(half).toHaveAttribute('data-carried', 'true');
  await expect(page.getByTestId('perio-bleed-14-MB')).toHaveCount(0);
  const exam = await todaysExam();
  assert.equal(exam.sites_assessed, 3);
});

test('the toast Undo takes the carried exam back until a reading stands, and then it is refused and the exam stays', async () => {
  await prepare();
  await recordSource();
  await openPerio();
  await carryByKeys();
  await expect(page.getByTestId('chart-undo')).toBeVisible();
  const carriedId = (await todaysExam()).id;
  await page.pressUndo();
  await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
  assert.equal((await exams()).find((row) => row.id === carriedId)?.status, 'entered_in_error');
  await carryByKeys();
  const second = await todaysExam();
  assert.notEqual(second.id, carriedId);
  await recordOn(await today(), [entry(3, 'L', { depth_mm: MEASURED_DEPTH })]);
  await page.pressUndo();
  await expect(page.getByTestId('quick-line-error')).toHaveText(
    "Readings stand on this exam, so the carry-forward can't be undone. Mark the exam entered in error instead.",
  );
  assert.equal((await todaysExam()).status, 'recorded');
  assert.equal((await todaysExam()).id, second.id);
});

test('the carry row is listed only on New exam of the perio tab, never on the odontogram and never on a shown exam', async () => {
  await prepare();
  await recordSource();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toHaveCount(0);
  await page.press('Escape');
  await page.press('Escape');
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toContainText('Carry forward last exam');
  await page.press('Escape');
  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('1');
  await expect(page.getByTestId('perio-exam-date')).not.toContainText('New exam');
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toHaveCount(0);
});

test('a user without chart.record sees the carry row dimmed naming the permission, and nothing posts', async () => {
  await prepare();
  await recordSource();
  await dropChartRecord(page);
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'r']);
  await expect(page.getByTestId('menu-row-record.carry')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.carry')).toContainText('Needs clinical charting access');
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Record');
  await assertNoCommandPosts(page, cursor);
});

test('the legend line the carried exam adds leaves the grid unscrolled and the arches as far apart as on any other exam', async () => {
  await prepare();
  await recordSource();
  await page.setViewport(1600, 950);
  await openPerio();
  const measure = () =>
    page.getByTestId('perio-grid').evaluate((element) => {
      const grid = element as HTMLElement;
      const boxOf = (testId: string) => (grid.querySelector(`[data-testid="${testId}"]`) as HTMLElement).getBoundingClientRect();
      return {
        scrolls: grid.scrollHeight - grid.clientHeight,
        betweenArches: boxOf('perio-site-25-L').top - boxOf('perio-cal-8-L').bottom,
        legendBottom: (grid.querySelector('[data-testid="perio-carried-legend"]') as HTMLElement | null)?.getBoundingClientRect().bottom ?? null,
        firstArchTop: (grid.querySelector('[data-testid="perio-arch-upper"]') as HTMLElement).getBoundingClientRect().top,
      };
    });
  const plain = await measure();
  await carryByKeys();
  const carried = await measure();
  assert.ok(carried.scrolls <= 1, `the carried grid scrolls by ${carried.scrolls}px`);
  assert.ok(carried.betweenArches >= BETWEEN_ARCHES_MIN_PX, `only ${carried.betweenArches}px between the arches`);
  assert.ok(carried.legendBottom !== null && carried.legendBottom <= carried.firstArchTop, 'the carried legend overlaps the upper arch');
  assert.ok(plain.scrolls <= 1);
  const cost = plain.betweenArches - carried.betweenArches;
  assert.ok(cost > 0 && cost <= LEGEND_LINE_MAX_PX, `the carried legend costs ${cost}px between the arches`);
});
