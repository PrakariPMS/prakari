import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ChartEntryPayload, ChartHeaderPayload, ChartStatePayload, PerioComparisonPayload, PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchRule } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  delay,
  officeLocal,
  openChart,
  openChartAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-perio-compare', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PLAIN = 'Owen Mbeki';
const WORST = 'Marisol Vega';
const MINUS = '−';
const UNDER_LABEL = 'assessed, exact depth not recorded under threshold protocol';
const NO_PREVIOUS = 'No earlier exam with measured values to compare with.';
const NO_EXAM = 'No perio exam to compare.';
const IN_ERROR = 'This exam was entered in error; there is nothing to compare.';
const VIEWPORTS: ReadonlyArray<readonly [number, number]> = [
  [1280, 800],
  [1600, 950],
  [1920, 1080],
];
const FIT_SLACK_PX = 0.5;

let chartId = '';
let findingIds: string[] = [];
let createdExamIds: string[] = [];
let extractionBaseline: string[] | null = null;

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function daysBefore(days: number): Promise<string> {
  const date = new Date(`${await today()}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() - days);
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

function entry(tooth: number, site: string, extra: Record<string, unknown>): Record<string, unknown> {
  return { teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: null, bleeding: null, ...extra };
}

async function recordOn(examOn: string, entries: Array<Record<string, unknown>>): Promise<void> {
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: examOn, entries } });
}

async function recordFinding(findingType: string, tooth: string, observedOn: string): Promise<void> {
  const id = await postCommand({
    command: 'record_finding',
    input: {
      chart_id: chartId,
      finding_type: findingType,
      observed_on: observedOn,
      target: { numbering_system: 'universal', tooth, surfaces: null, region_kind: null, region: null },
      material: null,
      alloy: null,
      label: null,
      missing_reason: null,
    },
  });
  findingIds.push(id);
}

async function exams(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function examOn(day: string): Promise<PerioExamSummaryPayload> {
  const found = (await exams()).find((row) => row.exam_on === day && row.status !== 'entered_in_error');
  assert.ok(found, `no exam on ${day}`);
  createdExamIds.push(found.id);
  return found;
}

async function comparisonOf(examId: string): Promise<PerioComparisonPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${examId}/comparison`);
  assert.equal(response.ok, true);
  return response.body as PerioComparisonPayload;
}

async function chartState(): Promise<ChartStatePayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/state`);
  assert.equal(response.ok, true);
  return response.body as ChartStatePayload;
}

async function chartHeader(): Promise<ChartHeaderPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/header`);
  assert.equal(response.ok, true);
  return response.body as ChartHeaderPayload;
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

async function underPrint<T>(inspect: string): Promise<T> {
  return (await page.evalScript(underPrintRules(inspect))).result as T;
}

async function toothEntries(tooth: string): Promise<ChartEntryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/entries`);
  assert.equal(response.ok, true);
  return (response.body as ChartEntryPayload[]).filter((row) => row.tooth === tooth);
}

async function undoExtraction(): Promise<void> {
  if (extractionBaseline === null) return;
  const before = extractionBaseline;
  extractionBaseline = null;
  for (const row of await toothEntries(EXTRACTION_TOOTH_NUMBER)) {
    if (before.includes(row.id) || row.undo_command_id === null) continue;
    await postCommand({ command: 'undo', undone_command_id: row.undo_command_id, reason: 'test cleanup' });
  }
}

async function removeCreatedExams(): Promise<void> {
  const ids = createdExamIds;
  createdExamIds = [];
  const left: string[] = [];
  let failure: unknown = null;
  for (const row of await exams()) {
    if (row.status === 'entered_in_error' || !ids.includes(row.id)) continue;
    try {
      await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
    } catch (error) {
      left.push(row.id);
      failure ??= error;
    }
  }
  if (left.length > 0) throw new Error(`exams left behind: ${left.join(', ')}: ${String(failure)}`);
}

async function undoFindings(): Promise<void> {
  const ids = findingIds.reverse();
  findingIds = [];
  const left: string[] = [];
  let failure: unknown = null;
  for (const id of ids) {
    try {
      await postCommand({ command: 'undo', undone_command_id: id, reason: 'test cleanup' });
    } catch (error) {
      left.push(id);
      failure ??= error;
    }
  }
  if (left.length > 0) throw new Error(`findings left behind: ${left.join(', ')}: ${String(failure)}`);
}

async function prepare(patient = PLAIN): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, patient);
}

async function openPerio(patient = PLAIN): Promise<void> {
  await openChartAsClinician(page, patient);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [undoExtraction, removeCreatedExams, undoFindings]));
}

type Standard = {
  oldest: string;
  previous: string;
  bleedingOnly: string;
  shown: string;
  shownId: string;
  previousId: string;
  eligible: number;
};

async function recordStandard(): Promise<Standard> {
  const shown = await today();
  const oldest = await daysBefore(60);
  const previous = await daysBefore(40);
  const bleedingOnly = await daysBefore(20);
  await recordFinding('missing', '10', await daysBefore(50));
  await recordOn(oldest, [entry(14, 'MB', { depth_mm: 7 })]);
  const oldestExam = await examOn(oldest);
  await postCommand({
    command: 'carry_forward_perio_exam',
    input: { chart_id: chartId, exam_on: previous, from_exam_id: oldestExam.id },
  });
  await recordOn(previous, [
    entry(3, 'MB', { depth_mm: 4 }),
    entry(3, 'B', { depth_mm: 5 }),
    entry(3, 'DB', { depth_mm: 4 }),
    entry(3, 'ML', { under_threshold: true }),
    entry(3, 'L', { depth_mm: 4 }),
  ]);
  await recordFinding('existing_implant', '9', await daysBefore(10));
  await recordFinding('existing_implant', '10', shown);
  await recordOn(bleedingOnly, [entry(3, 'DL', { bleeding: true })]);
  await recordOn(shown, [
    entry(3, 'MB', { depth_mm: 6 }),
    entry(3, 'B', { depth_mm: 3 }),
    entry(3, 'DB', { depth_mm: 4 }),
    entry(3, 'DL', { depth_mm: 5 }),
    entry(3, 'ML', { depth_mm: 5 }),
    entry(3, 'L', { under_threshold: true }),
    entry(14, 'MB', { depth_mm: 8 }),
    entry(9, 'B', { depth_mm: 5 }),
    entry(10, 'B', { depth_mm: 5 }),
  ]);
  const shownExam = await examOn(shown);
  const previousExam = await examOn(previous);
  await examOn(bleedingOnly);
  const eligible = (await comparisonOf(shownExam.id)).counts.sites_eligible;
  return { oldest, previous, bleedingOnly, shown, shownId: shownExam.id, previousId: previousExam.id, eligible };
}

async function openMenuView(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-title')).toHaveText('View');
}

async function toggleCompareByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', 'm']);
}

async function expectComparing(on: boolean): Promise<void> {
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', on ? 'true' : 'false');
}

async function onCell(): Promise<boolean> {
  return page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid?.startsWith('perio-site-') ?? false);
}

async function jump(line: string, tooth: number, site: string): Promise<void> {
  await untilRequestsSettle(page);
  if (await onCell()) await page.press('Escape');
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
  await page.press('Enter');
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

const MESIAL_ON_LEFT = (tooth: number): boolean => tooth >= 9 && tooth <= 24;

async function focusSite(tooth: number, site: string): Promise<void> {
  if (site !== 'L' && site !== 'B') {
    await jump(`${tooth} ${site.toLowerCase()}`, tooth, site);
    return;
  }
  const edge = site === 'B' ? (MESIAL_ON_LEFT(tooth) ? 'mb' : 'db') : MESIAL_ON_LEFT(tooth) ? 'ml' : 'dl';
  await jump(`${tooth} ${edge}`, tooth, edge.toUpperCase());
  await page.press('ArrowRight');
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

async function focusWhileComparing(tooth: number, site: string): Promise<void> {
  if (await onCell()) await page.press('Escape');
  await toggleCompareByKeys();
  await expectComparing(false);
  await focusSite(tooth, site);
  await page.press('Escape');
  await toggleCompareByKeys();
  await expectComparing(true);
  await page.press('Enter');
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

async function inkOf(testId: string): Promise<{ fontStyle: string; color: string }> {
  return page.getByTestId(testId).evaluate((element) => {
    const style = getComputedStyle(element);
    return { fontStyle: style.fontStyle, color: style.color };
  });
}

async function commandPostsSince(cursor: number): Promise<number> {
  return (await page.fetchLog())
    .slice(cursor)
    .filter((logged) => logged.method === 'POST' && logged.url.includes('/commands')).length;
}

async function requestsTo(path: string): Promise<number> {
  return (await page.fetchLog()).filter((entryLog) => entryLog.url.includes(path)).length;
}

test('v m swaps the Rec and CAL rows for the previous depth and the signed change, skips an earlier exam that holds only bleeding, and swaps legend row two for the counts and both dates', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await expectComparing(false);
  await expect(page.getByTestId('perio-rec-3-MB')).toBeVisible();
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toContainText('Compare with previous exam');
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('aria-pressed', 'false');
  await page.press('m');
  await expectComparing(true);
  await expect(page.getByTestId('perio-prev-3-MB')).toHaveText('4');
  await expect(page.getByTestId('perio-change-3-MB')).toHaveText('+2');
  await expect(page.getByTestId('perio-prev-3-B')).toHaveText('5');
  await expect(page.getByTestId('perio-change-3-B')).toHaveText(`${MINUS}2`);
  await expect(page.getByTestId('perio-prev-3-DB')).toHaveText('4');
  await expect(page.getByTestId('perio-change-3-DB')).toHaveText('0');
  await expect(page.getByTestId('perio-compare-counts')).toHaveText(
    `3 of ${exam.eligible} sites compared · 1 deeper · 1 shallower · 1 same`,
  );
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(
    `PD mm: ${shortDate(exam.shown)}; under it ${shortDate(exam.previous)}; change; by each tooth number: mean change`,
  );
  await expect(page.getByTestId('perio-rec-3-MB')).toHaveCount(0);
  await expect(page.getByTestId('perio-cal-3-MB')).toHaveCount(0);
  await expect(page.getByTestId('perio-secondary-legend')).toHaveCount(0);
  await expect(page.getByTestId('perio-cal-formula')).toHaveCount(0);
  const hidden = await page.getByTestId('perio-prev-3-MB').evaluate((element) => {
    const row = (element as unknown as Element).parentElement as HTMLElement;
    return row.getAttribute('aria-hidden');
  });
  assert.equal(hidden, 'true');
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('aria-pressed', 'true');
  await page.press('m');
  await expectComparing(false);
  await expect(page.getByTestId('perio-rec-3-MB')).toBeVisible();
  await expect(page.getByTestId('perio-prev-3-MB')).toHaveCount(0);
  await expect(page.getByTestId('perio-secondary-legend')).toBeVisible();
});

test('v x while comparing prints the comparison once, with the previous depth and the signed change of a worsened site, an improved site and an unchanged site, the counts, both dates and the patient, and hides the shell', async () => {
  await prepare();
  const exam = await recordStandard();
  const state = await chartState();
  const header = await chartHeader();
  assert.equal(state.birth_date, null);
  assert.equal(state.as_of, exam.shown);
  assert.equal(header.patient_name, PLAIN);
  await openPerio();
  await page.evalScript(COUNT_PRINTS);
  await toggleCompareByKeys();
  await expectComparing(true);
  await pressSequence(page, ['Control+Space', 'v', 'x']);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await waitForPrinted(1);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  const shown = shortDate(exam.shown);
  const previous = shortDate(exam.previous);
  const lines = await page.getByTestId('perio-report-line').allTextContents();
  assert.equal(lines[0], 'Periodontal exam report');
  assert.equal(lines[1], `${PLAIN} · chart ${header.chart_number}`);
  assert.equal(lines[2], `Exam ${shown} compared with ${previous} · In progress, not finished`);
  assert.equal(lines[lines.length - 1], `Printed ${shown} · measurements in mm`);
  const paper = await underPrint<{
    shell: string[];
    visible: Record<string, boolean>;
    text: Record<string, string | null>;
    ink: Record<string, string>;
  }>(`(() => {
    const visible = (selector) => {
      const node = document.querySelector(selector);
      return node !== null && node.checkVisibility();
    };
    const text = (selector) => {
      const node = document.querySelector(selector);
      return node === null ? null : node.textContent;
    };
    const ink = (selector) => {
      const node = document.querySelector(selector);
      return node === null ? '' : getComputedStyle(node).color;
    };
    const shell = document.querySelector('.app-shell');
    const others = Array.from(shell.children).filter((child) => child.getAttribute('data-testid') !== 'chart');
    return {
      shell: others.map((child) => getComputedStyle(child).display),
      visible: {
        banner: visible('[data-testid=chart] > .bar'),
        tabs: visible('[data-testid=perio-tab]'),
        picker: visible('[data-testid=perio-exams]'),
        commandBar: visible('[data-testid=command-bar]'),
        quickLine: visible('[data-testid=quick-line]'),
        silhouette: visible('[data-testid=perio-silhouette-3]'),
        report: visible('[data-testid=perio-report]'),
        grid: visible('[data-testid=perio-grid]'),
        chart: visible('[data-testid=chart]'),
        notes: visible('[data-testid=perio-print-notes]'),
        rec: visible('[data-testid=perio-rec-3-MB]'),
        'perio-prev-3-MB': visible('[data-testid=perio-prev-3-MB]'),
        'perio-prev-3-B': visible('[data-testid=perio-prev-3-B]'),
        'perio-prev-3-DB': visible('[data-testid=perio-prev-3-DB]'),
        worse: visible('[data-testid=perio-change-3-MB]'),
        improved: visible('[data-testid=perio-change-3-B]'),
        same: visible('[data-testid=perio-change-3-DB]'),
        counts: visible('[data-testid=perio-compare-counts]'),
        dates: visible('[data-testid=perio-compare-legend]'),
        tooth: visible('[data-testid=perio-tooth-change-3]'),
      },
      text: {
        prevWorse: text('[data-testid=perio-prev-3-MB]'),
        worse: text('[data-testid=perio-change-3-MB]'),
        prevImproved: text('[data-testid=perio-prev-3-B]'),
        improved: text('[data-testid=perio-change-3-B]'),
        prevSame: text('[data-testid=perio-prev-3-DB]'),
        same: text('[data-testid=perio-change-3-DB]'),
        counts: text('[data-testid=perio-compare-counts]'),
        dates: text('[data-testid=perio-compare-legend]'),
        tooth: text('[data-testid=perio-tooth-change-3]'),
      },
      ink: {
        worse: ink('[data-testid=perio-change-3-MB]'),
        improved: ink('[data-testid=perio-change-3-B]'),
        same: ink('[data-testid=perio-change-3-DB]'),
      },
    };
  })()`);
  assert.ok(paper.shell.length >= 2);
  assert.deepEqual(paper.shell, paper.shell.map(() => 'none'));
  assert.deepEqual(paper.visible, {
    banner: false,
    tabs: false,
    picker: false,
    commandBar: false,
    quickLine: false,
    silhouette: false,
    report: true,
    grid: true,
    chart: true,
    notes: false,
    rec: false,
    'perio-prev-3-MB': true,
    'perio-prev-3-B': true,
    'perio-prev-3-DB': true,
    worse: true,
    improved: true,
    same: true,
    counts: true,
    dates: true,
    tooth: true,
  });
  assert.deepEqual(paper.text, {
    prevWorse: '4',
    worse: '+2',
    prevImproved: '5',
    improved: `${MINUS}2`,
    prevSame: '4',
    same: '0',
    counts: `3 of ${exam.eligible} sites compared · 1 deeper · 1 shallower · 1 same`,
    dates: `PD mm: ${shown}; under it ${previous}; change; by each tooth number: mean change`,
    tooth: '0.0',
  });
  assert.deepEqual(paper.ink, { worse: 'rgb(0, 0, 0)', improved: 'rgb(0, 0, 0)', same: 'rgb(0, 0, 0)' });
});

test("v m shows each tooth's mean change beside its number, signed to one decimal, and nothing for a tooth with no site compared", async () => {
  await prepare();
  const shown = await today();
  const previous = await daysBefore(40);
  const oldest = await daysBefore(60);
  await recordOn(oldest, [entry(8, 'L', { depth_mm: 4 })]);
  const oldestExam = await examOn(oldest);
  await postCommand({
    command: 'carry_forward_perio_exam',
    input: { chart_id: chartId, exam_on: previous, from_exam_id: oldestExam.id },
  });
  await recordOn(previous, [
    entry(3, 'MB', { depth_mm: 4 }),
    entry(3, 'B', { depth_mm: 5 }),
    entry(3, 'DB', { depth_mm: 3 }),
    entry(5, 'MB', { depth_mm: 4 }),
    entry(5, 'B', { depth_mm: 3 }),
    entry(8, 'MB', { under_threshold: true }),
    entry(14, 'MB', { depth_mm: 6 }),
    entry(14, 'B', { depth_mm: 6 }),
    entry(19, 'MB', { depth_mm: 3 }),
    entry(19, 'B', { depth_mm: 4 }),
    entry(19, 'DB', { depth_mm: 4 }),
    entry(19, 'DL', { depth_mm: 4 }),
    entry(30, 'MB', { depth_mm: 4 }),
    entry(30, 'B', { depth_mm: 3 }),
    entry(30, 'DB', { depth_mm: 3 }),
    entry(30, 'DL', { depth_mm: 3 }),
  ]);
  await recordOn(shown, [
    entry(3, 'MB', { depth_mm: 6 }),
    entry(3, 'B', { depth_mm: 4 }),
    entry(3, 'DB', { depth_mm: 3 }),
    entry(3, 'ML', { depth_mm: 4 }),
    entry(5, 'MB', { depth_mm: 4 }),
    entry(5, 'B', { depth_mm: 3 }),
    entry(8, 'MB', { depth_mm: 5 }),
    entry(8, 'L', { depth_mm: 6 }),
    entry(14, 'MB', { depth_mm: 4 }),
    entry(14, 'B', { depth_mm: 5 }),
    entry(19, 'MB', { depth_mm: 4 }),
    entry(19, 'B', { depth_mm: 4 }),
    entry(19, 'DB', { depth_mm: 4 }),
    entry(19, 'DL', { depth_mm: 4 }),
    entry(30, 'MB', { depth_mm: 3 }),
    entry(30, 'B', { depth_mm: 3 }),
    entry(30, 'DB', { depth_mm: 3 }),
    entry(30, 'DL', { depth_mm: 3 }),
  ]);
  await examOn(previous);
  await examOn(shown);
  await openPerio();
  await expect(page.getByTestId('perio-tooth-change-3')).toHaveCount(0);
  await toggleCompareByKeys();
  await expectComparing(true);
  await expect(page.getByTestId('perio-tooth-change-3')).toHaveText('+0.3');
  await expect(page.getByTestId('perio-tooth-change-3')).toHaveAttribute(
    'aria-label',
    'Tooth 3, mean probing depth change +0.3 mm over 3 compared sites',
  );
  await expect(page.getByTestId('perio-tooth-change-30')).toHaveText(`${MINUS}0.3`);
  await expect(page.getByTestId('perio-tooth-change-30')).toHaveAttribute(
    'aria-label',
    `Tooth 30, mean probing depth change ${MINUS}0.3 mm over 4 compared sites`,
  );
  await expect(page.getByTestId('perio-tooth-change-14')).toHaveText(`${MINUS}1.5`);
  await expect(page.getByTestId('perio-tooth-change-19')).toHaveText('+0.3');
  await expect(page.getByTestId('perio-tooth-change-5')).toHaveText('0.0');
  await expect(page.getByTestId('perio-tooth-change-5')).toHaveAttribute(
    'aria-label',
    'Tooth 5, mean probing depth change 0.0 mm over 2 compared sites',
  );
  await expect(page.getByTestId('perio-tooth-change-8')).toHaveText('');
  await expect(page.getByTestId('perio-tooth-change-8')).toHaveAttribute('aria-label', 'Tooth 8, no change shown');
  const positive = await inkOf('perio-tooth-change-3');
  const negative = await inkOf('perio-tooth-change-30');
  const zero = await inkOf('perio-tooth-change-5');
  assert.equal(negative.color, positive.color);
  assert.equal(zero.color, positive.color);
  await expect(page.getByTestId('perio-change-3-MB')).toHaveAttribute('data-change-direction', 'worsened');
  await expect(page.getByTestId('perio-dir-3-MB')).toHaveText('↑');
  await expect(page.getByTestId('perio-change-3-B')).toHaveAttribute('data-change-direction', 'improved');
  await expect(page.getByTestId('perio-dir-3-B')).toHaveText('↓');
  await expect(page.getByTestId('perio-change-3-DB')).toHaveAttribute('data-change-direction', 'unchanged');
  await expect(page.getByTestId('perio-dir-3-DB')).toHaveText('=');
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(
    `PD mm: ${shortDate(shown)}; under it ${shortDate(previous)}; change; by each tooth number: mean change`,
  );
});

test('a carried, an under, a not recorded, a tooth absent and a tooth changed site show their marks and say their words in the cell label and the command bar, and no site is compared', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  const previous = shortDate(exam.previous);
  const shown = shortDate(exam.shown);
  const none = { change: '' };
  const cases = [
    { tooth: 14, site: 'MB', prev: '7', state: 'carried', italic: true, ...none,
      label: `Tooth 14 MB, probing depth 7 mm carried, not remeasured on ${previous}, 8 mm on ${shown}, change unavailable`,
      bar: `Compare · #14 MB · ${previous}: 7 mm carried, not remeasured · ${shown}: 8 mm · no change shown` },
    { tooth: 3, site: 'ML', prev: '–', state: 'under', italic: false, ...none,
      label: `Tooth 3 ML, probing depth ${UNDER_LABEL} on ${previous}, 5 mm on ${shown}, change unavailable`,
      bar: `Compare · #3 ML · ${previous}: ${UNDER_LABEL} · ${shown}: 5 mm · no change shown` },
    { tooth: 3, site: 'DL', prev: '', state: 'not_recorded', italic: false, ...none,
      label: `Tooth 3 DL, probing depth not recorded on ${previous}, 5 mm on ${shown}, change unavailable`,
      bar: `Compare · #3 DL · ${previous}: not recorded · ${shown}: 5 mm · no change shown` },
    { tooth: 3, site: 'L', prev: '4', state: 'measured', italic: false, ...none,
      label: `Tooth 3 L, probing depth 4 mm on ${previous}, ${UNDER_LABEL} on ${shown}, change unavailable`,
      bar: `Compare · #3 L · ${previous}: 4 mm · ${shown}: ${UNDER_LABEL} · no change shown` },
    { tooth: 10, site: 'B', prev: '', state: 'tooth_absent', italic: false, ...none,
      label: `Tooth 10 B, probing depth tooth absent on ${previous}, 5 mm on ${shown}, change unavailable`,
      bar: `Compare · #10 B · ${previous}: tooth absent · ${shown}: 5 mm · no change shown` },
    { tooth: 9, site: 'B', prev: '', state: 'tooth_differs', italic: false, ...none,
      label: `Tooth 9 B, probing depth tooth changed on ${previous}, 5 mm on ${shown}, change unavailable`,
      bar: `Compare · #9 B · ${previous}: tooth changed · ${shown}: 5 mm · no change shown` },
  ];
  for (const found of cases) {
    const name = `${found.tooth} ${found.site}`;
    await expect(page.getByTestId(`perio-prev-${found.tooth}-${found.site}`)).toHaveText(found.prev);
    await expect(page.getByTestId(`perio-prev-${found.tooth}-${found.site}`)).toHaveAttribute('data-state', found.state);
    await expect(page.getByTestId(`perio-change-${found.tooth}-${found.site}`)).toHaveText(found.change);
    await expect(page.getByTestId(`perio-site-${found.tooth}-${found.site}`)).toHaveAttribute('aria-label', found.label);
    const look = await inkOf(`perio-prev-${found.tooth}-${found.site}`);
    assert.equal(look.fontStyle === 'italic', found.italic, `${name} italic`);
    await focusWhileComparing(found.tooth, found.site);
    await expect(page.getByTestId('chart-status')).toHaveText(found.bar);
  }
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute(
    'aria-label',
    `Tooth 3 MB, probing depth 4 mm on ${previous}, 6 mm on ${shown}, change +2 mm`,
  );
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute(
    'aria-label',
    `Tooth 3 B, probing depth 5 mm on ${previous}, 3 mm on ${shown}, change ${MINUS}2 mm`,
  );
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute(
    'aria-label',
    `Tooth 3 DB, probing depth 4 mm on ${previous}, 4 mm on ${shown}, change 0 mm`,
  );
  const inks = [
    await inkOf('perio-change-3-MB'),
    await inkOf('perio-change-3-B'),
    await inkOf('perio-change-3-DB'),
  ];
  assert.notEqual(inks[0].color, inks[1].color);
  assert.notEqual(inks[0].color, inks[2].color);
  assert.notEqual(inks[1].color, inks[2].color);
});

test('arrows move focus between sites and the command bar reads each one with both dates and the change', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  const previous = shortDate(exam.previous);
  const shown = shortDate(exam.shown);
  await focusWhileComparing(3, 'DB');
  await expect(page.getByTestId('chart-status')).toHaveText(`Compare · #3 DB · ${previous}: 4 mm · ${shown}: 4 mm · change 0 mm`);
  await page.press('ArrowRight');
  await expect(page.getByTestId('perio-site-3-B')).toBeFocused();
  await expect(page.getByTestId('chart-status')).toHaveText(`Compare · #3 B · ${previous}: 5 mm · ${shown}: 3 mm · change ${MINUS}2 mm`);
  await page.press('ArrowRight');
  await expect(page.getByTestId('perio-site-3-MB')).toBeFocused();
  await expect(page.getByTestId('chart-status')).toHaveText(`Compare · #3 MB · ${previous}: 4 mm · ${shown}: 6 mm · change +2 mm`);
});

test('while comparing the grid takes no readings, a digit posts nothing and the block sentence shows, and turning compare off lets the grid take them again', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  await focusWhileComparing(3, 'DB');
  const cursor = await page.fetchCursor();
  await page.press('7');
  await expect(page.getByTestId('chart-status')).toHaveText(
    `Probe · #3 DB · Comparing with the ${shortDate(exam.previous)} exam. Turn Compare off to enter readings. · Esc ends`,
  );
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '4');
  await page.press('Escape');
  await toggleCompareByKeys();
  await expectComparing(false);
  await jump('3 db', 3, 'DB');
  const posted = await page.fetchCursor();
  await page.press('7');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '7');
  assert.ok((await page.fetchLog()).slice(posted).some((logged) => logged.method === 'POST' && logged.url.includes('/commands')));
});

test('v e to another exam re-reads the comparison and redraws it for that exam, and an exam with no earlier measured exam turns compare off with its sentence', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(
    `PD mm: ${shortDate(exam.shown)}; under it ${shortDate(exam.previous)}; change; by each tooth number: mean change`,
  );
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('3');
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(
    `PD mm: ${shortDate(exam.previous)}; under it ${shortDate(exam.oldest)}; change; by each tooth number: mean change`,
  );
  await expect(page.getByTestId('perio-exam-date')).toContainText(shortDate(exam.previous));
  await expect(page.getByTestId('perio-prev-14-MB')).toHaveText('7');
  await expect(page.getByTestId('perio-prev-14-MB')).toHaveAttribute('data-state', 'measured');
  await expect(page.getByTestId('perio-change-14-MB')).toHaveText('');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute(
    'aria-label',
    `Tooth 14 MB, probing depth 7 mm on ${shortDate(exam.oldest)}, 7 mm carried, not remeasured on ${shortDate(exam.previous)}, change unavailable`,
  );
  await expect(page.getByTestId('perio-compare-counts')).toHaveText(/^0 of \d+ sites compared · 0 deeper · 0 shallower · 0 same$/);
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await page.press('4');
  await expect(page.getByTestId('perio-exam-date')).toContainText(shortDate(exam.oldest));
  await expectComparing(false);
  await expect(page.getByTestId('chart-status')).toHaveText(NO_PREVIOUS);
  await expect(page.getByTestId('perio-rec-3-MB')).toBeVisible();
});

test('while the comparison of another exam is being read the grid keeps the exam and the comparison that belong together, and shows the new pair once the read lands', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  const shownDate = shortDate(exam.shown);
  const previousDate = shortDate(exam.previous);
  await page.setFetchRules([{ urlIncludes: '/comparison', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await page.press('3');
  for (let look = 0; look < 5; look += 1) {
    await delay(120);
    const heading = await page.getByTestId('perio-exam-date').text();
    const legend = await page.getByTestId('perio-compare-legend').text();
    assert.ok(heading.includes(shownDate), `${heading} changed before its comparison landed`);
    assert.equal(
      legend,
      `PD mm: ${shownDate}; under it ${previousDate}; change; by each tooth number: mean change`,
      `${heading} drew ${legend}`,
    );
  }
  await page.releaseHold();
  await expect(page.getByTestId('perio-exam-date')).toContainText(previousDate);
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(
    `PD mm: ${previousDate}; under it ${shortDate(exam.oldest)}; change; by each tooth number: mean change`,
  );
  await page.setFetchRules([]);
});

test('a chart reload while comparing reads the comparison again', async () => {
  await prepare();
  const exam = await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  await expect(page.getByTestId('perio-change-3-B')).toHaveText(`${MINUS}2`);
  await recordOn(exam.shown, [entry(3, 'B', { depth_mm: 4 })]);
  await pressSequence(page, ['Control+Space', 'r', 's']);
  await expect(page.getByTestId('menu-title')).toHaveText('Finish exam');
  await page.press('y');
  await expect(page.getByTestId('perio-exam-date')).toContainText('Finished');
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '4');
  await expectComparing(true);
  await expect(page.getByTestId('perio-change-3-B')).toHaveText(`${MINUS}1`);
});

test('leaving the perio tab or the patient turns compare off', async () => {
  await prepare();
  await recordStandard();
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toHaveCount(0);
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expectComparing(false);
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('aria-pressed', 'false');
  await page.press('Escape');
  await page.press('Escape');
  await toggleCompareByKeys();
  await expectComparing(true);
  const other = await chartIdNamed(page, WORST);
  await page.endKeyboardOnly();
  await openChart(page, other);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await expectComparing(false);
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('aria-pressed', 'false');
});

async function untilExamReadHeld(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (!(await page.fetchLog()).slice(cursor).some((logged) => logged.url.includes('/perio/exams/') && !logged.done)) {
    assert.ok(Date.now() < deadline, 'the exam read was not held');
    await delay(50);
  }
}

async function pickThirdExamHeld(rule: Partial<FetchRule>): Promise<void> {
  await page.setFetchRules([{ urlIncludes: '/perio/exams/', method: 'GET', holdFirst: true, holdUntilReleased: true, ...rule }]);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await page.press('3');
  await untilExamReadHeld(cursor);
}

async function switchToChartNamed(name: string): Promise<void> {
  const other = await chartIdNamed(page, name);
  await page.evalScript(`window.location.hash = ${JSON.stringify(`#chart=${encodeURIComponent(other)}`)}`);
  await expect(page.getByTestId('quick-line')).toBeVisible();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

async function releaseAndSettle(): Promise<void> {
  await page.releaseHold();
  await untilRequestsSettle(page);
  await page.setFetchRules([]);
}

test('an exam read still in flight when the chart changes is dropped, so the other chart shows its own empty exam and compare names no exam instead of a failed read', async () => {
  await prepare(WORST);
  const exam = await recordStandard();
  await openPerio(WORST);
  await pickThirdExamHeld({});
  await switchToChartNamed(PLAIN);
  await releaseAndSettle();
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(exam.shown)}`);
  await expect(page.getByTestId('perio-readonly')).toHaveCount(0);
  await expect(page.locator('[data-testid^="perio-site-"]:not([data-depth=""])')).toHaveCount(0);
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toContainText(NO_EXAM);
  await page.press('m');
  await expectComparing(false);
});

test('an exam read still in flight with compare on when the chart changes is dropped, so the other chart shows its own exam with compare off and no compare sentence', async () => {
  await prepare(WORST);
  const exam = await recordStandard();
  await openPerio(WORST);
  await toggleCompareByKeys();
  await expectComparing(true);
  await pickThirdExamHeld({});
  await switchToChartNamed(PLAIN);
  await releaseAndSettle();
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(exam.shown)}`);
  await expectComparing(false);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await expect(page.locator('.failure')).toHaveCount(0);
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toContainText(NO_EXAM);
});

test('an exam read that fails after the chart changed shows no failure on the other chart', async () => {
  await prepare(WORST);
  const exam = await recordStandard();
  await openPerio(WORST);
  await pickThirdExamHeld({ respond: { status: 404, body: { error: 'not_found', message: null } } });
  await switchToChartNamed(PLAIN);
  await releaseAndSettle();
  await expect(page.getByTestId('perio-exam-date')).toHaveText(`New exam ${shortDate(exam.shown)}`);
  await expect(page.locator('.failure')).toHaveCount(0);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
});

test('an exam read that fails on the chart still shown reports the chart could not be loaded', async () => {
  await prepare(WORST);
  await recordStandard();
  await openPerio(WORST);
  await pickThirdExamHeld({ respond: { status: 404, body: { error: 'not_found', message: null } } });
  await releaseAndSettle();
  await expect(page.getByRole('alert')).toHaveText('The chart could not be loaded.');
});

test('with no earlier exam that holds a measured depth compare stays off and the command bar says so', async () => {
  await prepare();
  await recordOn(await daysBefore(10), [entry(3, 'B', { bleeding: true })]);
  await recordOn(await today(), [entry(3, 'B', { depth_mm: 4 })]);
  await examOn(await daysBefore(10));
  await examOn(await today());
  await openPerio();
  await toggleCompareByKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(NO_PREVIOUS);
  await expectComparing(false);
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('aria-pressed', 'false');
});

test('an earlier exam holding only under marks is skipped and the one with depths is compared against', async () => {
  await prepare();
  const shown = await today();
  const depths = await daysBefore(60);
  await recordOn(depths, [entry(3, 'MB', { depth_mm: 4 }), entry(3, 'B', { depth_mm: 5 })]);
  await recordOn(await daysBefore(30), [entry(3, 'MB', { under_threshold: true }), entry(3, 'B', { under_threshold: true })]);
  await recordOn(shown, [entry(3, 'MB', { depth_mm: 6 }), entry(3, 'B', { depth_mm: 3 })]);
  const shownExam = await examOn(shown);
  await examOn(depths);
  await examOn(await daysBefore(30));
  const eligible = (await comparisonOf(shownExam.id)).counts.sites_eligible;
  await openPerio();
  await toggleCompareByKeys();
  await expectComparing(true);
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(`PD mm: ${shortDate(shown)}; under it ${shortDate(depths)}; change; by each tooth number: mean change`);
  await expect(page.getByTestId('perio-compare-counts')).toHaveText(`2 of ${eligible} sites compared · 1 deeper · 1 shallower · 0 same`);
  await expect(page.getByTestId('perio-prev-3-MB')).toHaveText('4');
  await expect(page.getByTestId('perio-change-3-MB')).toHaveText('+2');
  await expect(page.getByTestId('perio-change-3-B')).toHaveText(`${MINUS}2`);
});

test('with only an earlier exam of under marks and nothing older compare does not turn on and says so', async () => {
  await prepare();
  await recordOn(await daysBefore(30), [entry(3, 'MB', { under_threshold: true })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(await daysBefore(30));
  await examOn(await today());
  await openPerio();
  await toggleCompareByKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(NO_PREVIOUS);
  await expectComparing(false);
});

test('while comparing the quick line and the undo of a perio entry post nothing and show the compare sentence, and turning compare off restores them', async () => {
  await prepare();
  const previous = await daysBefore(10);
  await recordOn(previous, [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(previous);
  await examOn(await today());
  const sentence = `Comparing with the ${shortDate(previous)} exam. Turn Compare off to enter readings.`;
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('aria-pressed', 'true');
  await toggleCompareByKeys();
  await expectComparing(true);
  const cursor = await page.fetchCursor();
  await page.press('Delete');
  await expect(page.getByTestId('chart-status')).toHaveText(sentence);
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-error')).toHaveText(sentence);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '6');
  await page.press('Escape');
  await toggleCompareByKeys();
  await expectComparing(false);
  await page.press('Delete');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '');
});

const EXTRACTION_LINE = 'd 14 x';
const EXTRACTION_TOOTH_NUMBER = '14';
const EXTRACTION_TOOTH = `tooth-${EXTRACTION_TOOTH_NUMBER}`;

async function recordExtractionOnChartTab(): Promise<void> {
  extractionBaseline = (await toothEntries(EXTRACTION_TOOTH_NUMBER)).map((row) => row.id);
  await openChartAsClinician(page, PLAIN);
  await page.startKeyboardOnly();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await typeIntoFocused(page, page.getByTestId('quick-line'), EXTRACTION_LINE);
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText('Undo');
  await expect(page.getByTestId(EXTRACTION_TOOTH)).toContainText('MISS');
  await page.press('Escape');
  await page.press('Escape');
  await untilRequestsSettle(page);
}

async function leaveQuickLine(): Promise<void> {
  const typing = (): Promise<boolean> =>
    page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid === 'quick-line');
  for (let attempt = 0; attempt < 3 && (await typing()); attempt += 1) await page.press('Escape');
  assert.equal(await typing(), false);
}

async function showPastExam(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('2');
}

async function expectExtractionUndone(): Promise<void> {
  await page.press('p');
  await expect(page.getByTestId('chart-board')).toBeVisible();
  await expect(page.getByTestId(EXTRACTION_TOOTH)).not.toContainText('MISS');
}

test('with a past exam shown and compare off, undo takes back a chart entry made before and the chart shows it undone', async () => {
  await prepare();
  const previous = await daysBefore(10);
  await recordOn(previous, [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(previous);
  await examOn(await today());
  await recordExtractionOnChartTab();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await showPastExam();
  await expect(page.getByTestId('perio-exam-date')).toContainText(shortDate(previous));
  await expectComparing(false);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await untilRequestsSettle(page);
  assert.equal(await commandPostsSince(cursor), 1);
  await expectExtractionUndone();
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
});

test('with compare on, undo takes back a chart entry and the quick line shows no refusal', async () => {
  await prepare();
  const previous = await daysBefore(10);
  await recordOn(previous, [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(previous);
  await examOn(await today());
  await recordExtractionOnChartTab();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await toggleCompareByKeys();
  await expectComparing(true);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await untilRequestsSettle(page);
  assert.equal(await commandPostsSince(cursor), 1);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await expectExtractionUndone();
});

test('with a past exam shown and compare off, undo takes back the perio reading entered on today\'s exam', async () => {
  await prepare();
  const previous = await daysBefore(10);
  await recordOn(previous, [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(previous);
  await examOn(await today());
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await page.press('Escape');
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), '3 mb 7');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '7');
  await untilRequestsSettle(page);
  if (await onCell()) await page.press('Escape');
  await showPastExam();
  await expect(page.getByTestId('perio-exam-date')).toContainText(shortDate(previous));
  await expectComparing(false);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  await untilRequestsSettle(page);
  assert.equal(await commandPostsSince(cursor), 1);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await page.press('1');
  await expect(page.getByTestId('perio-exam-date')).toContainText(shortDate(await today()));
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '6');
});

test('with compare on, undo of the last perio entry posts nothing, shows the compare sentence and leaves the reading', async () => {
  await prepare();
  const previous = await daysBefore(10);
  await recordOn(previous, [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(previous);
  await examOn(await today());
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await page.press('Escape');
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), '3 mb 7');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '7');
  await untilRequestsSettle(page);
  if (await onCell()) await page.press('Escape');
  await toggleCompareByKeys();
  await expectComparing(true);
  const cursor = await page.fetchCursor();
  await page.pressUndo();
  const sentence = `Comparing with the ${shortDate(previous)} exam. Turn Compare off to enter readings.`;
  await expect(page.getByTestId('quick-line-error')).toHaveText(sentence);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '7');
  await leaveQuickLine();
  await toggleCompareByKeys();
  await expectComparing(false);
  await page.pressUndo();
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '6');
});

test('a second v m while the comparison is being read cancels it and leaves the command bar with no compare text', async () => {
  await prepare();
  const previous = await daysBefore(10);
  await recordOn(previous, [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(await today(), [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(previous);
  await examOn(await today());
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await page.press('Escape');
  await page.setFetchRules([{ urlIncludes: '/comparison', method: 'GET', holdFirst: true, holdUntilReleased: true }]);
  await toggleCompareByKeys();
  await toggleCompareByKeys();
  await page.releaseHold();
  const deadline = Date.now() + waitDeadline();
  while (!(await page.fetchLog()).some((logged) => logged.url.includes('/comparison') && logged.done)) {
    assert.ok(Date.now() < deadline, 'the held comparison read never finished');
    await delay(50);
  }
  await delay(300);
  await expectComparing(false);
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await page.setFetchRules([]);
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('aria-pressed', 'false');
});

test('the longest counts line and the longest dates still end inside their legend slots at 1280x800', async () => {
  await prepare();
  const shown = await today();
  await recordOn(await daysBefore(10), [entry(3, 'MB', { depth_mm: 4 })]);
  await recordOn(shown, [entry(3, 'MB', { depth_mm: 6 })]);
  await examOn(await daysBefore(10));
  const shownExam = await examOn(shown);
  await page.setFetchRules([
    {
      urlIncludes: '/comparison',
      method: 'GET',
      respond: {
        body: {
          exam_id: shownExam.id,
          exam_on: '2026-09-30',
          previous: { exam_id: 'stub', exam_on: '2026-05-28' },
          counts: { sites_eligible: 192, compared: 192, deeper: 111, shallower: 111, unchanged: 111 },
          sites: [],
          teeth: [],
        },
      },
    },
  ]);
  await openPerio();
  await page.setViewport(1280, 800);
  await toggleCompareByKeys();
  await expectComparing(true);
  await expect(page.getByTestId('perio-compare-counts')).toHaveText('192 of 192 sites compared · 111 deeper · 111 shallower · 111 same');
  await expect(page.getByTestId('perio-compare-legend')).toHaveText(
    'PD mm: Sep 30, 2026; under it May 28, 2026; change; by each tooth number: mean change',
  );
  assertFits('counts', await fitOf('perio-compare-counts'));
  assertFits('legend', await fitOf('perio-compare-legend'));
  await page.setFetchRules([]);
});

test('a shown exam entered in error cannot be compared, the sentence says so, and the server is not asked', async () => {
  await prepare();
  const shown = await today();
  await recordOn(await daysBefore(30), [entry(3, 'B', { depth_mm: 4 })]);
  await recordOn(shown, [entry(3, 'B', { depth_mm: 6 })]);
  await examOn(await daysBefore(30));
  const wrong = await examOn(shown);
  await postCommand({ command: 'enter_in_error', stream: { perio_exam: wrong.id }, reason: 'test setup' });
  await openPerio();
  await expect(page.getByTestId('perio-exam-date')).toContainText('New exam');
  const statusBefore = await page.getByTestId('chart-status').count();
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveAttribute('disabled', '');
  await expect(page.getByTestId('menu-reason-view.compare')).toHaveText(NO_EXAM);
  await page.press('m');
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await expect(page.getByTestId('chart-status')).toHaveCount(statusBefore);
  await expectComparing(false);
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await page.press('e');
  await expect(page.getByTestId('perio-exam-errors')).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByTestId(`menu-row-${wrong.id}`)).toBeVisible();
  await page.press('1');
  await expect(page.locator(`[data-exam-id="${wrong.id}"]`)).toHaveAttribute('aria-pressed', 'true');
  const before = await requestsTo('/comparison');
  await toggleCompareByKeys();
  await expect(page.getByTestId('chart-status')).toHaveText(IN_ERROR);
  await expectComparing(false);
  assert.equal(await requestsTo('/comparison'), before);
});

test('with no perio exam the compare row is disabled with its sentence and pressing m does nothing', async () => {
  await prepare();
  await openPerio();
  const cursor = await page.fetchCursor();
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toContainText(NO_EXAM);
  await page.press('m');
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await expectComparing(false);
  await assertNoCommandPosts(page, cursor);
});

test('a user without chart.view sees the compare row dimmed naming the permission and nothing compares', async () => {
  await prepare();
  await recordStandard();
  await page.setFetchRules([{ urlIncludes: '/api/permissions', method: 'GET', dropHeldPermission: 'chart.view' }]);
  await openPerio();
  await openMenuView();
  await expect(page.getByTestId('menu-row-view.compare')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-view.compare')).toContainText('Needs chart.view');
  await page.press('m');
  await expect(page.getByTestId('menu-title')).toHaveText('View');
  await expectComparing(false);
});

type Layout = { legendRow: number; archGap: number; scrolls: number; slot: number };

async function layoutNow(): Promise<Layout> {
  return page.getByTestId('perio-grid').evaluate((element) => {
    const grid = element as unknown as HTMLElement;
    const box = (selector: string) => (grid.querySelector(selector) as HTMLElement).getBoundingClientRect();
    const slot = grid.querySelector('[data-testid="perio-secondary-legend"], [data-testid="perio-compare-counts"]') as HTMLElement;
    return {
      legendRow: box('.legend-row').height,
      archGap: box('[data-testid="perio-arch-lower"]').top - box('[data-testid="perio-arch-upper"]').bottom,
      scrolls: grid.scrollHeight - grid.clientHeight,
      slot: slot.getBoundingClientRect().height,
    };
  });
}

type Fit = { textRight: number; contentRight: number; lineHeight: number; textHeight: number; clientWidth: number; scrollWidth: number };

async function fitOf(testId: string): Promise<Fit> {
  return page.getByTestId(testId).evaluate((element) => {
    const slot = element as unknown as HTMLElement;
    const range = document.createRange();
    range.selectNodeContents(slot);
    const text = range.getBoundingClientRect();
    const box = slot.getBoundingClientRect();
    const style = getComputedStyle(slot);
    return {
      textRight: text.right,
      contentRight: box.right - parseFloat(style.paddingRight) - parseFloat(style.borderRightWidth),
      lineHeight: parseFloat(style.lineHeight) || box.height,
      textHeight: text.height,
      clientWidth: slot.clientWidth,
      scrollWidth: slot.scrollWidth,
    };
  });
}

function assertFits(name: string, fit: Fit): void {
  assert.ok(fit.textRight <= fit.contentRight + FIT_SLACK_PX, `${name}: text ends at ${fit.textRight}px, past the slot's ${fit.contentRight}px`);
  assert.ok(fit.scrollWidth <= fit.clientWidth, `${name}: scrolls ${fit.scrollWidth} in ${fit.clientWidth}`);
  assert.ok(fit.textHeight <= fit.lineHeight + FIT_SLACK_PX, `${name}: wraps, text is ${fit.textHeight}px tall`);
}

async function figureFit(testId: string): Promise<{ textRight: number; cellRight: number; textLeft: number; cellLeft: number }> {
  return page.getByTestId(testId).evaluate((element) => {
    const figure = element as unknown as HTMLElement;
    const kept = figure.textContent;
    figure.textContent = '−15';
    const range = document.createRange();
    range.selectNodeContents(figure);
    const text = range.getBoundingClientRect();
    const box = figure.getBoundingClientRect();
    figure.textContent = kept;
    return { textRight: text.right, cellRight: box.right, textLeft: text.left, cellLeft: box.left };
  });
}

async function assertCompareLeavesLayoutAlone(): Promise<void> {
  for (const [width, height] of VIEWPORTS) {
    await page.setViewport(width, height);
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expectComparing(false);
    const normal = await layoutNow();
    await toggleCompareByKeys();
    await expectComparing(true);
    await expect(page.getByTestId('perio-compare-legend')).toBeVisible();
    const compared = await layoutNow();
    const where = `${width}x${height}`;
    assert.ok(Math.abs(compared.legendRow - normal.legendRow) < FIT_SLACK_PX, `${where}: legend row ${normal.legendRow} -> ${compared.legendRow}`);
    assert.ok(Math.abs(compared.archGap - normal.archGap) < FIT_SLACK_PX, `${where}: arch gap ${normal.archGap} -> ${compared.archGap}`);
    assert.ok(Math.abs(compared.slot - normal.slot) < FIT_SLACK_PX, `${where}: legend slot ${normal.slot} -> ${compared.slot}`);
    assert.ok(compared.scrolls <= normal.scrolls, `${where}: the grid scrolls ${compared.scrolls}px against ${normal.scrolls}px`);
    assertFits(`${where} counts`, await fitOf('perio-compare-counts'));
    assertFits(`${where} legend`, await fitOf('perio-compare-legend'));
    const figure = await figureFit('perio-change-3-B');
    assert.ok(figure.textRight <= figure.cellRight + FIT_SLACK_PX && figure.textLeft >= figure.cellLeft - FIT_SLACK_PX, `${where}: a -15 change leaves its cell`);
    await toggleCompareByKeys();
    await expectComparing(false);
  }
}

test('compare mode leaves the legend row height, the gap between the arches and the grid scroll as they are on an ordinary exam at three viewports, and its legend texts fit their slots', async () => {
  await prepare();
  await recordStandard();
  await openPerio();
  await assertCompareLeavesLayoutAlone();
});

test('compare mode leaves the legend row height and the gap between the arches as they are on the finished, incomplete, carried exam with five exams in the picker, and its texts fit their slots', async () => {
  await prepare(WORST);
  const shown = await today();
  const days = [await daysBefore(20), await daysBefore(6)];
  await recordOn(days[0], [entry(3, 'B', { depth_mm: 4 })]);
  await recordOn(days[1], [
    entry(14, 'MB', { depth_mm: 5, bleeding: true, recession_mm: 2 }),
    entry(14, 'DB', { under_threshold: true }),
    entry(3, 'B', { depth_mm: 4 }),
  ]);
  for (const day of days) await examOn(day);
  const source = (await exams()).find((row) => row.carry_source);
  assert.ok(source);
  await postCommand({
    command: 'carry_forward_perio_exam',
    input: { chart_id: chartId, exam_on: shown, from_exam_id: source.id },
  });
  await recordOn(shown, [entry(3, 'B', { depth_mm: 6 })]);
  const worst = await examOn(shown);
  await postCommand({ command: 'finish_perio_exam', exam_id: worst.id, acknowledge_incomplete: true });
  await openPerio(WORST);
  await expect(page.getByTestId('perio-exam')).toHaveCount(5);
  await expect(page.getByTestId('perio-exam-date')).toContainText('Finished · incomplete · carried from');
  await expect(page.getByTestId('perio-carried-legend')).toBeVisible();
  await assertCompareLeavesLayoutAlone();
});
