import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { PerioExamPayload, PerioExamSummaryPayload, PerioSiteReadingPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  delay,
  holdFirstChartPost,
  waitForCommands,
  officeLocal,
  openChartAsClinician,
  pageJson,
  reloadIntoPerio,
  signInClinician,
} from './chart.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-perio-probe', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Marisol Vega';
const DAYS_BEFORE = 6;
const PAST_SENTENCE = 'A past perio exam is read-only. Choose the new exam to enter readings.';
const FINISHED_SENTENCE = 'This exam is finished. Revise it with a reason.';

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
  assert.equal(response.ok, true);
  return response.body as PerioExamSummaryPayload[];
}

async function markEveryExamInError(): Promise<void> {
  for (const row of await exams()) {
    if (row.status === 'entered_in_error') continue;
    await postCommand({ command: 'enter_in_error', stream: { perio_exam: row.id }, reason: 'test cleanup' });
  }
}

async function sites(): Promise<PerioSiteReadingPayload[]> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  const exam = response.body as PerioExamPayload | null;
  return exam?.sites ?? [];
}

async function siteOf(tooth: number, site: string): Promise<PerioSiteReadingPayload | undefined> {
  return (await sites()).find((reading) => reading.tooth === tooth && reading.site === site);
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

async function focusedTestId(): Promise<string> {
  return page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? '');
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

async function press(...keys: string[]): Promise<void> {
  for (const key of keys) await page.press(key);
}

async function expectFocus(tooth: number, site: string): Promise<void> {
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toBeFocused();
}

async function setPreference(key: 'i' | 'r'): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', key]);
}

async function expectDepth(tooth: number, site: string, depth: string): Promise<void> {
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  await expect(page.getByTestId(`perio-site-${tooth}-${site}`)).toHaveAttribute('data-depth', depth);
}

test('digits on a focused cell store a triplet at three explicit facial sites and move focus one site at a time with the status line naming where the probe is', async () => {
  await openPerio();
  await jump('3 db', 3, 'DB');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 DB · depth · → · Esc ends');
  await press('3');
  await expectFocus(3, 'B');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 B · depth · → · Esc ends');
  await press('4');
  await expectFocus(3, 'MB');
  await press('5');
  await expectFocus(4, 'DB');
  await expectDepth(3, 'DB', '3');
  await expectDepth(3, 'B', '4');
  await expectDepth(3, 'MB', '5');
  const stored = await sites();
  assert.deepEqual(
    stored.map((reading) => [reading.tooth, reading.site, reading.depth_mm]).sort(),
    [
      [3, 'B', 4],
      [3, 'DB', 3],
      [3, 'MB', 5],
    ],
  );
  assert.equal(stored.every((reading) => reading.depth_provenance === 'measured'), true);
});

test('a measurement is completed with the keyboard alone: focus a site, enter a depth, and focus moves to the next site', async () => {
  await openPerio();
  await press('Enter');
  const first = await page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? '');
  assert.match(first, /^perio-site-\d+-[A-Z]+$/);
  await press('4');
  const second = await page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? '');
  assert.notEqual(second, first);
  assert.match(second, /^perio-site-\d+-[A-Z]+$/);
  await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
  await expect(page.getByTestId(first)).toHaveAttribute('data-depth', '4');
  await expect(page.getByTestId(second)).toHaveAttribute('data-depth', '');
});

test('the path skips a pontic and keeps an implant by default, then skips the implant once v i is on and the choice survives a reload', async () => {
  await openPerio();
  await jump('5 mb', 5, 'MB');
  await press('2');
  await expectFocus(7, 'DB');
  await jump('31 mb', 31, 'MB');
  await press('2');
  await expectFocus(30, 'DB');
  await expectDepth(31, 'MB', '2');
  await press('Escape');
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-row-view.skip_implants')).toHaveAttribute('aria-pressed', 'false');
  await page.press('i');
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-row-view.skip_implants')).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTestId('menu-row-view.alternate_recession')).toHaveAttribute('aria-pressed', 'false');
  await page.press('Escape');
  await page.press('Escape');
  await jump('31 mb', 31, 'MB');
  await press('3');
  await expectFocus(29, 'DB');
  await expectDepth(31, 'MB', '3');
  assert.equal(await siteOf(30, 'DB'), undefined);
  assert.equal(await siteOf(30, 'B'), undefined);
  assert.equal((await siteOf(5, 'MB'))?.depth_mm, 2);
  assert.equal(await siteOf(6, 'DB'), undefined);
  await reloadIntoPerio(page);
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-row-view.skip_implants')).toHaveAttribute('aria-pressed', 'true');
  await page.press('i');
  await pressSequence(page, ['Control+Space', 'v']);
  await expect(page.getByTestId('menu-row-view.skip_implants')).toHaveAttribute('aria-pressed', 'false');
});

test('r reverses along the same path, stores the depth at the focused site first, and shows the direction in the status', async () => {
  await openPerio();
  await jump('3 db', 3, 'DB');
  await press('r');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 DB · depth · ← · Esc ends');
  await press('4');
  await expectFocus(2, 'MB');
  await expectDepth(3, 'DB', '4');
  await expectDepth(2, 'MB', '');
  await press('5');
  await expectFocus(2, 'B');
  await press('r');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #2 B · depth · → · Esc ends');
  await press('6');
  await expectFocus(2, 'MB');
  await expectDepth(2, 'B', '6');
  assert.equal((await siteOf(2, 'MB'))?.depth_mm, 5);
  assert.equal((await siteOf(2, 'B'))?.depth_mm, 6);
});

test('v r asks for a recession at the same site after each depth, a minus arms a negative and Space skips it', async () => {
  await openPerio();
  await setPreference('r');
  await jump('3 mb', 3, 'MB');
  await press('5');
  await expectFocus(3, 'MB');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 MB · recession · → · Esc ends');
  await press('-');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #3 MB · recession - · → · Esc ends');
  await press('2');
  await expectFocus(4, 'DB');
  await expect(page.getByTestId('chart-status')).toHaveText('Probe · #4 DB · depth · → · Esc ends');
  await expect(page.getByTestId('perio-rec-3-MB')).toHaveText('-2');
  const first = await siteOf(3, 'MB');
  assert.equal(first?.depth_mm, 5);
  assert.equal(first?.recession_mm, -2);
  await press('6');
  await expectFocus(4, 'DB');
  await expectDepth(4, 'DB', '6');
  await press('Space');
  await expectFocus(4, 'B');
  const skipped = await siteOf(4, 'DB');
  assert.equal(skipped?.depth_mm, 6);
  assert.equal(skipped?.recession_mm, null);
  await press('7');
  await press('3');
  await expectFocus(4, 'MB');
  await expect(page.getByTestId('perio-rec-4-B')).toHaveText('3');
  assert.equal((await siteOf(4, 'B'))?.recession_mm, 3);
  assert.equal((await siteOf(4, 'B'))?.depth_mm, 7);
});

test('a quick line of a tooth and one site jumps the probe there, so the next depth lands there and not at the previous target', async () => {
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await typeLine('7 dl');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Jump to #7 DL');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expectFocus(7, 'DL');
  await assertNoCommandPosts(page, cursor);
  await press('4');
  await expectFocus(5, 'ML');
  await expectDepth(7, 'DL', '4');
  assert.equal((await siteOf(7, 'DL'))?.depth_mm, 4);
  assert.equal(await siteOf(3, 'MB'), undefined);
});

test('a jump to a tooth the grid shows absent is refused and moves nothing', async () => {
  await openPerio();
  await jump('3 mb', 3, 'MB');
  await typeLine('6 dl');
  await expect(page.getByTestId('quick-line-error')).toHaveText('#6 is a pontic and takes no perio readings.');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  await expect(page.getByTestId('quick-line')).toHaveValue('6 dl');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
});

test('b on selected cells sets bleeding at those cells only, and the other sites of the tooth stay unrecorded', async () => {
  await openPerio();
  const order = await page.evaluate(() =>
    Array.from(document.querySelectorAll('[data-testid="perio-tooth-3"] [data-band="buccal"] button')).map(
      (button) => (button as HTMLElement).dataset.testid?.replace('perio-site-3-', '') ?? '',
    ),
  );
  assert.deepEqual([...order].sort(), ['B', 'DB', 'MB']);
  const token = (site: string) => (site === 'B' ? 'bm' : site.toLowerCase());
  await jump(`3 ${token(order[0])}`, 3, order[0]);
  await press('Enter');
  for (const site of order.slice(1)) {
    await press('ArrowRight');
    await expectFocus(3, site);
    await press('Enter');
  }
  for (const site of order) await expect(page.getByTestId(`perio-site-3-${site}`)).toHaveAttribute('aria-pressed', 'true');
  await press('b');
  await expect(page.getByTestId('perio-bleed-3-MB')).toBeVisible();
  await expect(page.getByTestId('perio-bleed-3-B')).toBeVisible();
  await expect(page.getByTestId('perio-bleed-3-DB')).toBeVisible();
  for (const site of ['ML', 'L', 'DL']) {
    await expect(page.getByTestId(`perio-site-3-${site}`)).toHaveAttribute('data-bleeding', 'false');
  }
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'false');
  const stored = await sites();
  assert.deepEqual(
    stored.map((reading) => [reading.tooth, reading.site, reading.bleeding]).sort(),
    [
      [3, 'B', true],
      [3, 'DB', true],
      [3, 'MB', true],
    ],
  );
});

test('b and s toggle bleeding and suppuration on the last posted site, not the focused one, and a second press clears it', async () => {
  await openPerio();
  await jump('3 db', 3, 'DB');
  const cursor = await page.fetchCursor();
  await press('b');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await press('3');
  await expectFocus(3, 'B');
  await press('b');
  await expect(page.getByTestId('perio-bleed-3-DB')).toBeVisible();
  await expect(page.getByTestId('perio-bleed-3-B')).toHaveCount(0);
  await press('s');
  await expect(page.getByTestId('perio-pus-3-DB')).toBeVisible();
  await expect(page.getByTestId('perio-pus-3-B')).toHaveCount(0);
  await press('b');
  await expect(page.getByTestId('perio-bleed-3-DB')).toHaveCount(0);
  await expect(page.getByTestId('perio-pus-3-DB')).toBeVisible();
  await expectFocus(3, 'B');
  const stored = await siteOf(3, 'DB');
  assert.equal(stored?.bleeding, false);
  assert.equal(stored?.suppuration, true);
  assert.equal(stored?.depth_mm, 3);
});

test('u posts under threshold, Space skips and Backspace steps back without posting, and Esc leaves the grid and clears the probe status', async () => {
  await openPerio();
  await jump('3 db', 3, 'DB');
  await press('u');
  await expectFocus(3, 'B');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-under', 'true');
  const cursor = await page.fetchCursor();
  await press('Space');
  await expectFocus(3, 'MB');
  await press('Backspace');
  await expectFocus(3, 'B');
  await press('Backspace');
  await expectFocus(3, 'DB');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-under', 'false');
  await press('Escape');
  await expect(page.getByTestId('chart-status')).toHaveCount(0);
  await expect(page.getByTestId('chart')).toBeFocused();
  await expect(page.getByTestId('perio-grid')).toBeVisible();
});

test('on a finished exam digits post nothing and the status line says the exam is finished', async () => {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
  await postCommand({
    command: 'record_perio_readings',
    input: {
      chart_id: chartId,
      exam_on: await today(),
      entries: [{ teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 4, bleeding: null }],
    },
  });
  const [exam] = await exams();
  await postCommand({ command: 'finish_perio_exam', exam_id: exam.id, acknowledge_incomplete: true });
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await page.press('Enter');
  const cursor = await page.fetchCursor();
  const before = await focusedTestId();
  await press('7');
  await expect(page.getByTestId('chart-status')).toHaveText(
    new RegExp(`^Probe · #\\d+ [A-Z]+ · ${FINISHED_SENTENCE.replace('.', '\\.')} · Esc ends$`),
  );
  await press('u', 'b', 'Space', 'r');
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await focusedTestId(), before);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
  assert.equal((await siteOf(3, 'DB'))?.depth_mm, 4);
  assert.equal((await sites()).length, 1);
});

test('on a past exam digits post nothing and the status line says the exam is in the past', async () => {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
  const earlier = new Date(`${await today()}T00:00:00Z`);
  earlier.setUTCDate(earlier.getUTCDate() - DAYS_BEFORE);
  await postCommand({
    command: 'record_perio_readings',
    input: {
      chart_id: chartId,
      exam_on: earlier.toISOString().slice(0, 10),
      entries: [{ teeth: { first: 3, last: 3 }, sites: ['DB'], depth_mm: 4, bleeding: null }],
    },
  });
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await pressSequence(page, ['Control+Space', 'v', 'e']);
  await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
  await page.press('1');
  await expect(page.getByTestId('perio-exam-date')).not.toContainText('New exam');
  await page.press('Enter');
  const cursor = await page.fetchCursor();
  const before = await focusedTestId();
  await press('7');
  await expect(page.getByTestId('chart-status')).toContainText(PAST_SENTENCE);
  await delay(300);
  await assertNoCommandPosts(page, cursor);
  assert.equal(await focusedTestId(), before);
  await expect(page.getByTestId('quick-line-error')).toHaveCount(0);
});

test('with cells selected, Esc clears the selection and Backspace undoes the selected sites before the probe takes either key', async () => {
  await openPerio();
  await jump('3 db', 3, 'DB');
  await press('4');
  await expectFocus(3, 'B');
  await press('Backspace');
  await expectFocus(3, 'DB');
  await expectDepth(3, 'DB', '4');
  await expect(page.getByTestId('chart-toast')).toBeVisible();
  await press('Enter');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'true');
  await press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'true');
  await press('Escape');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('aria-pressed', 'false');
  await expectFocus(3, 'DB');
  await press('Enter');
  await press('Backspace');
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-depth', '');
  assert.equal(await siteOf(3, 'DB'), undefined);
});

test('two quick b presses on a site with no bleeding leave it off, because each press flips what the probe last posted', async () => {
  await openPerio();
  await jump('3 db', 3, 'DB');
  await press('3');
  await expectFocus(3, 'B');
  await expectDepth(3, 'DB', '3');
  assert.equal((await siteOf(3, 'DB'))?.bleeding, false);
  const cursor = await page.fetchCursor();
  await holdFirstChartPost(page);
  await press('b', 'b');
  await delay(300);
  await page.releaseHold();
  await waitForCommands(page, cursor, 2);
  await expect(page.getByTestId('perio-site-3-DB')).toHaveAttribute('data-bleeding', 'false');
  const stored = await siteOf(3, 'DB');
  assert.equal(stored?.bleeding, false);
  assert.equal(stored?.depth_mm, 3);
});
