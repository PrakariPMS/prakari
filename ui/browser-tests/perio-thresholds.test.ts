import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  chartIdNamed,
  officeLocal,
  openDayBook,
  pageJson,
  reloadIntoPerio,
  signInClinician,
} from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-thresholds', process.env.PRAKARI_DEMO_URL ?? '');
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

async function cleanup(): Promise<void> {
  if (chartId !== '') {
    await signInClinician(page);
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
    if (response.ok) {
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
  }
  await openDayBook(page, DEMO_USERS.owner);
  await pageJson(page, '/api/practice/perio-thresholds', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), perio_warn_mm: 4, perio_alert_mm: 6 },
  });
}

it('updates practice perio depth/CAL thresholds in UI, refreshes cell bands and legend immediately, and persists across reload', async () => {
  try {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);

    const recordRes = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [
          {
            command: 'record_perio_readings',
            input: {
              chart_id: chartId,
              exam_on: await today(),
              entries: [
                { teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 3, recession_mm: 0 },
                { teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: 5, recession_mm: 0 },
              ],
            },
          },
        ],
      },
    });
    assert.equal(recordRes.ok, true, JSON.stringify(recordRes.body));

    await page.signInAs(DEMO_USERS.owner);
    await page.open(`/#chart=${encodeURIComponent(chartId)}`);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await untilRequestsSettle(page);

    await expect(page.getByTestId('perio-threshold-legend')).toHaveText('Thresholds: warn ≥ 4 mm · alert ≥ 6 mm');
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth-band', 'neutral');
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth-band', 'warn');

    await page.getByTestId('perio-thresholds-toggle').click();
    await expect(page.getByTestId('perio-thresholds-editor')).toBeVisible();
    await page.evaluate(() => {
      const warn = document.querySelector<HTMLInputElement>('[data-testid="perio-threshold-warn-input"]');
      const alertEl = document.querySelector<HTMLInputElement>('[data-testid="perio-threshold-alert-input"]');
      if (!warn || !alertEl) throw new Error('missing threshold inputs');
      warn.value = '3';
      warn.dispatchEvent(new Event('input', { bubbles: true }));
      alertEl.value = '5';
      alertEl.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await page.getByTestId('perio-threshold-save').click();
    await untilRequestsSettle(page);

    await expect(page.getByTestId('perio-threshold-legend')).toHaveText('Thresholds: warn ≥ 3 mm · alert ≥ 5 mm');
    await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth-band', 'warn');
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth-band', 'alert');
    await expect(page.getByTestId('perio-cal-3-B')).toHaveAttribute('data-cal-band', 'alert');

    await reloadIntoPerio(page);
    await expect(page.getByTestId('perio-threshold-legend')).toHaveText('Thresholds: warn ≥ 3 mm · alert ≥ 5 mm');
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth-band', 'alert');
  } finally {
    await cleanup();
  }
});
