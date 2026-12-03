import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  chartIdNamed,
  officeLocal,
  openChartAsClinician,
  pageJson,
  reloadIntoPerio,
  signInClinician,
} from './chart.ts';
import { untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-probe-scripts', process.env.PRAKARI_DEMO_URL ?? '');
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

it('switches probing scripts, persists per user, shows Current -> Next cue, and resumes at last probed site', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await openChartAsClinician(page, PATIENT);
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expect(page.getByTestId('perio-probe-bar')).toBeVisible();

    await page.getByTestId('perio-site-8-MB').click();
    await expect(page.getByTestId('perio-probe-cue')).toHaveText('Current #8 MB → Next #9 MB');
    await expect(page.getByTestId('perio-site-9-MB')).toHaveAttribute('data-probe-next', 'true');

    await page.evaluate(() => {
      const sel = document.querySelector<HTMLSelectElement>('[data-testid="perio-script-select"]');
      if (!sel) throw new Error('missing script select');
      sel.value = 'quadrant';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-probe-script', 'quadrant');

    await page.getByTestId('perio-site-8-MB').click();
    await expect(page.getByTestId('perio-site-8-MB')).toBeFocused();
    await expect(page.getByTestId('perio-probe-cue')).toHaveText('Current #8 MB → Next #8 ML');
    await expect(page.getByTestId('perio-site-8-ML')).toHaveAttribute('data-probe-next', 'true');

    await page.press('3');
    const after3 = await page.evaluate(() => ({
      active: (document.activeElement as HTMLElement | null)?.dataset.testid ?? null,
      cue: document.querySelector('[data-testid="perio-probe-cue"]')?.textContent ?? null,
      status: document.querySelector('[data-testid="chart-status"]')?.textContent ?? null,
    }));
    assert.equal(after3.active, 'perio-site-8-ML', JSON.stringify(after3));
    await untilRequestsSettle(page);
    await expect(page.getByTestId('perio-site-8-MB')).toHaveAttribute('data-depth', '3');

    await page.getByTestId('perio-site-3-DB').click();
    await expect(page.getByTestId('perio-site-3-DB')).toBeFocused();
    await page.getByTestId('perio-probe-resume').click();
    await expect(page.getByTestId('perio-site-8-MB')).toBeFocused();

    await reloadIntoPerio(page);
    await expect(page.getByTestId('perio-grid')).toHaveAttribute('data-probe-script', 'quadrant');
    const selectedValue = await page.evaluate(
      () => document.querySelector<HTMLSelectElement>('[data-testid="perio-script-select"]')?.value ?? '',
    );
    assert.equal(selectedValue, 'quadrant');

    await page.evaluate(() => {
      const sel = document.querySelector<HTMLSelectElement>('[data-testid="perio-script-select"]');
      if (!sel) return;
      sel.value = 'standard';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    });
  } finally {
    await cleanupExams();
  }
});
