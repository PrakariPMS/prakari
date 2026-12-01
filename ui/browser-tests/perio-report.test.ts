import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ChartHeaderPayload, ChartStatePayload, PerioExamPayload, PerioExamSummaryPayload, ReportPayload } from '../src/lib/api/types.ts';
import { PERIO_CAL_FORMULA } from '../src/lib/chart/perioGrid.ts';
import { GENERAL_FAILURE_SENTENCES } from '../src/lib/failureText.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { chartIdNamed, officeLocal, openChartAsClinician, openDayBook, pageJson, signInClinician } from './chart.ts';
import { waitDeadline } from './deadline.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence, runKeyboardTest, selectVisitWithKeys } from './keyboard.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';
import { internalError } from './stubs.ts';

const page = new Browser('prakari-perio-report', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Owen Mbeki';
const DATED_PATIENT = 'Marisol Vega';
const ALL_SITES = ['DB', 'B', 'MB', 'DL', 'L', 'ML'];
const ABSENT_TOOTH = 10;
const MOLARS = [1, 2, 3, 14, 15, 16, 17, 18, 19, 30, 31, 32];
const SOURCE_EXAM_ON = '2020-01-06';
const OLDER_EXAM_ON = '2019-03-04';
const NEW_EXAM_SENTENCE = 'No perio exam to print.';
const IN_ERROR_SENTENCE = 'This exam was entered in error and is not printed.';
const LANDSCAPE_LETTER = { width: 980, height: 740 };

let chartId = '';
let findingIds: string[] = [];
let baselineExamIds = new Set<string>();

async function postCommand(command: Record<string, unknown>): Promise<string> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
  return (response.body as { command_id: string }).command_id;
}

async function chartState(): Promise<ChartStatePayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/state`);
  assert.equal(response.ok, true);
  return response.body as ChartStatePayload;
}

async function serverToday(): Promise<string> {
  return (await chartState()).as_of;
}

async function chartHeader(): Promise<ChartHeaderPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/header`);
  assert.equal(response.ok, true);
  return response.body as ChartHeaderPayload;
}

async function exams(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await serverToday()}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function examPayload(examId: string): Promise<PerioExamPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${examId}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamPayload;
}

function bleedingPercent(exam: PerioExamPayload): string {
  assert.ok(exam.bleeding_pct_tenths !== null);
  return `${Math.floor(exam.bleeding_pct_tenths / 10)}.${exam.bleeding_pct_tenths % 10}%`;
}

async function removeCreatedExams(): Promise<void> {
  const created = (await exams())
    .filter((row) => row.status !== 'entered_in_error' && !baselineExamIds.has(row.id))
    .sort((left, right) => right.exam_on.localeCompare(left.exam_on));
  for (const row of created) {
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
  }
}

async function undoFindings(): Promise<void> {
  const ids = findingIds.reverse();
  findingIds = [];
  for (const id of ids) {
    await postCommand({ command: 'undo', undone_command_id: id, reason: 'test cleanup' });
  }
}

async function recordMissing(tooth: number, observedOn: string): Promise<void> {
  const id = await postCommand({
    command: 'record_finding',
    input: {
      chart_id: chartId,
      finding_type: 'missing',
      observed_on: observedOn,
      target: { numbering_system: 'universal', tooth: String(tooth), surfaces: null, region_kind: null, region: null },
      material: null,
      alloy: null,
      label: null,
      missing_reason: null,
    },
  });
  findingIds.push(id);
}

async function examOn(day: string): Promise<string> {
  const found = (await exams()).find((row) => row.exam_on === day && row.status !== 'entered_in_error');
  assert.ok(found, `no exam on ${day}`);
  return found.id;
}

async function recordOn(day: string, entries: Array<Record<string, unknown>>): Promise<string> {
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: day, entries } });
  return examOn(day);
}

function everySite(first: number, last: number, extra: Record<string, unknown>): Record<string, unknown> {
  return { teeth: { first, last }, sites: ALL_SITES, depth_mm: null, bleeding: null, ...extra };
}

async function recordShallowExam(day: string, depth: number): Promise<string> {
  return recordOn(day, [{ teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: depth, bleeding: null }]);
}

type WorstCase = { examId: string; today: string };

async function recordWorstCase(): Promise<WorstCase> {
  const today = await serverToday();
  const sourceId = await recordOn(SOURCE_EXAM_ON, [
    everySite(1, 32, { depth_mm: 10, bleeding: true, suppuration: true, recession_mm: 3 }),
  ]);
  await postCommand({
    command: 'carry_forward_perio_exam',
    input: { chart_id: chartId, exam_on: today, from_exam_id: sourceId },
  });
  const examId = await examOn(today);
  await postCommand({
    command: 'add_perio_readings',
    exam_id: examId,
    entries: [
      everySite(1, 7, { depth_mm: 11, bleeding: true, suppuration: true, recession_mm: 4 }),
      everySite(9, 16, { depth_mm: 11, bleeding: true, suppuration: true, recession_mm: 4 }),
      { teeth: { first: 8, last: 8 }, sites: ['DB'], depth_mm: 4, bleeding: null },
      { teeth: { first: 8, last: 8 }, sites: ['B'], depth_mm: 5, bleeding: null },
      { teeth: { first: 8, last: 8 }, sites: ['MB'], depth_mm: 3, bleeding: null },
      { teeth: { first: 8, last: 8 }, sites: ['DL', 'L', 'ML'], depth_mm: 2, bleeding: null },
      { teeth: { first: 1, last: 32 }, sites: ['B'], depth_mm: null, bleeding: null, mobility: 3 },
      ...MOLARS.map((tooth) => ({ teeth: { first: tooth, last: tooth }, sites: ['B'], depth_mm: null, bleeding: null, furcation: 3 })),
    ],
  });
  await postCommand({ command: 'stage_perio_exam', exam_id: examId, stage: 3, grade: 'B' });
  await postCommand({ command: 'record_bone_loss', exam_id: examId, bone_loss_pct: 33 });
  await recordMissing(ABSENT_TOOTH, today);
  return { examId, today };
}

async function prepare(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
  baselineExamIds = new Set((await exams()).map((row) => row.id));
}

async function openPerio(): Promise<void> {
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await page.evalScript(COUNT_PRINTS);
}

async function printReportByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', 'x']);
}

async function printed(): Promise<number> {
  return (await page.evalScript('globalThis.__printed')).result as number;
}

async function waitForPrinted(expected: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    if ((await printed()) === expected) return;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(await printed(), expected);
}

async function printPostsAfter(cursor: number): Promise<FetchEntry[]> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes('/perio/print'));
}

async function waitForPrintPost(cursor: number, done: boolean): Promise<FetchEntry[]> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const posts = await printPostsAfter(cursor);
    if (posts.length > 0 && (!done || posts.every((entry) => entry.done))) return posts;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  return printPostsAfter(cursor);
}

async function underPrint<T>(inspect: string): Promise<T> {
  return (await page.evalScript(underPrintRules(inspect))).result as T;
}

async function pickMenuRow(text: string, skipToggle = false): Promise<void> {
  const rows = (await page.locator('[data-testid^="menu-row-"]').allTextContents()).map((row) => row.trim());
  const index = rows.findIndex((row) => row.includes(text) && /^\d /.test(row) && !(skipToggle && row.startsWith('e ')));
  assert.ok(index >= 0, `no keyed menu row names ${text}: ${rows.join(' | ')}`);
  await page.press(rows[index].slice(0, 1));
}

async function pickExamByDate(day: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await pickMenuRow(shortDate(day));
  await expect(page.getByTestId('perio-exam-date')).toContainText(shortDate(day));
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [removeCreatedExams, undoFindings]));
}

test('v x calls window.print once and draws the report head with the patient, the dates, the coverage and the formula line', async () => {
  await prepare();
  const { examId, today } = await recordWorstCase();
  const exam = await examPayload(examId);
  await openPerio();
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  await printReportByKeys();
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  await waitForPrinted(1);
  assert.equal(await printed(), 1);
  assert.equal(exam.coverage, 'partial');
  assert.deepEqual(exam.absent_teeth, [ABSENT_TOOTH]);
  const lines = await page.getByTestId('perio-report-line').allTextContents();
  assert.equal((await chartState()).birth_date, null);
  assert.deepEqual(lines, [
    'Periodontal exam report',
    `${PATIENT} · chart ${(await chartHeader()).chart_number}`,
    `Exam ${shortDate(today)} · In progress, not finished`,
    `Coverage: ${exam.sites_assessed}/${exam.sites_eligible} sites assessed · partial`,
    `Bleeding on probing ${bleedingPercent(exam)} of probed sites (${exam.bleeding_sites} of ${exam.sites_assessed})`,
    `No readings on the exam date (missing, unerupted or pontic): #${ABSENT_TOOTH}`,
    `Recorded by ${exam.recorded_by.join(', ')}`,
    `${exam.sites_carried} sites show values carried from the ${shortDate(SOURCE_EXAM_ON)} exam, not remeasured`,
    'Stage III · Grade B · bone loss 33% (as entered; not computed)',
    `Printed ${shortDate(today)} · measurements in mm`,
  ]);
  assert.ok(exam.recorded_by.length > 0);
  assert.ok(exam.sites_carried > 0);
  assert.ok(exam.sites_assessed < exam.sites_eligible);
  const notes = await page.getByTestId('perio-print-notes').text();
  assert.ok(notes.includes(PERIO_CAL_FORMULA));
  assert.ok(notes.includes(`Italic underlined = carried from the ${shortDate(SOURCE_EXAM_ON)} exam, not remeasured.`));
});

test('under the print rules the shell hides everything but the chart, the chart hides its header, tabs, picker, quick line and silhouettes, and the report and the grid show', async () => {
  await prepare();
  await recordWorstCase();
  await openPerio();
  const shown = await underPrint<{ others: string[]; visible: Record<string, boolean> }>(`(() => {
    const visible = (selector) => {
      const node = document.querySelector(selector);
      return node !== null && node.checkVisibility();
    };
    const shell = document.querySelector('.app-shell');
    const others = Array.from(shell.children).filter((child) => child.getAttribute('data-testid') !== 'chart');
    return {
      others: others.map((child) => getComputedStyle(child).display),
      visible: {
        banner: visible('[data-testid=chart] > .bar'),
        tabs: visible('[data-testid=perio-tab]'),
        picker: visible('[data-testid=perio-exams]'),
        commandBar: visible('[data-testid=command-bar]'),
        quickLine: visible('[data-testid=quick-line]'),
        silhouette: visible('[data-testid=perio-silhouette-8]'),
        report: visible('[data-testid=perio-report]'),
        grid: visible('[data-testid=perio-grid]'),
        cell: visible('[data-testid=perio-site-8-B]'),
        chart: visible('[data-testid=chart]'),
      },
    };
  })()`);
  assert.ok(shown.others.length >= 2);
  assert.deepEqual(shown.others, shown.others.map(() => 'none'));
  assert.deepEqual(shown.visible, {
    banner: false,
    tabs: false,
    picker: false,
    commandBar: false,
    quickLine: false,
    silhouette: false,
    report: true,
    grid: true,
    cell: true,
    chart: true,
  });
});

test('under the print rules a carried depth is italic and underlined, depths of 6 mm and more sit in a 2 px black box, 4 and 5 mm are bold and 3 mm is not, and the marks are borders', async () => {
  await prepare();
  await recordWorstCase();
  await openPerio();
  const marks = await underPrint<Record<string, Record<string, string>>>(`(() => {
    const style = (testId, inner) => {
      const node = document.querySelector('[data-testid=' + testId + ']');
      const target = inner === undefined ? node : node.querySelector(inner);
      const computed = getComputedStyle(target);
      return {
        fontStyle: computed.fontStyle,
        decoration: computed.textDecorationLine,
        weight: computed.fontWeight,
        border: computed.borderTopWidth + ' ' + computed.borderTopColor,
        radius: computed.borderTopLeftRadius,
        background: computed.backgroundColor,
      };
    };
    return {
      carriedDepth: style('perio-site-20-B', '.depth'),
      measuredDepth: style('perio-site-5-B', '.depth'),
      deepCell: style('perio-site-5-B'),
      fourCell: style('perio-site-8-DB'),
      fiveCell: style('perio-site-8-B'),
      threeCell: style('perio-site-8-MB'),
      measuredBleed: style('perio-bleed-5-B'),
      carriedBleed: style('perio-bleed-20-B'),
      suppuration: style('perio-pus-5-B'),
      carriedRec: style('perio-rec-20-B'),
      measuredRec: style('perio-rec-5-B'),
    };
  })()`);
  assert.deepEqual([marks.carriedDepth.fontStyle, marks.carriedDepth.decoration], ['italic', 'underline']);
  assert.deepEqual([marks.measuredDepth.fontStyle, marks.measuredDepth.decoration], ['normal', 'none']);
  assert.deepEqual([marks.carriedRec.fontStyle, marks.carriedRec.decoration], ['italic', 'underline']);
  assert.deepEqual([marks.measuredRec.fontStyle, marks.measuredRec.decoration], ['normal', 'none']);
  assert.equal(marks.deepCell.border, '2px rgb(0, 0, 0)');
  assert.equal(marks.deepCell.background, 'rgb(255, 255, 255)');
  assert.deepEqual([marks.fourCell.weight, marks.fiveCell.weight, marks.threeCell.weight], ['800', '800', '400']);
  assert.equal(marks.fourCell.border, '1px rgb(136, 136, 136)');
  assert.equal(marks.threeCell.border, '1px rgb(136, 136, 136)');
  assert.equal(marks.measuredBleed.border, '2px rgb(0, 0, 0)');
  assert.equal(marks.measuredBleed.background, 'rgba(0, 0, 0, 0)');
  assert.equal(marks.carriedBleed.border, '1px rgb(0, 0, 0)');
  assert.equal(marks.suppuration.radius, '0px');
});

test('at a 980 by 740 landscape page the worst exam with two-digit depths, furcation, mobility and all ten head lines fit one page and no depth overflows its cell', async () => {
  await prepare();
  await recordWorstCase();
  await openPerio();
  await page.setViewport(LANDSCAPE_LETTER.width, LANDSCAPE_LETTER.height);
  const fit = await underPrint<{ bottom: number; scrollHeight: number; scrollWidth: number; overflowing: number; depths: number; furcations: number; mobilities: number; lines: number }>(`(() => {
    const overflowing = Array.from(document.querySelectorAll('.depth')).filter((depth) => {
      const range = document.createRange();
      range.selectNodeContents(depth);
      return range.getBoundingClientRect().width > depth.parentElement.clientWidth;
    }).length;
    return {
      bottom: document.querySelector('[data-testid=chart]').getBoundingClientRect().bottom,
      scrollHeight: document.documentElement.scrollHeight,
      scrollWidth: document.documentElement.scrollWidth,
      overflowing,
      depths: document.querySelectorAll('.depth').length,
      furcations: document.querySelectorAll('[data-testid^=perio-furc-]').length,
      mobilities: document.querySelectorAll('[data-testid^=perio-mob-]').length,
      lines: document.querySelectorAll('[data-testid=perio-report-line]').length,
    };
  })()`);
  assert.equal(fit.lines, 10);
  assert.equal(fit.furcations, MOLARS.length);
  assert.equal(fit.mobilities, 31);
  assert.equal(fit.depths, 192);
  assert.equal(fit.overflowing, 0);
  assert.ok(fit.bottom <= LANDSCAPE_LETTER.height, `the report ends at ${fit.bottom}px`);
  assert.ok(fit.scrollHeight <= LANDSCAPE_LETTER.height, `the page scrolls to ${fit.scrollHeight}px`);
  assert.ok(fit.scrollWidth <= LANDSCAPE_LETTER.width, `the page is ${fit.scrollWidth}px wide`);
});

const MEASURED_MOLARS = MOLARS.filter((tooth) => tooth <= 16);
const PRINT_WIDTHS = [LANDSCAPE_LETTER.width, 1280];
const MIN_DEPTH_CLEARANCE = 0.75;
const MARK_SIDE = 4;
const ROUND_DIGIT_DESCENT = 0.071;

type PrintedFigures = {
  fourFigureCells: number;
  crowded: string[];
  pastContentBox: string[];
  pastDashes: string[];
  clearances: number[];
  markSizes: string[];
};

const MEASURE_PRINTED_FIGURES = `(() => {
  const glyphBox = (figure) => {
    const style = getComputedStyle(figure);
    const context = document.createElement('canvas').getContext('2d');
    context.font = style.fontWeight + ' ' + style.fontSize + ' ' + style.fontFamily;
    const metrics = context.measureText((figure.textContent ?? '').trim());
    const line = figure.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(figure);
    const run = range.getBoundingClientRect();
    const content = metrics.fontBoundingBoxAscent + metrics.fontBoundingBoxDescent;
    const baseline = line.top + (Number.parseFloat(style.lineHeight) - content) / 2 + metrics.fontBoundingBoxAscent;
    return { left: run.left, right: run.right, top: baseline - metrics.actualBoundingBoxAscent, bottom: baseline + metrics.actualBoundingBoxDescent };
  };
  const selectors = ['.depth', '.bleed', '.pus', '.furc'];
  const result = { fourFigureCells: 0, crowded: [], pastContentBox: [], pastDashes: [], clearances: [], markSizes: [] };
  for (const cell of document.querySelectorAll('[data-testid^=perio-site-]')) {
    const id = cell.getAttribute('data-testid');
    const box = cell.getBoundingClientRect();
    const border = Number.parseFloat(getComputedStyle(cell).borderTopWidth);
    const content = { left: box.left + border, right: box.right - border, top: box.top + border, bottom: box.bottom - border };
    const drawn = [];
    for (const selector of selectors) {
      const figure = cell.querySelector(selector);
      if (figure === null) continue;
      const glyph = selector === '.depth' || selector === '.furc';
      const rect = glyph ? glyphBox(figure) : figure.getBoundingClientRect();
      drawn.push({ selector, rect });
      if (rect.left < content.left - 0.01 || rect.right > content.right + 0.01 || rect.top < content.top - 0.01 || rect.bottom > content.bottom + 0.01) result.pastContentBox.push(id + ' ' + selector);
      if (rect.bottom > content.bottom - 2 + (glyph ? ${ROUND_DIGIT_DESCENT} : 0) || rect.top < content.top + 2) result.pastDashes.push(id + ' ' + selector);
      if (selector === '.bleed' || selector === '.pus') {
        const size = figure.getBoundingClientRect();
        result.markSizes.push(size.width.toFixed(2) + 'x' + size.height.toFixed(2));
      }
    }
    for (let index = 0; index < drawn.length; index += 1) {
      for (const second of drawn.slice(index + 1)) {
        const first = drawn[index];
        const meets = first.rect.left < second.rect.right - 0.01 && first.rect.right > second.rect.left + 0.01 && first.rect.top < second.rect.bottom - 0.01 && first.rect.bottom > second.rect.top + 0.01;
        if (meets) result.crowded.push(id + ' ' + first.selector + ' ' + second.selector);
      }
    }
    const depth = drawn.find((item) => item.selector === '.depth');
    const marks = drawn.filter((item) => item.selector !== '.depth').map((item) => item.rect.top);
    if (depth && marks.length > 0) result.clearances.push(Math.min(...marks) - depth.rect.bottom);
    if (drawn.length === selectors.length) result.fourFigureCells += 1;
  }
  return result;
})()`;

test('under the print rules at 980 and 1280 wide every cell of the worst exam draws its depth, bleeding dot, suppuration square and furcation figure clear of one another, inside the content box and above the dashes, as 4 px marks', async () => {
  await prepare();
  await recordWorstCase();
  await openPerio();
  for (const width of PRINT_WIDTHS) {
    await page.setViewport(width, LANDSCAPE_LETTER.height);
    const seen = await underPrint<PrintedFigures>(MEASURE_PRINTED_FIGURES);
    const where = `at ${width}`;
    assert.equal(seen.fourFigureCells, MEASURED_MOLARS.length, where);
    assert.deepEqual(seen.crowded, [], where);
    assert.deepEqual(seen.pastContentBox, [], where);
    assert.deepEqual(seen.pastDashes, [], where);
    assert.ok(seen.clearances.length > 0 && Math.min(...seen.clearances) >= MIN_DEPTH_CLEARANCE, `${where}: depth ink ends ${Math.min(...seen.clearances)} px above the marks`);
    assert.deepEqual([...new Set(seen.markSizes)], [`${MARK_SIDE}.00x${MARK_SIDE}.00`], where);
  }
});

test('a chart with no perio exam dims the print row with its reason and v x prints nothing', async () => {
  await prepare();
  await openPerio();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-row-view.print_exam')).toContainText(NEW_EXAM_SENTENCE);
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  assert.equal(await printed(), 0);
  assert.deepEqual(await printPostsAfter(cursor), []);
});

test('v x on a past finished exam prints it with the finish date in the office zone and no carried lines', async () => {
  await prepare();
  const olderId = await recordShallowExam(OLDER_EXAM_ON, 5);
  await postCommand({ command: 'finish_perio_exam', exam_id: olderId, acknowledge_incomplete: true });
  const exam = await examPayload(olderId);
  assert.equal(exam.status, 'finished');
  assert.ok(exam.finished_at !== null);
  const finishedOn = (await officeLocal(page, exam.finished_at)).slice(0, 10);
  await openPerio();
  await pickExamByDate(OLDER_EXAM_ON);
  await printReportByKeys();
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  await waitForPrinted(1);
  assert.equal(await printed(), 1);
  const lines = await page.getByTestId('perio-report-line').allTextContents();
  assert.equal(lines[2], `Exam ${shortDate(OLDER_EXAM_ON)} · Finished ${shortDate(finishedOn)} · incomplete`);
  assert.equal(lines.some((line) => line.includes('carried')), false);
  assert.equal((await page.getByTestId('perio-print-notes').text()).includes('Italic underlined'), false);
});

test('v x on the New exam heading is disabled with no exam to print and prints nothing', async () => {
  await prepare();
  await recordShallowExam(OLDER_EXAM_ON, 5);
  await openPerio();
  await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
  await expect(page.getByTestId('perio-report')).toHaveCount(0);
  const statusBefore = await page.getByTestId('chart-status').count();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await expect(page.getByTestId('menu-row-view.print_exam')).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-view.print_exam')).toHaveText(NEW_EXAM_SENTENCE);
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await expect(page.getByTestId('chart-status')).toHaveCount(statusBefore);
  await expect(page.getByTestId('perio-report')).toHaveCount(0);
  assert.equal(await printed(), 0);
  assert.deepEqual(await printPostsAfter(cursor), []);
});

test('v x on an exam entered in error says so and prints nothing, and the report is not in the page', async () => {
  await prepare();
  const mistaken = await recordShallowExam(OLDER_EXAM_ON, 5);
  await recordShallowExam(SOURCE_EXAM_ON, 5);
  await postCommand({ command: 'enter_in_error', stream: { perio_exam: mistaken }, reason: 'test mistake' });
  await openPerio();
  await pressSequence(page, ['Control+Space', 'v', 'e', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await pickMenuRow('entered in error', true);
  await expect(page.locator('[data-testid=perio-exam][aria-pressed=true]')).toHaveCount(1);
  const shownId = await page.locator('[data-testid=perio-exam][aria-pressed=true]').attribute('data-exam-id');
  assert.ok(shownId !== null);
  assert.equal((await examPayload(shownId)).status, 'entered_in_error');
  await expect(page.getByTestId('perio-report')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await printReportByKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(IN_ERROR_SENTENCE);
  assert.equal(await printed(), 0);
  assert.deepEqual(await printPostsAfter(cursor), []);
});

test('v x while comparing prints the comparison, and with Compare off prints the exam report', async () => {
  await prepare();
  await recordShallowExam(OLDER_EXAM_ON, 5);
  await recordShallowExam(SOURCE_EXAM_ON, 6);
  await openPerio();
  await pickExamByDate(SOURCE_EXAM_ON);
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  await pressSequence(page, ['Control+Space', 'v', 'm']);
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', 'true');
  await expect(page.getByTestId('perio-report-line').nth(2)).toHaveText(
    `Exam ${shortDate(SOURCE_EXAM_ON)} compared with ${shortDate(OLDER_EXAM_ON)} · In progress, not finished`,
  );
  await printReportByKeys();
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await waitForPrinted(1);
  assert.equal(await printed(), 1);
  await pressSequence(page, ['Control+Space', 'v', 'm']);
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', 'false');
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  await expect(page.getByTestId('perio-report-line').nth(2)).toHaveText(
    `Exam ${shortDate(SOURCE_EXAM_ON)} · In progress, not finished`,
  );
  await printReportByKeys();
  await waitForPrinted(2);
  assert.equal(await printed(), 2);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  assert.equal(await page.locator('[data-testid^="perio-tooth-change-"]').count(), 0);
  const legends = await underPrint<{ present: Record<string, boolean>; visible: Record<string, boolean> }>(`(() => {
    const ids = ['perio-secondary-legend', 'perio-cal-formula'];
    const present = {};
    const visible = {};
    for (const id of ids) {
      const node = document.querySelector('[data-testid=' + id + ']');
      present[id] = node !== null;
      visible[id] = node !== null && node.checkVisibility();
    }
    return { present, visible };
  })()`);
  assert.deepEqual(legends.present, { 'perio-secondary-legend': true, 'perio-cal-formula': true });
  assert.deepEqual(legends.visible, { 'perio-secondary-legend': false, 'perio-cal-formula': false });
});

const SHELL_DISPLAYS = `Array.from(document.querySelector('.app-shell').children).map((child) => getComputedStyle(child).display)`;

async function assertPrintRulesHideNothingInShell(): Promise<void> {
  const before = (await page.evalScript(SHELL_DISPLAYS)).result as string[];
  const under = await underPrint<string[]>(SHELL_DISPLAYS);
  assert.ok(before.length >= 2);
  assert.deepEqual(under, before);
  assert.equal(under.includes('none'), false);
}

test('on the odontogram tab the print rules hide nothing in the shell', async () => {
  await prepare();
  await recordShallowExam(OLDER_EXAM_ON, 5);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await assertPrintRulesHideNothingInShell();
});

test('on the schedule with no card open the print rules hide nothing in the shell', async () => {
  await signInClinician(page);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('daysheet-card')).toHaveCount(0);
  await expect(page.getByTestId('perio-report')).toHaveCount(0);
  await assertPrintRulesHideNothingInShell();
});

test('v x on a seeded exam of a patient with a birth date prints the patient line with the born date and the chart number', async () => {
  await signInClinician(page);
  chartId = await chartIdNamed(page, DATED_PATIENT);
  baselineExamIds = new Set((await exams()).map((row) => row.id));
  const state = await chartState();
  const header = await chartHeader();
  assert.ok(state.birth_date !== null);
  const newest = (await exams()).filter((row) => row.status !== 'entered_in_error').sort((a, b) => b.exam_on.localeCompare(a.exam_on))[0];
  assert.ok(newest);
  await openChartAsClinician(page, DATED_PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await page.evalScript(COUNT_PRINTS);
  await pickExamByDate(newest.exam_on);
  await printReportByKeys();
  await waitForPrinted(1);
  assert.equal(await printed(), 1);
  const lines = await page.getByTestId('perio-report-line').allTextContents();
  assert.equal(lines[1], `${DATED_PATIENT} · born ${shortDate(state.birth_date)} · chart ${header.chart_number}`);
});

const BREAK_GLASS_NOTE = 'Patient called about a report';

const SHOWS_CARD_ALONE = 'with the day sheet card open over a printable perio report the print rules show the card alone';

it(SHOWS_CARD_ALONE, () => runKeyboardTest(page, SHOWS_CARD_ALONE, showsCardAlone, () => [() => signInClinician(page), removeCreatedExams, undoFindings]));

async function showsCardAlone(): Promise<void> {
  await prepare();
  await recordShallowExam(await serverToday(), 5);
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const visit = (await liveBook(page)).appointments.find((entry) => entry.patient_name === PATIENT);
  assert.ok(visit, `no visit for ${PATIENT}`);
  await selectVisitWithKeys(page, visit);
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-title')).toHaveText('Schedule');
  await pressSequence(page, ['g', 'c']);
  await expect(page.getByTestId('menu-row-break-glass')).toBeVisible();
  await pressSequence(page, ['b', 'p']);
  await expect(page.getByTestId('menu-title')).toHaveText('Note');
  await page.pressText(BREAK_GLASS_NOTE);
  await page.press('Enter');
  await expect(page.getByTestId('appointment-toast')).toContainText('Break glass open until');
  await pressSequence(page, ['Control+Space', 'g', 'c']);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  await page.press('Control+Space');
  await expect(page.getByTestId('menu-title')).toBeVisible();
  await pressSequence(page, ['d', 's']);
  await expect(page.getByTestId('daysheet-card')).toBeVisible();
  await expect(page.getByTestId('perio-report')).toHaveCount(1);
  const shown = await underPrint<{ displays: Record<string, string>; visible: Record<string, boolean> }>(`(() => {
    const visible = (selector) => {
      const node = document.querySelector(selector);
      return node !== null && node.checkVisibility();
    };
    const displays = {};
    for (const child of document.querySelector('.app-shell').children) {
      displays[child.getAttribute('data-testid') ?? child.tagName] = getComputedStyle(child).display;
    }
    return {
      displays,
      visible: {
        card: visible('[data-testid=daysheet-card]'),
        report: visible('[data-testid=perio-report]'),
        chart: visible('[data-testid=chart]'),
      },
    };
  })()`);
  assert.deepEqual(shown.visible, { card: true, report: false, chart: false });
  const hidden = Object.entries(shown.displays).filter(([key]) => key !== 'daysheet-card');
  assert.ok(hidden.some(([key]) => key === 'chart'));
  assert.deepEqual(hidden.map(([, display]) => display), hidden.map(() => 'none'));
}

it('v x records the print on the server and then prints once', () => runKeyboardTest(page, 'v x records the print on the server and then prints once', recordAndPrint, () => [() => page.setFetchRules([]), () => signInClinician(page), removeCreatedExams, undoFindings]));

async function recordAndPrint(): Promise<void> {
  await prepare();
  const session = await pageJson(page, '/api/session');
  assert.equal(session.ok, true);
  const clinicianName = (session.body as { user_name: string }).user_name;
  const today = await serverToday();
  await recordShallowExam(OLDER_EXAM_ON, 4);
  await recordShallowExam(today, 5);
  const header = await chartHeader();
  await openPerio();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/perio/print', holdFirst: true, holdUntilReleased: true }]);
  const cursor = await page.fetchCursor();
  await printReportByKeys();
  const held = await waitForPrintPost(cursor, false);
  assert.equal(held.length, 1);
  assert.equal(held[0].done, false);
  assert.equal(await printed(), 0);
  await page.releaseHold();
  await waitForPrinted(1);
  const done = await waitForPrintPost(cursor, true);
  assert.equal(done.length, 1);
  assert.equal(done[0].method, 'POST');
  assert.equal(new URL(done[0].url, 'http://127.0.0.1').pathname, `/api/charts/${encodeURIComponent(chartId)}/perio/print`);
  assert.equal(done[0].status, 204);
  assert.equal(await printed(), 1);

  await page.setFetchRules([{ method: 'POST', urlIncludes: '/perio/print', holdFirst: true, holdUntilReleased: true }]);
  const staleCursor = await page.fetchCursor();
  await printReportByKeys();
  const staleHeld = await waitForPrintPost(staleCursor, false);
  assert.equal(staleHeld.length, 1);
  assert.equal(staleHeld[0].done, false);
  await pickExamByDate(OLDER_EXAM_ON);
  await page.releaseHold();
  const staleDone = await waitForPrintPost(staleCursor, true);
  assert.equal(staleDone.length, 1);
  assert.equal(staleDone[0].status, 204);
  assert.equal(await printed(), 1);

  await page.setFetchRules([]);
  await openDayBook(page, DEMO_USERS.manager);
  const auditResponse = await pageJson(
    page,
    `/api/reports/patient_audit?patient_id=${encodeURIComponent(header.patient_id)}&from=${encodeURIComponent(today)}&to=${encodeURIComponent(today)}`,
  );
  assert.equal(auditResponse.ok, true);
  const audit = auditResponse.body as ReportPayload;
  const printRows = audit.rows.filter((row) => row.cells[2] === 'print_perio_report');
  assert.ok(printRows.length >= 1, `expected a print_perio_report row on the trail, got ${JSON.stringify(audit.rows)}`);
  assert.equal(printRows[0].cells[1], clinicianName);
  assert.equal(printRows[0].cells[3], 'chart');
  assert.equal(printRows[0].cells[7], 'success');
}

test('when the print record fails nothing prints and the chart says so', async () => {
  await prepare();
  await recordShallowExam(await serverToday(), 5);
  await openPerio();
  await page.setFetchRules([{ method: 'POST', urlIncludes: '/perio/print', respond: internalError() }]);
  const firstCursor = await page.fetchCursor();
  await printReportByKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(GENERAL_FAILURE_SENTENCES.serverError);
  const failed = await waitForPrintPost(firstCursor, true);
  assert.equal(failed.length, 1);
  assert.equal(failed[0].status, 500);
  assert.equal(await printed(), 0);

  await page.setFetchRules([{ method: 'POST', urlIncludes: '/perio/print', failRequest: true }]);
  const secondCursor = await page.fetchCursor();
  await printReportByKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(GENERAL_FAILURE_SENTENCES.noAnswer);
  const dropped = await waitForPrintPost(secondCursor, true);
  assert.equal(dropped.length, 1);
  assert.equal(await printed(), 0);
});
