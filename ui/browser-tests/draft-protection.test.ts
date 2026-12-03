import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { ChartNotePayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-draft-protection', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, run);
  });
}

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function beforeUnloadPrevented(): Promise<boolean> {
  return read<boolean>(`(() => {
    const ev = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(ev);
    return ev.defaultPrevented;
  })()`);
}

test('PK-866: interrupted note save preserves draft across reload, warns on beforeunload, and retries with identical idempotency key without duplicates', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  const book = await liveBook(page);
  const visit = book.appointments.find((v) => v.chart_id !== '');
  assert.ok(visit !== undefined);
  const chartId = visit.chart_id;

  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('chart-banner')).toBeVisible();
  assert.equal(await beforeUnloadPrevented(), false);

  const notesBeforeRes = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/notes`);
  const beforeCount = (notesBeforeRes.body as ChartNotePayload[]).length;

  await page.setFetchRules([
    {
      urlIncludes: `/api/charts/${chartId}/commands`,
      method: 'POST',
      respond: { status: 500, body: { error: 'internal', message: 'Simulated LAN drop' } },
    },
  ]);

  const uniqueNote = `Sensitivity on upper right ${crypto.randomUUID().slice(0, 6)}`;
  await pressSequence(page, ['Control+Space', 'r', 'n', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Subjective');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), uniqueNote);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Objective');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Assessment');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Plan');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Save note');
  const firstAttemptCursor = await page.fetchCursor();
  await page.press('Enter');

  const banner = page.getByTestId('draft-recovery-banner');
  await expect(banner).toBeVisible();
  await expect(banner.getByTestId('draft-recovery-preview')).toContainText(uniqueNote);
  assert.equal(await beforeUnloadPrevented(), true);

  const failedFetches = (await page.fetchLog())
    .slice(firstAttemptCursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes(`/api/charts/${chartId}/commands`));
  assert.equal(failedFetches.length, 1);
  const failedBody = JSON.parse(failedFetches[0]?.requestBody ?? '{}') as { idempotency_key?: string };
  assert.ok(typeof failedBody.idempotency_key === 'string' && failedBody.idempotency_key.length > 0);

  await page.setFetchRules([]);
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('chart-banner')).toBeVisible();
  await expect(page.getByTestId('draft-recovery-banner')).toBeVisible();
  await expect(page.getByTestId('draft-recovery-preview')).toContainText(uniqueNote);

  const retryCursor = await page.fetchCursor();
  await page.getByTestId('draft-retry-btn').click();
  await expect(page.getByTestId('draft-recovery-banner')).toHaveCount(0);
  assert.equal(await beforeUnloadPrevented(), false);

  const retryFetches = (await page.fetchLog())
    .slice(retryCursor)
    .filter((entry) => entry.method === 'POST' && entry.url.includes(`/api/charts/${chartId}/commands`));
  assert.equal(retryFetches.length, 1);
  const retryBody = JSON.parse(retryFetches[0]?.requestBody ?? '{}') as { idempotency_key?: string };
  assert.equal(retryBody.idempotency_key, failedBody.idempotency_key);

  const notesAfterRes = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/notes`);
  const afterNotes = notesAfterRes.body as ChartNotePayload[];
  assert.equal(afterNotes.length, beforeCount + 1);
  assert.equal(
    afterNotes.filter((note) => note.body.includes(uniqueNote)).length,
    1,
  );
});

test('PK-866: switching users purges prior user session-scoped drafts so no PHI leaks on a shared operatory workstation', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  const book = await liveBook(page);
  const visit = book.appointments.find((v) => v.chart_id !== '');
  assert.ok(visit !== undefined);
  const chartId = visit.chart_id;

  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('chart-banner')).toBeVisible();

  const privateDraft = `Clinician draft ${crypto.randomUUID().slice(0, 6)}`;
  await pressSequence(page, ['Control+Space', 'r', 'n', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Subjective');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), privateDraft);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Objective');
  await page.press('Escape');

  await expect(page.getByTestId('draft-recovery-banner')).toBeVisible();

  const keysBeforeSwitch = await read<string[]>(
    `Object.keys(window.sessionStorage).filter((k) => k.startsWith('prakari:draft:'))`,
  );
  assert.ok(keysBeforeSwitch.length >= 1);

  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('demo-roles')).toBeVisible();

  const keysAfterSignOut = await read<string[]>(
    `Object.keys(window.sessionStorage).filter((k) => k.startsWith('prakari:draft:'))`,
  );
  assert.deepEqual(keysAfterSignOut, []);

  await openDayBook(page, DEMO_USERS.hygienist);
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('chart-banner')).toBeVisible();
  await expect(page.getByTestId('draft-recovery-banner')).toHaveCount(0);
});
