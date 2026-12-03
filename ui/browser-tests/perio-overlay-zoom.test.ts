import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { pressSequence, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-overlay-zoom', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Marisol Vega';
let chartId = '';

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function daysBefore(days: number): Promise<string> {
  const date = new Date(`${await today()}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() - days);
  return date.toISOString().slice(0, 10);
}

async function postCommand(command: Record<string, unknown>): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function cleanupExams(): Promise<void> {
  if (chartId === '') return;
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  if (!response.ok) return;
  for (const row of response.body as PerioExamSummaryPayload[]) {
    if (row.status === 'entered_in_error') continue;
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
  }
}

it('renders anatomical PD/GM/MGJ overlay, zooms quadrants with live editing, and shows per-site compare graph in quadrant zoom', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await cleanupExams();

    const priorDate = await daysBefore(30);
    const currentDate = await today();
    const teeth = [2, 3, 4, 5, 7, 8, 9, 10, 11, 12];
    const priorEntries = teeth.map((tooth) => ({
      teeth: { first: tooth, last: tooth },
      sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'],
      depth_mm: 3,
      recession_mm: 1,
      mgj_mm: 5,
    }));
    const currentEntries = [
      ...teeth
        .filter((tooth) => tooth !== 3)
        .map((tooth) => ({
          teeth: { first: tooth, last: tooth },
          sites: ['DB', 'B', 'MB', 'DL', 'L', 'ML'],
          depth_mm: 4,
          recession_mm: 1,
          mgj_mm: 5,
        })),
      { teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 4, recession_mm: 1, mgj_mm: 4 },
      { teeth: { first: 3, last: 3 }, sites: ['DL'], depth_mm: 8, recession_mm: 2, mgj_mm: 4 },
      { teeth: { first: 3, last: 3 }, sites: ['B', 'L'], depth_mm: 6, recession_mm: 3, mgj_mm: 6 },
      { teeth: { first: 3, last: 3 }, sites: ['MB', 'ML'], depth_mm: 5, recession_mm: 2, mgj_mm: 5 },
    ];
    await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: priorDate, entries: priorEntries } });
    await postCommand({ command: 'record_perio_readings', input: { chart_id: chartId, exam_on: currentDate, entries: currentEntries } });

    await openChartAsClinician(page, PATIENT);
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await untilRequestsSettle(page);

    await page.getByTestId('perio-overlay-toggle').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay', 'true');
    await expect(page.getByTestId('perio-overlay-legend')).toBeVisible();
    await expect(page.getByTestId('perio-overlay-3')).toBeVisible();
    await expect(page.getByTestId('perio-overlay-pd-3-B')).toHaveAttribute('data-depth', '6');
    await expect(page.getByTestId('perio-overlay-gm-3')).toBeVisible();
    await expect(page.getByTestId('perio-overlay-gm-3')).toHaveAttribute('data-connected', 'true');
    await expect(page.getByTestId('perio-overlay-mgj-3')).toBeVisible();
    await expect(page.getByTestId('perio-overlay-1')).toHaveCount(0);
    await expect(page.locator('[data-testid="perio-legend"][data-half="right"]')).toContainText('Your Right');
    await expect(page.locator('[data-testid="perio-legend"][data-half="left"]')).toContainText('Your Left');

    await page.getByTestId('perio-overlay-side-lingual').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay-side', 'lingual');
    await expect(page.getByTestId('perio-overlay-pd-3-DL')).toHaveAttribute('data-depth', '8');
    await expect(page.getByTestId('perio-overlay-legend')).toContainText('Tongue side');

    await page.getByTestId('perio-overlay-side-deepest').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay-side', 'deepest');
    await expect(page.getByTestId('perio-overlay-pd-3-DL')).toHaveAttribute('data-depth', '8');
    await expect(page.getByTestId('perio-overlay-legend')).toContainText('Deepest side');

    await page.getByTestId('perio-overlay-side-buccal').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-overlay-side', 'buccal');

    await page.getByTestId('perio-zoom-ur').click();
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-zoom', 'ur');
    await expect(page.getByTestId('perio-tooth-3')).toBeVisible();
    await expect(page.getByTestId('perio-tooth-12')).toHaveCount(0);

    await page.getByTestId('perio-site-3-DB').click();
    await page.press('7');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '7');
    await expect(page.getByTestId('perio-overlay-pd-3-DB')).toHaveAttribute('data-depth', '7');

    await page.getByTestId('perio-zoom-full').click();
    await expect(page.getByTestId('perio-tooth-12')).toBeVisible();

    await pressSequence(page, ['Control+Space', 'v', 'c']);
    await untilRequestsSettle(page);
    await pressSequence(page, ['Control+Space', 'v', 'l']);
    await expect(page.getByTestId('perio-compare-graph')).toBeVisible();
    await expect(page.getByTestId('perio-compare-graph')).toHaveAttribute('data-granularity', 'tooth-mean');
    await expect(page.getByTestId('perio-compare-granularity')).toContainText('Tooth means');

    await page.getByTestId('perio-compare-zoom-ur').click();
    await expect(page.getByTestId('perio-compare-graph')).toHaveAttribute('data-granularity', 'site');
    await expect(page.getByTestId('perio-compare-granularity')).toContainText('Individual sites');
  } finally {
    await cleanupExams();
  }
});
