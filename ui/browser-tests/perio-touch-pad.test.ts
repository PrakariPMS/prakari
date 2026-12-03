import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload, PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-touch-pad', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Marisol Vega';
let chartId = '';

async function cleanupExams(): Promise<void> {
  if (chartId === '') return;
  const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${today}`);
  if (!response.ok) return;
  for (const row of response.body as PerioExamSummaryPayload[]) {
    if (row.status === 'entered_in_error') continue;
    await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' }],
      },
    });
  }
}

it('completes a multi-tooth probing pass using only touch/pointer taps on PerioPad', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await openChartAsClinician(page, PATIENT);
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();

    await page.getByTestId('perio-pad-toggle').click();
    await expect(page.getByTestId('perio-pad')).toBeVisible();

    await page.getByTestId('perio-site-3-DB').click();
    await expect(page.getByTestId('perio-pad-focus')).toContainText('Tooth #3');
    await expect(page.getByTestId('perio-pad-focus')).toContainText('DB');

    await page.getByTestId('perio-pad-digit-4').click();
    await page.getByTestId('perio-pad-bleeding').click();

    await page.getByTestId('perio-pad-ten-plus').click();
    await page.getByTestId('perio-pad-digit-2').click();
    await page.getByTestId('perio-pad-suppuration').click();

    await page.getByTestId('perio-pad-under').click();

    await expect(page.getByTestId('perio-pad-focus')).toContainText('Tooth #4');
    await page.getByTestId('perio-pad-recession').click();
    await page.getByTestId('perio-pad-negative').click();
    await page.getByTestId('perio-pad-digit-2').click();

    await page.getByTestId('perio-pad-prev').click();
    await expect(page.getByTestId('perio-pad-focus')).toContainText('Tooth #4');
    await expect(page.getByTestId('perio-pad-focus')).toContainText('DB');

    await page.getByTestId('perio-pad-reverse').click();
    await expect(page.getByTestId('perio-pad-reverse')).toHaveAttribute('aria-pressed', 'true');
    await page.getByTestId('perio-pad-digit-5').click();

    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '4');
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-bleeding', 'true');
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', '12');
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-suppuration', 'true');
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-under', 'true');
    await expect(page.getByTestId('perio-site-4-DB')).toHaveAttribute('data-depth', '5');
    await expect(page.getByTestId('perio-rec-4-DB')).toHaveText('-2');

    const examRes = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
    assert.equal(examRes.ok, true);
    const exam = examRes.body as PerioExamPayload;
    const b3 = exam.sites.find((s) => s.tooth === 3 && s.site === 'B');
    assert.equal(b3?.depth_mm, 12);
    assert.equal(b3?.suppuration, true);
  } finally {
    await cleanupExams();
  }
});
