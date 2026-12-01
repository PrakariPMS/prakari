import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload, PerioExamSummaryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { assertNoCommandPosts, chartIdNamed, officeLocal, openChartAsClinician, pageJson, signInClinician } from './chart.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-range', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Priya Nandakumar';
const DEPTH_ABOVE = 'Depth 20 mm is outside 0 to 15.';
const DEPTH_BELOW = 'Depth -1 mm is outside 0 to 15.';
const RECESSION_ABOVE = 'Recession 20 mm is outside -15 to 15.';
const RECESSION_BELOW = 'Recession -20 mm is outside -15 to 15.';
const EMPTY_DEPTH = '\u00a0';
const UNMEASURED = 'Tooth 3 MB, not measured';

let chartId = '';

async function today(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function postCommand(command: Record<string, unknown>): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), commands: [command] },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function exams(): Promise<PerioExamSummaryPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
  assert.equal(response.status, 200);
  return response.body as PerioExamSummaryPayload[];
}

async function markEveryExamInError(): Promise<void> {
  if (chartId === '') return;
  await signInClinician(page);
  for (const row of await exams()) {
    if (row.status === 'entered_in_error') continue;
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
  }
}

async function currentExam(): Promise<PerioExamPayload | null> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.status, 200);
  return response.body as PerioExamPayload | null;
}

async function openPerio(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => [markEveryExamInError]));
}

async function onCell(): Promise<boolean> {
  return page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid?.startsWith('perio-site-') ?? false);
}

async function openQuickLine(): Promise<void> {
  await untilRequestsSettle(page);
  if (await onCell()) await page.press('Escape');
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
}

async function typeLine(line: string): Promise<void> {
  await openQuickLine();
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
}

async function jump(line: string, tooth: number, site: string): Promise<void> {
  await typeLine(line);
  await page.press('Enter');
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

async function activeSites(): Promise<string[]> {
  return page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>('[data-testid^="perio-site-"]')]
      .filter((element) => element.getAttribute('tabindex') === '0')
      .map((element) => element.dataset.testid ?? ''),
  );
}

async function figureText(testId: string): Promise<string> {
  return page.getByTestId(testId).evaluate((node) => node.textContent ?? '');
}

async function expectUnmeasuredTarget(): Promise<void> {
  const cell = page.getByTestId('perio-site-3-MB');
  await expect(cell).toHaveAttribute('data-depth', '');
  assert.equal(await page.getByTestId('perio-site-3-MB').locator('.depth').evaluate((node) => node.textContent ?? ''), EMPTY_DEPTH);
  await expect(cell).toHaveAttribute('aria-label', UNMEASURED);
  assert.equal(await figureText('perio-rec-3-MB'), '');
  assert.deepEqual(await activeSites(), ['perio-site-3-MB']);
  assert.equal(await currentExam(), null);
}

async function refuseOnQuickLine(line: string, sentence: string): Promise<void> {
  await openPerio();
  assert.equal(await currentExam(), null);
  await jump('3 mb', 3, 'MB');
  const cursor = await page.fetchCursor();
  await typeLine(line);
  await expect(page.getByTestId('quick-line-error')).toHaveText(sentence);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('quick-line-error')).toHaveText(sentence);
  await assertNoCommandPosts(page, cursor);
  await expectUnmeasuredTarget();
}

test('a depth of 20 on the quick line is refused with the range 0 to 15, leaves 3/MB unmeasured, and keeps the probe on 3/MB', async () => {
  await refuseOnQuickLine('3 mb 20', DEPTH_ABOVE);
});

test('recession of 20 on the quick line is refused with the range -15 to 15, leaves 3/MB unmeasured, and keeps the probe on 3/MB', async () => {
  await refuseOnQuickLine('3 mb rec 20', RECESSION_ABOVE);
});

test('recession of -20 on the quick line is refused with the range -15 to 15, leaves 3/MB unmeasured, and keeps the probe on 3/MB', async () => {
  await refuseOnQuickLine('3 mb rec -20', RECESSION_BELOW);
});

test('a minus at a depth site posts nothing and the quick line refuses -1 with the range 0 to 15, leaving 3/MB unmeasured and the probe there', async () => {
  await openPerio();
  assert.equal(await currentExam(), null);
  await jump('3 mb', 3, 'MB');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 MB · depth · → · Esc ends');
  const cursor = await page.fetchCursor();
  await page.press('-');
  await expect(page.getByTestId('perio-site-3-MB')).toBeFocused();
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 MB · depth · → · Esc ends');
  await assertNoCommandPosts(page, cursor);
  await expectUnmeasuredTarget();
  const typed = await page.fetchCursor();
  await typeLine('3 mb -1');
  await expect(page.getByTestId('quick-line-error')).toHaveText(DEPTH_BELOW);
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-error')).toHaveText(DEPTH_BELOW);
  await assertNoCommandPosts(page, typed);
  await expectUnmeasuredTarget();
});

test('each probe digit is its own depth, so 2 then 0 stores 2 at 3/MB and 0 at 4/DB', async () => {
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await page.press('2');
  await expect(page.getByTestId('perio-site-4-DB')).toBeFocused();
  await page.press('0');
  await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '2');
  await expect(page.getByTestId('perio-site-4-DB')).toHaveAttribute('data-depth', '0');
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  const exam = await currentExam();
  assert.ok(exam);
  assert.deepEqual(
    exam.sites.map((reading) => [reading.tooth, reading.site, reading.depth_mm, reading.recession_mm]).sort(),
    [
      [3, 'MB', 2, null],
      [4, 'DB', 0, null],
    ],
  );
});

test('each probe recession digit is its own millimetre, so 2 is recession 2 and minus then 2 is recession -2', async () => {
  await openPerio();
  await pressSequence(page, ['Control+Space', 'v', 'r']);
  await jump('3 mb', 3, 'MB');
  await page.press('5');
  await expect(page.getByTestId('perio-site-3-MB')).toBeFocused();
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 MB · recession · → · Esc ends');
  await page.press('2');
  await expect(page.getByTestId('perio-site-4-DB')).toBeFocused();
  await expect(page.getByTestId('perio-rec-3-MB')).toHaveText('2');
  await page.press('4');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #4 DB · recession · → · Esc ends');
  await page.press('-');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #4 DB · recession - · → · Esc ends');
  await page.press('2');
  await expect(page.getByTestId('perio-rec-4-DB')).toHaveText('-2');
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  const exam = await currentExam();
  assert.ok(exam);
  assert.deepEqual(
    exam.sites.map((reading) => [reading.tooth, reading.site, reading.depth_mm, reading.recession_mm]).sort(),
    [
      [3, 'MB', 5, 2],
      [4, 'DB', 4, -2],
    ],
  );
});
