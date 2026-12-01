import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  MedicalHistoryPayload,
  PerioExamPayload,
  ProcedureCodeCatalogPayload,
  StagingEvidencePayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertNoCommandPosts,
  chartIdNamed,
  DENTIST_ID,
  delay,
  dropChartRecord,
  firstOfficeId,
  officeLocal,
  openChartAsClinician,
  pageJson,
  requestJson,
  signInClinician,
  waitForCommand,
} from './chart.ts';
import { pressSequence, runKeyboardTest } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-perio-evidence', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const PATIENT = 'Owen Mbeki';
const FOOTER = 'This panel lists evidence. It does not suggest a stage or grade.';
const BONE_LOSS_SENTENCE = 'Bone loss is a whole percentage from 0 to 100.';
const LOST_TEETH = { periodontal: 5, extracted: 12, congenital: 1 };

let chartId = '';
const cleanups: Array<() => Promise<void>> = [];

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

async function evidence(): Promise<StagingEvidencePayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio/staging-evidence`);
  assert.equal(response.ok, true);
  assert.ok(response.body);
  return response.body as StagingEvidencePayload;
}

async function liveExam(): Promise<PerioExamPayload> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  assert.equal(response.ok, true);
  assert.ok(response.body);
  return response.body as PerioExamPayload;
}

async function recordDeepPocket(): Promise<void> {
  await postCommand({
    command: 'record_perio_readings',
    input: {
      chart_id: chartId,
      exam_on: await today(),
      entries: [
        { teeth: { first: 3, last: 3 }, sites: ['MB'], depth_mm: 5, recession_mm: 2, bleeding: true },
        { teeth: { first: 14, last: 14 }, sites: ['L'], depth_mm: 9, bleeding: null },
      ],
    },
  });
}

async function recordMissing(tooth: number, reason: string | null): Promise<string> {
  await postCommand({
    command: 'record_finding',
    input: {
      chart_id: chartId,
      finding_type: 'missing',
      observed_on: await today(),
      target: { numbering_system: 'universal', tooth: String(tooth), surfaces: null, region_kind: null, region: null },
      material: null,
      alloy: null,
      label: null,
      missing_reason: reason,
    },
  });
  const found = (await evidence()).tooth_loss;
  const lost = [...found.periodontal, ...found.cause_not_recorded, ...found.not_counted].find((entry) => entry.tooth === tooth);
  assert.ok(lost?.finding_id);
  cleanups.push(async () => {
    await postCommand({ command: 'enter_in_error', stream: { finding: lost.finding_id }, reason: 'test cleanup' });
  });
  return lost.finding_id;
}

async function markInError(): Promise<void> {
  const exam = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/perio`);
  const current = exam.body as PerioExamPayload | null;
  if (current === null || current.status === 'entered_in_error') return;
  await postCommand({ command: 'enter_in_error', stream: { perio_exam: current.id }, reason: 'test cleanup' });
}

async function endRiskFlags(): Promise<void> {
  const response = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/history`);
  const history = response.body as MedicalHistoryPayload;
  for (const flag of history.risk_flags.filter((entry) => entry.status === 'active')) {
    await postCommand({ command: 'history_inactivated', kind: 'risk_flag', id: flag.id, reason: 'test cleanup' });
  }
}

async function prepare(): Promise<void> {
  await signInClinician(page);
  chartId = await chartIdNamed(page, PATIENT);
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () =>
    runKeyboardTest(page, name, run, () => [
      async () => {
        while (cleanups.length > 0) await cleanups.pop()?.();
      },
      endRiskFlags,
      markInError,
    ]),
  );
}

async function openPanel(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'v', 'g']);
  await expect(page.getByTestId('menu-title')).toHaveText(`Staging evidence · ${PATIENT} · ${await examDay()} exam`);
}

async function examDay(): Promise<string> {
  const exam = await liveExam();
  const now = await today();
  const text = new Date(`${exam.exam_on}T12:00:00Z`).toLocaleDateString('en-US', { month: 'short', day: 'numeric', year: 'numeric', timeZone: 'UTC' });
  return exam.exam_on.slice(0, 4) === now.slice(0, 4) ? text.slice(0, text.lastIndexOf(',')) : text;
}

async function eventually<T>(read: () => Promise<T>, expected: T): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  let last = await read();
  while (JSON.stringify(last) !== JSON.stringify(expected) && Date.now() < deadline) {
    await delay(50);
    last = await read();
  }
  assert.deepEqual(last, expected);
}

async function rowText(id: string): Promise<string> {
  return (await page.getByTestId(`menu-row-${id}`).evaluate((element) => element.querySelector('.label')?.textContent?.trim() ?? '')) as string;
}

test('the panel states each input the server holds, names the missing ones as not recorded and suggests no stage', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  const baseline = (await evidence()).tooth_loss;
  assert.deepEqual([baseline.periodontal.length, baseline.cause_not_recorded.length, baseline.not_counted.length], [0, 0, 0]);
  assert.equal(await rowText('attachment'), 'Attachment · worst CAL 7 mm at #3 MB');
  assert.equal(await rowText('bone_loss'), 'Bone loss · not recorded');
  assert.equal(await rowText('tooth_loss'), 'Tooth loss · perio: 0');
  assert.equal(await rowText('tobacco'), 'Tobacco · not recorded');
  assert.equal(await rowText('diabetes'), 'Diabetes · not recorded');
  assert.equal(await rowText('stage'), 'Stage · not recorded');
  await expect(page.getByTestId('menu-row-footer')).toContainText(FOOTER);
  await expect(page.getByTestId('menu-row-footer')).toHaveClass(/dimmed/);
  const cursor = await page.fetchCursor();
  await page.press('a');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await assertNoCommandPosts(page, cursor);
});

test('a lone deep pocket and heavy bleeding leave the stage unrecorded until a person enters it', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  assert.equal(await rowText('stage'), 'Stage · not recorded');
  const read = await evidence();
  assert.deepEqual([read.stage, read.grade], [null, null]);
  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'r', 'g']);
  await page.press('3');
  await page.press('b');
  await confirmWithY(page, 'Stage and grade', `Stage III grade B periodontitis on ${PATIENT}'s ${await examDay()} exam?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Staged ${PATIENT}: stage III grade B`);
  await openPanel();
  assert.equal(await rowText('stage'), `Stage · III B, ${await examDay()}`);
});

test('bone loss is typed on the panel, replaces the earlier value and shows in the perio heading', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  await page.press('b');
  await answer(page, 'Bone loss percent', '41');
  await expect(page.getByTestId('chart-toast')).toContainText(`Recorded bone loss 41% for ${PATIENT}`);
  assert.equal((await evidence()).bone_loss_pct, 41);
  await openPanel();
  await expect(page.getByTestId('menu-row-bone_loss')).toContainText('Bone loss · 41%');
  assert.equal(await rowText('bone_loss'), 'Bone loss · 41%');
  await page.press('b');
  await answer(page, 'Bone loss percent', '0');
  await eventually(async () => (await evidence()).bone_loss_pct, 0);
  await page.press('Escape');
  await page.press('p');
  await expect(page.getByTestId('perio-exam-date')).toContainText('bone loss 0%');
});

test('a bone loss over a hundred is refused with the server sentence and a word is refused on the screen with the same one', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  await page.press('b');
  await answer(page, 'Bone loss percent', '140');
  await expect(page.getByTestId('chart-status')).toHaveText(BONE_LOSS_SENTENCE);
  assert.equal((await evidence()).bone_loss_pct, null);
  const cursor = await page.fetchCursor();
  await openPanel();
  await page.press('b');
  await answer(page, 'Bone loss percent', 'a lot');
  await expect(page.getByTestId('chart-status')).toHaveText(BONE_LOSS_SENTENCE);
  await assertNoCommandPosts(page, cursor);
});

test('an extraction without a cause is listed as cause not recorded and counts as periodontal only after its cause is set', async () => {
  await prepare();
  await recordDeepPocket();
  await recordMissing(LOST_TEETH.periodontal, 'periodontal');
  await recordMissing(LOST_TEETH.extracted, 'extracted');
  await recordMissing(LOST_TEETH.congenital, 'congenital');
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  assert.equal(
    await rowText('tooth_loss'),
    'Tooth loss · perio: 1 (#5) · cause not recorded: #12 · not counted: #1 congenital',
  );
  await page.press('l');
  await expect(page.getByTestId('menu-title')).toHaveText('Lost tooth');
  await answer(page, 'Lost tooth', '#12');
  await expect(page.getByTestId('menu-title')).toHaveText('Cause of loss');
  await page.press('p');
  await answer(page, 'Reason', 'bone loss on the radiograph');
  await confirmWithY(page, 'Cause of loss', `Set the cause of #12 to periodontal for ${PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Set the cause of #12 to periodontal for ${PATIENT}`);
  const read = (await evidence()).tooth_loss;
  assert.deepEqual(read.periodontal.map((lost) => lost.tooth), [5, 12]);
  assert.deepEqual(read.cause_not_recorded, []);
  await openPanel();
  assert.equal(await rowText('tooth_loss'), 'Tooth loss · perio: 2 (#5, #12) · not counted: #1 congenital');
});

test('the tobacco row records the flag through the risk flag flow and the panel then reads it', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  await page.press('t');
  await answer(page, 'Tobacco use', 'never');
  await confirmWithY(page, 'Record risk flag', `Record tobacco for ${PATIENT}?`);
  await eventually(async () => (await evidence()).tobacco, 'never');
  await openPanel();
  assert.equal(await rowText('tobacco'), 'Tobacco · never');
  assert.equal(await rowText('diabetes'), 'Diabetes · not recorded');
});

test('without chart.record the bone loss, tobacco, diabetes and stage rows are dimmed naming it, the others stay open and nothing posts', async () => {
  await prepare();
  await recordDeepPocket();
  await dropChartRecord(page);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  for (const id of ['bone_loss', 'tobacco', 'diabetes', 'stage']) {
    await expect(page.getByTestId(`menu-row-${id}`)).toHaveClass(/dimmed/);
    await expect(page.getByTestId(`menu-reason-${id}`)).toHaveText('Needs chart.record');
  }
  for (const id of ['attachment', 'tooth_loss']) {
    await expect(page.getByTestId(`menu-row-${id}`)).not.toHaveClass(/dimmed/);
  }
  const cursor = await page.fetchCursor();
  await page.press('b');
  await expect(page.getByTestId('menu-title')).toHaveText(/Staging evidence/);
  await assertNoCommandPosts(page, cursor);
});

test('v g is disabled with the no-exam sentence on both tabs when the chart has no perio exam', async () => {
  await prepare();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  for (const tab of ['chart', 'perio']) {
    if (tab === 'perio') {
      await page.press('p');
      await expect(page.getByTestId('perio-grid')).toBeVisible();
    }
    await pressSequence(page, ['Control+Space', 'v']);
    await expect(page.getByTestId('menu-row-view.staging_evidence')).toContainText('No perio exam.');
    await page.press('g');
    await expect(page.getByTestId('menu-title')).toHaveText('View');
    await page.press('Escape');
    await page.press('Escape');
  }
  await assertNoCommandPosts(page, cursor);
});

test('v g opens the same panel from the perio tab', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await page.press('p');
  await expect(page.getByTestId('perio-grid')).toBeVisible();
  await openPanel();
  assert.equal(await rowText('attachment'), 'Attachment · worst CAL 7 mm at #3 MB');
});

async function recordExtraction(tooth: number): Promise<string> {
  const catalog = await pageJson(page, `/api/charts/${encodeURIComponent(chartId)}/procedure-codes`);
  assert.equal(catalog.ok, true);
  const code = (catalog.body as ProcedureCodeCatalogPayload).codes.find((entry) => entry.chart_effect === 'extraction');
  assert.ok(code, 'no extraction code in the demo');
  await postCommand({
    command: 'complete_procedure',
    input: {
      chart_id: chartId,
      procedure_code_id: code.id,
      service_date: await today(),
      provider_id: DENTIST_ID,
      office_id: await firstOfficeId(page),
      target: { numbering_system: 'universal', tooth: String(tooth), surfaces: null, region_kind: null, region: null },
      plan_item_id: null,
      material: null,
      alloy: null,
    },
  });
  const found = (await evidence()).tooth_loss;
  const lost = [...found.periodontal, ...found.cause_not_recorded, ...found.not_counted].find((entry) => entry.tooth === tooth);
  assert.ok(lost?.procedure_id);
  assert.equal(lost.finding_id, null);
  cleanups.push(async () => {
    await postCommand({ command: 'enter_in_error', stream: { procedure: lost.procedure_id }, reason: 'test cleanup' });
  });
  return lost.procedure_id;
}

async function pickLostTooth(tooth: number): Promise<void> {
  await page.press('l');
  await expect(page.getByTestId('menu-title')).toHaveText('Lost tooth');
  await answer(page, 'Lost tooth', `#${tooth}`);
  await expect(page.getByTestId('menu-title')).toHaveText('Cause of loss');
}

test('an extraction procedure is offered in the tooth loss flow and counts as periodontal once its cause is set, without a reload', async () => {
  await prepare();
  await recordDeepPocket();
  const procedureId = await recordExtraction(19);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  assert.equal(await rowText('tooth_loss'), 'Tooth loss · perio: 0 · cause not recorded: #19');
  await pickLostTooth(19);
  for (const id of ['periodontal', 'caries', 'trauma', 'unknown', 'other']) {
    await expect(page.getByTestId(`menu-row-${id}`)).toBeVisible();
  }
  for (const id of ['extracted', 'congenital', 'exfoliated']) {
    await expect(page.getByTestId(`menu-row-${id}`)).toHaveCount(0);
  }
  const cursor = await page.fetchCursor();
  await page.press('p');
  await answer(page, 'Reason', 'extracted for periodontal disease');
  await confirmWithY(page, 'Cause of loss', `Set the cause of #19 to periodontal for ${PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Set the cause of #19 to periodontal for ${PATIENT}`);
  const posted = await waitForCommand(page, cursor, (entry) => entry.ok);
  assert.deepEqual(requestJson<{ commands: unknown[] }>(posted).commands, [
    {
      command: 'revise_missing_reason',
      procedure_id: procedureId,
      missing_reason: 'periodontal',
      reason: 'extracted for periodontal disease',
    },
  ]);
  const read = (await evidence()).tooth_loss;
  assert.deepEqual(
    read.periodontal.map((lost) => [lost.tooth, lost.reason, lost.finding_id, lost.procedure_id]),
    [[19, 'periodontal', null, procedureId]],
  );
  assert.deepEqual(read.cause_not_recorded, []);
  await openPanel();
  assert.equal(await rowText('tooth_loss'), 'Tooth loss · perio: 1 (#19)');
});

test('an extraction given the cause other moves to not counted and never to periodontal', async () => {
  await prepare();
  await recordDeepPocket();
  const procedureId = await recordExtraction(32);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  await pickLostTooth(32);
  const cursor = await page.fetchCursor();
  await page.press('o');
  await answer(page, 'Reason', 'orthodontic extraction');
  await confirmWithY(page, 'Cause of loss', `Set the cause of #32 to other for ${PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Set the cause of #32 to other for ${PATIENT}`);
  const posted = await waitForCommand(page, cursor, (entry) => entry.ok);
  assert.deepEqual(requestJson<{ commands: unknown[] }>(posted).commands, [
    {
      command: 'revise_missing_reason',
      procedure_id: procedureId,
      missing_reason: 'other',
      reason: 'orthodontic extraction',
    },
  ]);
  const read = (await evidence()).tooth_loss;
  assert.deepEqual([read.periodontal, read.cause_not_recorded], [[], []]);
  assert.deepEqual(
    read.not_counted.map((lost) => [lost.tooth, lost.reason, lost.procedure_id]),
    [[32, 'other', procedureId]],
  );
  await openPanel();
  assert.equal(await rowText('tooth_loss'), 'Tooth loss · perio: 0 · not counted: #32 other');
});

test('the tooth loss row says no tooth has a cause to revise when no tooth can be offered', async () => {
  await prepare();
  await recordDeepPocket();
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await openPanel();
  const cursor = await page.fetchCursor();
  await page.press('l');
  await expect(page.getByTestId('chart-status')).toHaveText('No missing tooth has a cause to revise.');
  await assertNoCommandPosts(page, cursor);
});
