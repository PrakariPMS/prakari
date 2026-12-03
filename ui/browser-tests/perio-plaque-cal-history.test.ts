import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { pressSequence, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-plaque-cal', process.env.PRAKARI_DEMO_URL ?? '');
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

it('shows plaque/calculus markers & summary indices, CAL comparison toggle, and up to 6-exam site history drawer', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await cleanupExams();

    const offsets = [180, 150, 120, 90, 60, 30, 0];
    for (let idx = 0; idx < offsets.length; idx += 1) {
      const date = await daysBefore(offsets[idx]);
      await postCommand({
        command: 'record_perio_readings',
        input: {
          chart_id: chartId,
          exam_on: date,
          entries: [
            {
              teeth: { first: 3, last: 3 },
              sites: ['DB'],
              depth_mm: 2 + Math.min(idx, 5),
              recession_mm: idx >= 4 ? 2 : 1,
              bleeding: idx === offsets.length - 1,
              plaque: idx === offsets.length - 1,
              calculus: idx === offsets.length - 1,
            },
            {
              teeth: { first: 3, last: 3 },
              sites: ['B'],
              depth_mm: 3,
              recession_mm: 0,
              bleeding: false,
              plaque: false,
              calculus: false,
            },
          ],
        },
      });
    }

    await openChartAsClinician(page, PATIENT);
    await untilRequestsSettle(page);

    await expect(page.getByTestId('perio-plaque-value')).toHaveText('50.0%');
    await expect(page.getByTestId('perio-calculus-value')).toHaveText('50.0%');

    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await untilRequestsSettle(page);

    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-plaque', 'true');
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-calculus', 'true');
    await expect(page.getByTestId('perio-plaque-3-DB')).toBeVisible();
    await expect(page.getByTestId('perio-calculus-3-DB')).toBeVisible();

    await page.getByTestId('perio-site-3-DB').click();
    await page.getByTestId('perio-site-history-toggle').click();
    await expect(page.getByTestId('perio-site-history-table')).toBeVisible();
    await expect(page.locator('[data-testid^="perio-site-history-row-"]')).toHaveCount(6);
    await expect(page.getByTestId(`perio-site-history-row-${await today()}`)).toContainText('9 mm');
    await page.getByTestId('perio-site-history-close').click();

    await pressSequence(page, ['Control+Space', 'v', 'c']);
    await untilRequestsSettle(page);
    await pressSequence(page, ['Control+Space', 'v', 'l']);
    await expect(page.getByTestId('perio-compare-graph')).toBeVisible();
    await expect(page.getByTestId('perio-compare-graph')).toHaveAttribute('data-metric', 'pd');

    await page.getByTestId('perio-compare-metric-cal').click();
    await expect(page.getByTestId('perio-compare-graph')).toHaveAttribute('data-metric', 'cal');
    await expect(page.getByTestId('perio-compare-graph-legend')).toContainText('CAL (millimeters, mm)');
    await expect(page.getByTestId('perio-compare-graph-title')).toContainText('Clinical attachment level (CAL)');
  } finally {
    await cleanupExams();
  }
});
