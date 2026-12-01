import assert from 'node:assert/strict';
import { after, beforeEach, describe, it } from 'node:test';
import type { ChartSummaryPayload, PerioExamPayload, PerioExamSummaryPayload, PermissionsPayload, SessionPayload } from '../src/lib/api/types.ts';
import { recallDay } from '../src/lib/chart/banner.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { chartIdNamed, firstOfficeId, officeLocal, openChart, openChartAsClinician, pageJson, signInClinician, waitForCommand } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-perio-views', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

describe('perio-audit-view', () => {
  const PATIENT = 'Owen Mbeki';

  const SEEDED_DEPTH = 4;

  const AMENDED_DEPTH = 5;

  let chartId = '';

  async function today(): Promise<string> {
    return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  }

  async function postCommand(command: Record<string, unknown>): Promise<string> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), commands: [command] },
    });
    assert.equal(response.ok, true, JSON.stringify(response.body));
    return (response.body as { command_id: string }).command_id;
  }

  async function record(tooth: number, site: string, depth: number): Promise<void> {
    await postCommand({
      command: 'record_perio_readings',
      input: {
        chart_id: chartId,
        exam_on: await today(),
        entries: [{ teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: depth, bleeding: null }],
      },
    });
  }

  async function currentExam(): Promise<PerioExamPayload | null> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
    assert.equal(response.ok, true);
    return response.body as PerioExamPayload | null;
  }

  async function liveExam(): Promise<PerioExamPayload> {
    const exam = await currentExam();
    assert.ok(exam);
    return exam;
  }

  async function listed(): Promise<PerioExamSummaryPayload[]> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
    assert.equal(response.ok, true);
    return response.body as PerioExamSummaryPayload[];
  }

  async function dayLabel(): Promise<string> {
    return recallDay((await liveExam()).exam_on, await today());
  }

  async function clearLiveExams(): Promise<void> {
    if (chartId === '') return;
    for (let guard = 0; guard < 5; guard += 1) {
      const exam = await currentExam();
      if (exam === null) return;
      await postCommand({ command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' });
    }
    assert.equal(await currentExam(), null);
  }

  async function openPerio(): Promise<void> {
    await openChartAsClinician(page, PATIENT);
    await page.startKeyboardOnly();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
  }

  async function pick(tooth: number, site: string): Promise<void> {
    const cell = page.getByTestId(`perio-site-${tooth}-${site}`);
    await page.press('Enter');
    for (let guard = 0; guard < 60; guard += 1) {
      if ((await cell.evaluate((element) => element === document.activeElement)) === true) break;
      await page.press('ArrowRight');
    }
    await expect(cell).toBeFocused();
    await page.press('Enter');
    await expect(cell).toHaveAttribute('aria-pressed', 'true');
  }

  async function prepare(): Promise<void> {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await clearLiveExams();
  }

  function test(name: string, run: () => Promise<void>): void {
    it(name, () => runKeyboardTest(page, name, run, () => [clearLiveExams]));
  }

  test('a finished exam revised at 3/MB shows pocket depth 5', async () => {
    await prepare();
    await record(3, 'MB', SEEDED_DEPTH);
    const examId = (await liveExam()).id;
    await postCommand({ command: 'finish_perio_exam', exam_id: examId, acknowledge_incomplete: true });
    await openPerio();
    const cell = page.getByTestId('perio-site-3-MB');
    await expect(cell).toHaveAttribute('data-depth', String(SEEDED_DEPTH));
    await expect(cell.locator('.depth')).toHaveText(String(SEEDED_DEPTH));
    await pick(3, 'MB');
    await pressSequence(page, ['Control+Space', 'r', 'v']);
    await answer(page, 'Corrected values', String(AMENDED_DEPTH));
    await answer(page, 'Reason', 'transcription correction');
    await confirmWithY(page, 'Revise perio values', `Revise #3 MB to ${AMENDED_DEPTH} on ${PATIENT}'s ${await dayLabel()} exam?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Revised ${PATIENT}: #3 MB to ${AMENDED_DEPTH}`);
    await expect(cell).toHaveAttribute('data-depth', String(AMENDED_DEPTH));
    await expect(cell.locator('.depth')).toHaveText(String(AMENDED_DEPTH));
    const shown = await liveExam();
    assert.equal(shown.id, examId);
    assert.equal(shown.status, 'finished');
    assert.equal(shown.sites.find((reading) => reading.tooth === 3 && reading.site === 'MB')?.depth_mm, AMENDED_DEPTH);
  });

  test('a draft exam marked entered in error leaves the active exam picker', async () => {
    await prepare();
    await record(3, 'MB', SEEDED_DEPTH);
    const exam = await liveExam();
    const examId = exam.id;
    const day = recallDay(exam.exam_on, await today());
    await openPerio();
    await pressSequence(page, ['Control+Space', 'r', 'x']);
    await answer(page, 'Reason', 'duplicate draft');
    await confirmWithY(page, 'Exam entered in error', `Mark ${PATIENT}'s ${day} exam entered in error?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Marked ${PATIENT}'s ${day} exam entered in error`);
    await expect(page.getByTestId('perio-exam')).toHaveCount(0);
    await expect(page.locator(`[data-testid="perio-exam"][data-exam-id="${examId}"]`)).toHaveCount(0);
    const rows = await listed();
    const marked = rows.find((row) => row.id === examId);
    assert.ok(marked);
    assert.equal(marked.status, 'entered_in_error');
    assert.equal(marked.takes_readings, false);
    assert.equal(marked.carry_source, false);
    assert.equal(marked.site_count, 1);
    assert.equal(marked.sites_assessed, 1);
    assert.equal(marked.sites_eligible, 192);
    assert.equal(marked.coverage, 'partial');
    assert.equal(marked.exam_on, exam.exam_on);
    const errorCount = rows.filter((row) => row.status === 'entered_in_error').length;
    await expect(page.getByTestId('perio-exam-errors')).toHaveText(`${errorCount} entered in error`);
    await expect(page.getByTestId('perio-exam-new')).toHaveText(`New exam ${shortDate(await today())}`);
    await pressSequence(page, ['Control+Space', 'v', 'e']);
    await page.press('e');
    await expect(page.getByTestId('perio-exam-errors')).toHaveAttribute('aria-expanded', 'true');
    const chip = page.locator(`[data-testid="perio-exam"][data-exam-id="${examId}"]`);
    await expect(chip).toHaveCount(1);
    await expect(chip).toHaveAttribute('data-takes-readings', 'false');
    await expect(chip).toHaveAttribute('data-exam-on', exam.exam_on);
    await expect(chip).toHaveText(
      `${shortDate(marked.exam_on)} · 1/192 sites assessed · incomplete · entered in error`,
    );
  });
});

describe('perio-stage-report', () => {
  function test(name: string, run: () => Promise<void>, cleanup: Parameters<typeof runKeyboardTest>[3]): void {
    it(name, () => runKeyboardTest(page, name, run, cleanup));
  }

  const MARISOL = 'Marisol Vega';

  async function liveSummary(): Promise<ChartSummaryPayload> {
    const response = await pageJson(page, `/api/charts/${await chartIdNamed(page, MARISOL)}/summary`);
    assert.equal(response.ok, true);
    return response.body as ChartSummaryPayload;
  }

  async function examDay(examOn: string): Promise<string> {
    const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
    const text = shortDate(examOn);
    return examOn.slice(0, 4) === today.slice(0, 4) ? text.slice(0, text.lastIndexOf(',')) : text;
  }

  async function restoreMarisolStage(): Promise<void> {
    await signInClinician(page);
    const latest = (await liveSummary()).perio_exams[0];
    if (latest?.stage === 3 && latest.grade === 'B') return;
    const chartId = await chartIdNamed(page, MARISOL);
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'stage_perio_exam', exam_id: latest.id, stage: 3, grade: 'B' }],
      },
    });
    assert.equal(response.ok, true, JSON.stringify(response.body));
  }

  test(
    't g opens Perio stage changes and shows the patient whose stage rose from II to III with both exam dates, and after the latest exam is restaged by keys the report shows the new stage',
    async () => {
      await openChartAsClinician(page, MARISOL);
      await page.startKeyboardOnly();
      await expect(page.getByTestId('chart-patient')).toBeVisible();
      const exams = (await liveSummary()).perio_exams;
      assert.equal(exams.length, 2);
      assert.deepEqual([exams[0].stage, exams[0].grade], [3, 'B']);
      assert.deepEqual([exams[1].stage, exams[1].grade], [2, 'B']);
      await pressSequence(page, ['Control+Space', 't', 'g']);
      await expect(page.getByTestId('report-title')).toHaveText('Perio stage changes');
      await expect(page.getByTestId('report-row')).toHaveCount(1);
      const cell = (column: string) => page.locator(`[data-testid="report-row"] td[data-column="${column}"]`);
      await expect(cell('patient')).toHaveText('Vega, Marisol');
      await expect(cell('previous_exam_on')).toHaveText(shortDate(exams[1].exam_on));
      await expect(cell('was')).toHaveText('Stage II grade B');
      await expect(cell('exam_on')).toHaveText(shortDate(exams[0].exam_on));
      await expect(cell('now')).toHaveText('Stage III grade B');
      await page.press('Escape');
      await expect(page.getByTestId('report-card')).toHaveCount(0);
      await pressSequence(page, ['Control+Space', 'r', 'g']);
      await expect(page.getByTestId('menu-title')).toHaveText('Stage');
      await page.press('4');
      await expect(page.getByTestId('menu-title')).toHaveText('Grade');
      await page.press('c');
      await confirmWithY(
        page,
        'Stage and grade',
        `Stage IV grade C periodontitis on ${MARISOL}'s ${await examDay(exams[0].exam_on)} exam?`,
      );
      await expect(page.getByTestId('chart-toast')).toContainText('Staged Marisol Vega: stage IV grade C');
      await pressSequence(page, ['Control+Space', 't', 'g']);
      await expect(page.getByTestId('report-title')).toHaveText('Perio stage changes');
      await expect(page.getByTestId('report-row')).toHaveCount(1);
      await expect(cell('patient')).toHaveText('Vega, Marisol');
      await expect(cell('previous_exam_on')).toHaveText(shortDate(exams[1].exam_on));
      await expect(cell('was')).toHaveText('Stage II grade B');
      await expect(cell('exam_on')).toHaveText(shortDate(exams[0].exam_on));
      await expect(cell('now')).toHaveText('Stage IV grade C');
    },
    () => [restoreMarisolStage],
  );
});

describe('perio-view-only', () => {
  const PATIENT = 'Beatrix Hollis';

  const DAYS_BEFORE = 6;

  const EARLIER_MB = 4;

  const EARLIER_B = 2;

  const TODAY_OTHER = 3;

  const DENIED = 'You do not have permission to record this, so it was not saved.';

  let chartId = '';

  let earlierId = '';

  let earlierOn = '';

  async function today(): Promise<string> {
    return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  }

  async function earlierDay(): Promise<string> {
    const date = new Date(`${await today()}T00:00:00Z`);
    date.setUTCDate(date.getUTCDate() - DAYS_BEFORE);
    return date.toISOString().slice(0, 10);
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

  function entry(tooth: number, site: string, depth: number): Record<string, unknown> {
    return { teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: depth, bleeding: null };
  }

  async function seedExams(): Promise<void> {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    earlierOn = await earlierDay();
    await postCommand({
      command: 'record_perio_readings',
      input: { chart_id: chartId, exam_on: earlierOn, entries: [entry(3, 'MB', EARLIER_MB), entry(3, 'B', EARLIER_B)] },
    });
    const listed = await exams();
    const earlier = listed.find((row) => row.exam_on === earlierOn);
    assert.ok(earlier);
    earlierId = earlier.id;
    await postCommand({ command: 'finish_perio_exam', exam_id: earlierId, acknowledge_incomplete: true });
    await postCommand({
      command: 'record_perio_readings',
      input: { chart_id: chartId, exam_on: await today(), entries: [entry(14, 'MB', TODAY_OTHER)] },
    });
  }

  async function examAt(path: string): Promise<PerioExamPayload> {
    const response = await pageJson(page, path);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as PerioExamPayload;
  }

  function depths(exam: PerioExamPayload): Array<[number, string, number | null]> {
    return exam.sites.map((reading) => [reading.tooth, reading.site, reading.depth_mm]).sort();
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

  async function commandPosts(cursor: number): Promise<Array<{ status: number; url: string; requestBody: string }>> {
    const log = await page.fetchLog();
    return log
      .slice(cursor)
      .filter((entry) => entry.done && entry.method === 'POST' && entry.url.includes('/api/') && entry.url.includes('/commands'))
      .map((entry) => ({ status: entry.status, url: entry.url, requestBody: entry.requestBody }));
  }

  function assertDepthSix(requestBody: string): void {
    const parsed = JSON.parse(requestBody) as {
      commands: Array<{ command: string; input: { entries: Array<{ teeth: { first: number; last: number }; sites: string[]; depth_mm: number | null }> } }>;
    };
    assert.equal(parsed.commands.length, 1);
    assert.equal(parsed.commands[0].command, 'record_perio_readings');
    assert.equal(parsed.commands[0].input.entries.length, 1);
    assert.deepEqual(parsed.commands[0].input.entries[0].teeth, { first: 3, last: 3 });
    assert.deepEqual(parsed.commands[0].input.entries[0].sites, ['MB']);
    assert.equal(parsed.commands[0].input.entries[0].depth_mm, 6);
  }

  function test(name: string, run: () => Promise<void>): void {
    it(name, () => runKeyboardTest(page, name, run, () => [markEveryExamInError]));
  }

  test('a treatment coordinator with chart.view and without chart.record is refused a depth at 3/MB and can still open the earlier exam', async () => {
    await seedExams();
    await page.signInAs(DEMO_USERS.treatmentCoordinator);
    const officeId = await firstOfficeId(page);
    const permissions = await pageJson(page, `/api/permissions?office_id=${encodeURIComponent(officeId)}`);
    assert.equal(permissions.status, 200);
    const held = (permissions.body as PermissionsPayload).held;
    assert.equal(held.includes('chart.view'), true);
    assert.equal(held.includes('chart.record'), false);
    await openChart(page, chartId);
    await page.startKeyboardOnly();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    const todayExam = await examAt(`/api/charts/${encodeURIComponent(chartId)}/perio`);
    assert.equal(todayExam.exam_on, await today());
    assert.deepEqual(depths(todayExam), [[14, 'MB', TODAY_OTHER]]);
    await openQuickLine();
    await typeIntoFocused(page, page.getByTestId('quick-line'), '3 mb');
    await page.press('Enter');
    await expect(page.getByTestId('perio-site-3-MB')).toBeFocused();
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '');
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('aria-label', 'Tooth 3 MB, not measured');
    const probeCursor = await page.fetchCursor();
    await page.press('6');
    await expect(page.getByTestId('quick-line-error')).toHaveText(DENIED);
    const probePosts = await commandPosts(probeCursor);
    assert.equal(probePosts.length, 1);
    assert.equal(probePosts[0].status, 403);
    assert.match(probePosts[0].url, /\/api\/charts\/[^/]+\/commands$/);
    assertDepthSix(probePosts[0].requestBody);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '');
    assert.equal(await page.getByTestId('perio-site-3-MB').locator('.depth').evaluate((node) => node.textContent ?? ''), '\u00a0');
    const lineCursor = await page.fetchCursor();
    await openQuickLine();
    await typeIntoFocused(page, page.getByTestId('quick-line'), '3 mb 6');
    await page.press('Enter');
    await expect(page.getByTestId('quick-line-error')).toHaveText(DENIED);
    const linePosts = await commandPosts(lineCursor);
    assert.equal(linePosts.length, 1);
    assert.equal(linePosts[0].status, 403);
    assert.match(linePosts[0].url, /\/api\/charts\/[^/]+\/commands$/);
    assertDepthSix(linePosts[0].requestBody);
    const storedToday = await examAt(`/api/charts/${encodeURIComponent(chartId)}/perio`);
    assert.deepEqual(depths(storedToday), [[14, 'MB', TODAY_OTHER]]);
    await page.press('Escape');
    await pressSequence(page, ['Control+Space', 'v', 'e']);
    await expect(page.getByTestId('menu-title')).toHaveText('Perio exam');
    const key = await page.getByTestId(`menu-row-${earlierId}`).locator('kbd').evaluate((node) => (node.textContent ?? '').trim());
    assert.match(key, /^[1-9]$/);
    await page.press(key);
    await expect(page.getByTestId('perio-readonly')).toBeVisible();
    await expect(page.getByTestId('perio-exam-date')).toHaveText(`Exam ${shortDate(earlierOn)} · Finished · incomplete`);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', String(EARLIER_MB));
    await expect(page.getByTestId('perio-site-3-MB').locator('.depth')).toHaveText(String(EARLIER_MB));
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('aria-label', `Tooth 3 MB, ${EARLIER_MB} mm`);
    await expect(page.getByTestId('perio-site-3-B')).toHaveAttribute('data-depth', String(EARLIER_B));
    await expect(page.getByTestId('perio-site-14-MB')).toHaveAttribute('data-depth', '');
    const storedEarlier = await examAt(`/api/charts/${encodeURIComponent(chartId)}/perio/exams/${encodeURIComponent(earlierId)}`);
    assert.equal(storedEarlier.exam_on, earlierOn);
    assert.equal(storedEarlier.status, 'finished');
    assert.deepEqual(depths(storedEarlier), [
      [3, 'B', EARLIER_B],
      [3, 'MB', EARLIER_MB],
    ]);
  });
});

describe('perio-zero', () => {
  const PATIENT = 'Owen Mbeki';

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

  async function currentExam(): Promise<PerioExamPayload | null> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
    assert.equal(response.ok, true, JSON.stringify(response.body));
    return response.body as PerioExamPayload | null;
  }

  async function liveExam(): Promise<PerioExamPayload> {
    const exam = await currentExam();
    assert.ok(exam);
    return exam;
  }

  async function exams(): Promise<PerioExamSummaryPayload[]> {
    const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/exams?on=${await today()}`);
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as PerioExamSummaryPayload[];
  }

  async function clearLiveExams(): Promise<void> {
    if (chartId === '') return;
    await signInClinician(page);
    for (let guard = 0; guard < 5; guard += 1) {
      const exam = await currentExam();
      if (exam === null) return;
      await postCommand({ command: 'enter_in_error', stream: { perio_exam: exam.id }, reason: 'test cleanup' });
    }
    assert.equal(await currentExam(), null);
  }

  async function openPerio(): Promise<void> {
    await openChartAsClinician(page, PATIENT);
    await page.startKeyboardOnly();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
  }

  async function prepare(): Promise<void> {
    await signInClinician(page);
    chartId = await chartIdNamed(page, PATIENT);
    await clearLiveExams();
  }

  function test(name: string, run: () => Promise<void>): void {
    it(name, () => runKeyboardTest(page, name, run, () => [clearLiveExams]));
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

  async function enterLine(line: string, preview: string): Promise<FetchEntry> {
    await openQuickLine();
    await typeIntoFocused(page, page.getByTestId('quick-line'), line);
    await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
    const cursor = await page.fetchCursor();
    await page.press('Enter');
    const entry = await waitForCommand(page, cursor);
    await expect(page.locator('[data-pending="true"]')).toHaveCount(0);
    return entry;
  }

  function assertPostedDepth(entry: FetchEntry, site: string, depth: number): void {
    const parsed = JSON.parse(entry.requestBody) as {
      commands: Array<{
        command: string;
        input: { entries: Array<{ teeth: { first: number; last: number }; sites: string[]; depth_mm: number | null }> };
      }>;
    };
    assert.equal(parsed.commands.length, 1);
    assert.equal(parsed.commands[0].command, 'record_perio_readings');
    const entries = parsed.commands[0].input.entries;
    assert.equal(entries.length, 1);
    assert.deepEqual(entries[0].teeth, { first: 3, last: 3 });
    assert.deepEqual(entries[0].sites, [site]);
    assert.equal(entries[0].depth_mm, depth);
  }

  async function signOutByKeys(): Promise<void> {
    await pressSequence(page, ['Control+Space', 'q']);
    await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
    await page.press('Enter');
    await expect(demoRole(page, 'Front desk')).toBeFocused();
  }

  async function sessionNow(): Promise<SessionPayload> {
    const response = await pageJson(page, '/api/session');
    assert.equal(response.status, 200, JSON.stringify(response.body));
    return response.body as SessionPayload;
  }

  function toothDepths(exam: PerioExamPayload, tooth: number): Array<[string, number | null]> {
    return exam.sites
      .filter((reading) => reading.tooth === tooth)
      .map((reading) => [reading.site, reading.depth_mm] as [string, number | null])
      .sort((left, right) => left[0].localeCompare(right[0]));
  }

  test('a depth of 0 entered at 3/MB by keys is shown as a measured 0 mm and 3/B, left alone, reads not measured', async () => {
    await prepare();
    await openPerio();
    const posted = await enterLine('3 mb 0', 'Perio #3 MB: depth 0 mm');
    assert.equal(posted.status, 200);
    assert.equal(posted.ok, true);
    assertPostedDepth(posted, 'MB', 0);
    const mesial = page.getByTestId('perio-site-3-MB');
    await expect(mesial).toHaveAttribute('data-depth', '0');
    await expect(mesial.locator('.depth')).toHaveText('0');
    await expect(mesial).toHaveAttribute('aria-label', 'Tooth 3 MB, 0 mm');
    const buccal = page.getByTestId('perio-site-3-B');
    await expect(buccal).toHaveAttribute('data-depth', '');
    await expect(buccal.locator('.depth')).toHaveText('');
    await expect(buccal).toHaveAttribute('aria-label', 'Tooth 3 B, not measured');
    const exam = await liveExam();
    const measured = exam.sites.find((reading) => reading.tooth === 3 && reading.site === 'MB');
    assert.ok(measured);
    assert.equal(measured.depth_mm, 0);
    assert.deepEqual(
      exam.sites.filter((reading) => reading.tooth === 3 && reading.site === 'B' && reading.depth_mm !== null),
      [],
    );
  });

  test("one user's depth at 3/MB and a second user's depth at 3/B stand side by side in the same exam", async () => {
    await prepare();
    await openPerio();
    const first = await enterLine('3 mb 4', 'Perio #3 MB: depth 4 mm');
    assert.equal(first.status, 200);
    assert.equal(first.ok, true);
    assertPostedDepth(first, 'MB', 4);
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '4');
    await signOutByKeys();
    await page.press('3');
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const session = await sessionNow();
    assert.equal(session.user_id, DEMO_USERS.hygienist);
    assert.equal(session.held_anywhere.includes('chart.record'), true);
    assert.equal(session.held_anywhere.includes('chart.correct_own'), true);
    assert.equal(session.held_anywhere.includes('chart.correct_any'), false);
    await openChart(page, chartId);
    await expect(page.getByTestId('chart-patient')).toHaveText(PATIENT);
    await expect(page.getByTestId('odontogram')).toBeVisible();
    await page.press('p');
    await expect(page.getByTestId('perio-grid')).toBeVisible();
    await expect(page.getByTestId('perio-site-3-MB')).toHaveAttribute('data-depth', '4');
    await expect(page.getByTestId('perio-site-3-MB').locator('.depth')).toHaveText('4');
    const second = await enterLine('3 bm 5', 'Perio #3 B: depth 5 mm');
    assert.equal(second.status, 200);
    assert.equal(second.ok, true);
    assertPostedDepth(second, 'B', 5);
    const mesial = page.getByTestId('perio-site-3-MB');
    const buccal = page.getByTestId('perio-site-3-B');
    await expect(mesial).toHaveAttribute('data-depth', '4');
    await expect(mesial.locator('.depth')).toHaveText('4');
    await expect(mesial).toHaveAttribute('aria-label', 'Tooth 3 MB, 4 mm');
    await expect(buccal).toHaveAttribute('data-depth', '5');
    await expect(buccal.locator('.depth')).toHaveText('5');
    await expect(buccal).toHaveAttribute('aria-label', 'Tooth 3 B, 5 mm');
    const exam = await liveExam();
    const day = await today();
    assert.equal(exam.exam_on, day);
    assert.deepEqual(toothDepths(exam, 3), [
      ['B', 5],
      ['MB', 4],
    ]);
    const live = (await exams()).filter((row) => row.exam_on === day && row.status !== 'entered_in_error');
    assert.deepEqual(
      live.map((row) => row.id),
      [exam.id],
    );
    await signOutByKeys();
  });
});
