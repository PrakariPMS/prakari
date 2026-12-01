import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  PerioExamExportPayload,
  PerioExamPayload,
  PerioExamSummaryPayload,
} from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  chartIdNamed,
  officeLocal,
  openChartAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { COUNT_PRINTS, underPrintRules } from './print.ts';

const page = new Browser('prakari-perio-chart-graph', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Owen Mbeki';
const MINUS = '−';
const ADULT_28_TEETH = [
  2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
  18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
] as const;
const SITES = ['MB', 'B', 'DB', 'ML', 'L', 'DL'] as const;

let chartId = '';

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

async function recordOn(examOn: string, entries: Array<Record<string, unknown>>): Promise<void> {
  await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: examOn, entries } });
}

async function listExams(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function currentExam(): Promise<PerioExamPayload | null> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  return response.body as PerioExamPayload | null;
}

async function clearLiveExams(): Promise<void> {
  if (chartId === '') return;
  for (let guard = 0; guard < 10; guard += 1) {
    const listed = await listExams();
    const live = listed.find((exam) => exam.status !== 'entered_in_error');
    if (live === undefined) return;
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: live.id }, reason: 'test cleanup' });
  }
}

async function prepare(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
  await clearLiveExams();
}

async function openPerio(): Promise<void> {
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await untilRequestsSettle(page);
}

async function compareGraphVisible(): Promise<boolean> {
  const res = await page.evalScript(`(() => {
    const graph = document.querySelector('[data-testid="perio-compare-graph"]');
    return graph !== null && getComputedStyle(graph).display !== 'none';
  })()`);
  return res.result === true;
}

async function runQuickLine(line: string): Promise<void> {
  await page.press('Space');
  const field = page.getByTestId('quick-line');
  await expect(field).toBeFocused();
  await typeIntoFocused(page, field, line);
  await page.press('Enter');
  await untilRequestsSettle(page);
  await page.press('Escape');
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [() => signInClinician(page), clearLiveExams]));
}

test('W13-01: full 28-tooth 168-site charting with MGJ and mucogingival defect via quick line and keyboard probe', async () => {
  await prepare();
  const examOn = await today();
  const bulkEntries: Array<Record<string, unknown>> = [
    {
      teeth: { first: 2, last: 15 },
      sites: [...SITES],
      depth_mm: 3,
      bleeding: false,
      recession_mm: 1,
    },
    {
      teeth: { first: 18, last: 31 },
      sites: [...SITES],
      depth_mm: 3,
      bleeding: false,
      recession_mm: 0,
    },
    {
      teeth: { first: 3, last: 3 },
      sites: ['MB'],
      depth_mm: 5,
      bleeding: true,
      suppuration: true,
      recession_mm: 2,
      mgj_mm: 2,
      mucogingival_defect: true,
    },
    {
      teeth: { first: 3, last: 3 },
      sites: ['B'],
      depth_mm: null,
      bleeding: null,
      furcation: 2,
    },
    {
      teeth: { first: 3, last: 3 },
      sites: [],
      depth_mm: null,
      bleeding: null,
      mobility: 1,
    },
  ];
  await recordOn(examOn, bulkEntries);
  await openPerio();

  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-mgj', '2');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-mgd', 'true');
  await expect(page.getByTestId('perio-mgd-3-MB')).toHaveText('M2');
  const label = await page.getByTestId('perio-site-3-MB').attribute('aria-label');
  assert.ok(label !== null && label.includes('MGJ 2 mm, mucogingival defect'), `unexpected label: ${label}`);
  await expect(page.getByTestId('perio-cal-3-MB')).toHaveText('7');
  await expect(page.getByTestId('perio-mob-3')).toHaveText('1');

  await runQuickLine('14 mb 4 mgj 1 mg');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-mgj', '1');
  await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-mgd', 'true');
  await expect(page.getByTestId('perio-mgd-14-MB')).toHaveText('M1');

  await page.press('Space');
  const field = page.getByTestId('quick-line');
  await expect(field).toBeFocused();
  await typeIntoFocused(page, field, '14 db');
  await page.press('Enter');
  await expect(page.getByTestId('perio-site-14-DB')).toBeFocused();
  await page.press('4');
  await untilRequestsSettle(page);
  await page.press('m');
  await untilRequestsSettle(page);
  await page.press('Escape');
  await expect(page.getByTestId('perio-site-14-DB')).toHaveAttribute('data-mgd', 'true');

  const stored = await currentExam();
  assert.ok(stored !== null);
  const measured28 = stored.sites.filter(
    (site) => (ADULT_28_TEETH as readonly number[]).includes(site.tooth) && site.depth_mm !== null,
  );
  assert.equal(measured28.length, 168);
  assert.equal(stored.sites.find((site) => site.tooth === 3 && site.site === 'MB')?.mgj_mm, 2);
  assert.equal(stored.sites.find((site) => site.tooth === 3 && site.site === 'MB')?.mucogingival_defect, true);
  assert.equal(stored.sites.find((site) => site.tooth === 14 && site.site === 'DB')?.mucogingival_defect, true);
});

test('W13-04 and W13b-39: comparison direction highlights, SVG comparison line graph with distinct styles and markers, Escape close, and print', async () => {
  await prepare();
  const earlier = await daysBefore(20);
  const current = await today();
  await recordOn(earlier, [
    { teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 4, bleeding: false },
    { teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: 5, bleeding: true },
    { teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 4, bleeding: false },
    { teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: 6, bleeding: true },
  ]);
  await recordOn(current, [
    { teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 6, bleeding: true },
    { teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: 3, bleeding: false },
    { teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 4, bleeding: false },
    { teeth: { first: 14, last: 14 }, sites: ['MB'], depth_mm: 4, bleeding: false },
  ]);

  await openPerio();
  await pressSequence(page, ['Control+Space', 'v', 'm']);
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', 'true');

  await expect(page.getByTestId('perio-change-3-MB')).toHaveAttribute('data-change-direction', 'worsened');
  await expect(page.getByTestId('perio-dir-3-MB')).toHaveText('↑');
  await expect(page.getByTestId('perio-change-3-MB')).toHaveText('+2');

  await expect(page.getByTestId('perio-change-3-B')).toHaveAttribute('data-change-direction', 'improved');
  await expect(page.getByTestId('perio-dir-3-B')).toHaveText('↓');
  await expect(page.getByTestId('perio-change-3-B')).toHaveText(`${MINUS}2`);

  await expect(page.getByTestId('perio-change-3-DB')).toHaveAttribute('data-change-direction', 'unchanged');
  await expect(page.getByTestId('perio-dir-3-DB')).toHaveText('=');
  await expect(page.getByTestId('perio-change-3-DB')).toHaveText('0');

  assert.equal(await compareGraphVisible(), false);
  await pressSequence(page, ['Control+Space', 'v', 'l']);
  await expect(page.getByTestId('perio-compare-graph')).toBeVisible();

  const legend = await page.getByTestId('perio-compare-graph-legend').text();
  const prevLabel = shortDate(earlier);
  const currLabel = shortDate(current);
  assert.ok(legend.includes('PD'), `legend missing PD: ${legend}`);
  assert.ok(legend.includes('millimeters'), `legend missing millimeters: ${legend}`);
  assert.ok(legend.includes(prevLabel), `legend missing ${prevLabel}: ${legend}`);
  assert.ok(legend.includes(currLabel), `legend missing ${currLabel}: ${legend}`);

  await expect(page.getByTestId('perio-compare-series-previous')).toHaveAttribute('stroke-dasharray', '6 4');
  await expect(page.getByTestId('perio-compare-series-current')).toHaveAttribute('stroke-dasharray', 'none');
  await expect(page.getByTestId('perio-compare-series-label-previous')).toHaveText(prevLabel);
  await expect(page.getByTestId('perio-compare-series-label-current')).toHaveText(currLabel);

  const markerSummary = await page.evalScript(`(() => {
    const prevMarkers = Array.from(document.querySelectorAll('[data-testid="perio-compare-marker-previous"]')).map((el) => el.tagName.toLowerCase());
    const currMarkers = Array.from(document.querySelectorAll('[data-testid="perio-compare-marker-current"]')).map((el) => el.tagName.toLowerCase());
    return { prevMarkers, currMarkers };
  })()`);
  const markers = markerSummary.result as { prevMarkers: string[]; currMarkers: string[] };
  assert.ok(markers.prevMarkers.length >= 4 && markers.prevMarkers.every((tag) => tag === 'circle'));
  assert.ok(markers.currMarkers.length >= 4 && markers.currMarkers.every((tag) => tag === 'polygon'));

  await page.press('Escape');
  assert.equal(await compareGraphVisible(), false);
  await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-compare', 'true');

  await page.evalScript(COUNT_PRINTS);
  const printEval = await page.evalScript(
    underPrintRules(`(() => {
      const graph = document.querySelector('[data-testid="perio-compare-graph"]');
      const grid = document.querySelector('[data-testid="perio-grid"]');
      return {
        graphVisible: graph !== null && getComputedStyle(graph).display !== 'none',
        gridVisible: grid !== null && getComputedStyle(grid).display !== 'none',
      };
    })()`),
  );
  const printedGraph = printEval.result as { graphVisible: boolean; gridVisible: boolean };
  assert.equal(printedGraph.graphVisible, true);
  assert.equal(printedGraph.gridVisible, true);

  await pressSequence(page, ['Control+Space', 'v', 'x']);
  await untilRequestsSettle(page);
  const printCount = (await page.evalScript('globalThis.__printed')).result as number;
  assert.equal(printCount, 1);
});

test('W13b-03: v j exports perio exam JSON preserving 0 mm measured vs unavailable and under-threshold', async () => {
  await prepare();
  await openPerio();

  await runQuickLine('3 mb 0');
  await runQuickLine('3 db under');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '0');

  const cursor = (await page.fetchLog()).length;
  await pressSequence(page, ['Control+Space', 'v', 'j']);
  await untilRequestsSettle(page);

  await expect(page.getByTestId('chart-toast')).toContainText(`Exported perio exam JSON for ${PATIENT}.`);

  const exportCalls = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'GET' && entry.url.includes('/perio/exams/') && entry.url.endsWith('/export'));
  assert.equal(exportCalls.length, 1);
  assert.equal(exportCalls[0].status, 200);

  const exam = await currentExam();
  assert.ok(exam !== null);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(exam.id)}/export`);
  assert.equal(response.ok, true);
  const exported = response.body as PerioExamExportPayload;
  assert.equal(exported.margin_convention, 'apical_positive');
  assert.equal(exported.cal_formula, 'PD + GM; apical positive');

  const mb = exported.sites.find((site) => site.tooth === 3 && site.site === 'MB');
  const buccal = exported.sites.find((site) => site.tooth === 3 && site.site === 'B');
  const db = exported.sites.find((site) => site.tooth === 3 && site.site === 'DB');
  assert.equal(mb?.depth_mm, 0);
  assert.equal(mb?.depth_state, 'measured');
  assert.equal(buccal?.depth_mm, null);
  assert.equal(buccal?.depth_state, 'unavailable');
  assert.equal(db?.depth_mm, null);
  assert.equal(db?.depth_state, 'under_threshold');
});

test('W13b-07: surface-level max recession displays its scope and never expands to site GM or CAL', async () => {
  await prepare();
  await openPerio();

  await runQuickLine('3 mb 5');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '5');
  await expect(page.getByTestId('perio-rec-3-MB')).toHaveText('');
  await expect(page.getByTestId('perio-cal-3-MB')).toHaveText('');

  await runQuickLine('3 facial max rec +2');
  await expect(page.getByTestId('perio-surface-obs-3-facial')).toHaveText(
    '#3: Facial max rec +2 mm (surface-level observation)',
  );

  await expect(page.getByTestId('perio-rec-3-MB')).toHaveText('');
  await expect(page.getByTestId('perio-rec-3-B')).toHaveText('');
  await expect(page.getByTestId('perio-rec-3-DB')).toHaveText('');
  await expect(page.getByTestId('perio-cal-3-MB')).toHaveText('');

  const stored = await currentExam();
  assert.ok(stored !== null);
  for (const siteName of ['MB', 'B', 'DB'] as const) {
    const site = stored.sites.find((item) => item.tooth === 3 && item.site === siteName);
    if (site !== undefined) {
      assert.equal(site.recession_mm, null);
      assert.equal(site.cal_mm, null);
    }
  }
  const tooth3 = stored.teeth.find((item) => item.tooth === 3);
  assert.equal(tooth3?.surface_observations?.facial_max_recession_mm, 2);
  assert.equal(tooth3?.surface_observations?.scope, 'surface-level observation');
});
