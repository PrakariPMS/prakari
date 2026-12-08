import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { MedicalHistoryPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, dropChartRecord, officeLocal, openChartAsClinician, openMarisolAsClinician, pageJson, requestJson, waitForCommands } from './chart.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, confirmWithY, marker } from './notes.ts';

const page = new Browser('prakari-medical-history', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const EMPTY_HISTORY_PATIENT = 'Priya Nandakumar';
const EMPTY_HISTORY_CARD = '[data-testid="appointment-card"][aria-label^="Priya Nandakumar"]';

async function liveHistory(): Promise<MedicalHistoryPayload> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/history`);
  assert.equal(response.ok, true);
  return response.body as MedicalHistoryPayload;
}

async function openHistoryMenu(letter: string): Promise<void> {
  await pressSequence(page, ['Control+k', 'r', 'h', letter]);
}

async function backToDayBook(): Promise<void> {
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
}

async function backToChart(): Promise<void> {
  await pressSequence(page, ['Control+k', 'p', 'c']);
  await expect(page.getByTestId('history-card')).toBeVisible();
}

test('recording, correcting and reviewing an allergy shows the alert on the chart header and the appointment card, keeps the old version with its reason and shows who reviewed and when', async () => {
  await openChartAsClinician(page, EMPTY_HISTORY_PATIENT);
  await page.startKeyboardOnly();
  const allergen = `Penicillin ${marker()}`;
  const corrected = `Amoxicillin ${marker()}`;
  const reason = `Charted wrong drug ${marker()}`;
  await expect(page.getByTestId('chart-alert')).toHaveCount(0);

  await openHistoryMenu('a');
  await answer(page, 'Allergen', allergen);
  await answer(page, 'Reaction', 'Hives');
  await confirmWithY(page, 'Record allergy', `Record allergy ${allergen} for Priya Nandakumar?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');
  await expect(page.getByTestId('chart-toast').locator('button')).toHaveCount(0);

  const recorded = (await liveHistory()).allergies.find((entry) => entry.name === allergen);
  assert.ok(recorded);
  assert.equal(recorded.detail, 'Hives');
  await expect(page.getByTestId('chart-alert')).toContainText(allergen);
  await expect(page.getByTestId('history-allergy-status')).toHaveCount(0);
  const entry = page.locator(`[data-testid="history-entry"][data-entry-id="${recorded.id}"]`);
  await expect(entry.getByTestId('history-entry-text')).toHaveText(`${allergen} · Hives`);
  await expect(entry.getByTestId('history-entry-meta')).toHaveCount(0);

  await backToDayBook();
  await expect(page.locator(`${EMPTY_HISTORY_CARD} [data-testid="medical-alert-glyph"]`)).toHaveAttribute('aria-label', 'Medical alert');

  await backToChart();
  await openHistoryMenu('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Entry to correct');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), allergen);
  await page.press('Enter');
  await answer(page, 'Reason', reason);
  await expect(page.getByTestId('menu-title')).toHaveText('Allergen');
  await expect(page.getByTestId('menu-filter')).toHaveValue(allergen);
  for (let index = 0; index < allergen.length; index += 1) await page.press('Backspace');
  await expect(page.getByTestId('menu-filter')).toHaveValue('');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), corrected);
  await page.press('Enter');
  await answer(page, 'Reaction', '');
  await confirmWithY(page, 'Save correction', `Save correction of allergy ${allergen} for Priya Nandakumar?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History corrected');

  const revised = (await liveHistory()).allergies.find((item) => item.id === recorded.id);
  assert.ok(revised);
  assert.equal(revised.name, corrected);
  assert.equal(revised.superseded.length, 1);
  assert.equal(revised.superseded[0].reason, reason);
  await expect(entry.getByTestId('history-entry-text')).toHaveText(`${corrected} · Hives`);
  await expect(entry.getByTestId('history-superseded')).toHaveText(
    `was: ${allergen} · Hives, superseded ${(await officeLocal(page, revised.superseded[0].superseded_at)).slice(0, 10)}, ${reason}`,
  );

  const cursor = await page.fetchCursor();
  await openHistoryMenu('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient confirmed');
  await expect(page.getByTestId('menu-row-y').locator('.label')).toHaveText('The patient confirmed the lists');
  await expect(page.getByTestId('menu-row-n').locator('.label')).toHaveText('Reviewed without the patient');
  await page.press('n');
  await confirmWithY(page, 'Reviewed', 'Mark the allergy, medication and risk flag lists reviewed for Priya Nandakumar?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History reviewed');
  const [post] = await waitForCommands(page, cursor, 1);
  const sent = requestJson<{ commands: Array<Record<string, unknown>> }>(post).commands[0];
  const visit = await pageJson(page, `/api/charts/${await chartIdOf(page)}/today-visit`);
  assert.equal(visit.ok, true);
  const appointmentId = (visit.body as { appointment_id: string }).appointment_id;
  assert.equal(sent?.command, 'review_history');
  assert.equal(sent?.patient_confirmed, false);
  assert.deepEqual(sent?.lists, ['allergy', 'medication', 'risk_flag']);
  assert.equal(sent?.appointment_id, appointmentId);
  const review = (await liveHistory()).last_review;
  assert.ok(review);
  assert.equal(review.patient_confirmed, false);
  assert.equal(review.at_visit, true);
  assert.deepEqual(review.lists, ['allergy', 'medication', 'risk_flag']);
  await expect(page.getByTestId('history-review')).toHaveText(
    `Reviewed by ${review.user_name} · ${await officeLocal(page, review.recorded_at)} · allergies, medications, risk flags · at the visit`,
  );
});

async function clearActiveAllergies(): Promise<void> {
  for (const allergy of (await liveHistory()).allergies.filter((item) => item.allowed_actions.includes('enter_in_error'))) {
    const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        commands: [{ command: 'history_entered_in_error', kind: 'allergy', id: allergy.id, reason: 'Test cleanup' }],
      },
    });
    assert.equal(response.ok, true);
  }
}

test('a medication is recorded with its dosage, an entry entered in error leaves the card, and no known allergies replaces the allergy status', async () => {
  await openMarisolAsClinician(page);
  await clearActiveAllergies();
  await page.reload();
  await expect(page.getByTestId('history-card')).toBeVisible();
  await page.startKeyboardOnly();
  const medication = `Warfarin ${marker()}`;

  await openHistoryMenu('m');
  await answer(page, 'Medication', medication);
  await answer(page, 'Dosage', '5 mg daily');
  await answer(page, 'Source', '');
  await confirmWithY(page, 'Record medication', `Record medication ${medication} for Marisol Vega?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');
  const recorded = (await liveHistory()).medications.find((entry) => entry.name === medication);
  assert.ok(recorded);
  assert.equal(recorded.detail, '5 mg daily');
  assert.equal(recorded.source, null);
  const entry = page.locator(`[data-testid="history-entry"][data-entry-id="${recorded.id}"]`);
  await expect(entry.getByTestId('history-entry-text')).toHaveText(`${medication} · 5 mg daily`);
  await expect(entry.getByTestId('history-entry-meta')).toHaveText(recorded.recorded_on);

  await openHistoryMenu('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Entry entered in error');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), medication);
  await page.press('Enter');
  await answer(page, 'Reason', 'Wrong patient');
  await confirmWithY(page, 'Entered in error', `Mark medication ${medication} entered in error for Marisol Vega?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History entry marked in error');
  await expect(entry).toHaveCount(0);
  const gone = (await liveHistory()).medications.find((item) => item.id === recorded.id);
  assert.equal(gone?.status, 'entered_in_error');

  await openHistoryMenu('n');
  await confirmWithY(page, 'No known allergies', 'Record no known allergies for Marisol Vega?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: No known allergies recorded');
  assert.equal((await liveHistory()).allergy_status, 'no_known_allergies');
  await expect(page.getByTestId('history-allergy-status')).toHaveText('No known allergies');
});

test('a refused history write shows the message the server sent and records nothing', async () => {
  await openMarisolAsClinician(page);
  const before = (await liveHistory()).last_review;
  const message = 'The history could not be reviewed right now.';
  await page.setFetchRules([
    {
      urlIncludes: '/commands',
      method: 'POST',
      respond: { status: 422, body: { error: 'history_refused', message } },
    },
  ]);
  await page.startKeyboardOnly();
  await openHistoryMenu('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient confirmed');
  await page.press('n');
  await confirmWithY(page, 'Reviewed', 'Mark the allergy, medication and risk flag lists reviewed for Marisol Vega?');
  await expect(page.getByTestId('chart-status')).toHaveText(message);
  await expect(page.getByTestId('chart-toast')).toHaveCount(0);
  assert.deepEqual((await liveHistory()).last_review, before);
});

test('a user without chart.record sees every history row dimmed and naming chart.record, and choosing one writes nothing', async () => {
  await dropChartRecord(page);
  await openMarisolAsClinician(page);
  const before = await liveHistory();
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+k', 'r', 'h']);
  for (const row of ['allergy', 'medication', 'no_known_allergies', 'reviewed', 'sign', 'vitals', 'risk_flag', 'premed_taken', 'ended', 'correct', 'entered_in_error']) {
    const listed = page.getByTestId(`menu-row-record.history.${row}`);
    await expect(listed).toHaveClass(/dimmed/);
    await expect(listed).toContainText('Needs clinical charting access');
  }
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('History');
  assert.deepEqual(await liveHistory(), before);
});

const VITALS_PATIENT = 'Theo Lindqvist';
const FLAGS_PATIENT = 'Leilani Kahale';
const TOP_NUMBER_REFUSAL = 'The top number should be higher than the bottom one.';
const NO_PREMED_REFUSAL = 'This chart has no active premedication flag.';

async function pickFlag(key: string, prompt: string, detail: string): Promise<void> {
  await openHistoryMenu('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Risk flag');
  await page.press(key);
  await answer(page, prompt, detail);
}

async function chooseEntry(prompt: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(prompt);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

test('vitals are recorded with the pulse optional, and a diastolic that is not below the systolic shows the server sentence and records nothing', async () => {
  await openChartAsClinician(page, VITALS_PATIENT);
  await page.startKeyboardOnly();
  const before = (await liveHistory()).vitals.length;

  await openHistoryMenu('v');
  await answer(page, 'Blood pressure', '132/84');
  await answer(page, 'Pulse', '');
  await confirmWithY(page, 'Record vitals', `Record blood pressure 132/84 for ${VITALS_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');
  const bare = (await liveHistory()).vitals.find((entry) => entry.name === '132/84');
  assert.ok(bare);
  assert.equal(bare.detail, null);

  await openHistoryMenu('v');
  await answer(page, 'Blood pressure', '118/76');
  await answer(page, 'Pulse', '72');
  await confirmWithY(page, 'Record vitals', `Record blood pressure 118/76 for ${VITALS_PATIENT}?`);
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  const withPulse = (await liveHistory()).vitals.find((entry) => entry.name === '118/76');
  assert.ok(withPulse);
  assert.equal(withPulse.detail, '72');
  assert.equal((await liveHistory()).vitals.length, before + 2);

  await openHistoryMenu('v');
  await answer(page, 'Blood pressure', '90/90');
  await answer(page, 'Pulse', '');
  await confirmWithY(page, 'Record vitals', `Record blood pressure 90/90 for ${VITALS_PATIENT}?`);
  await expect(page.getByTestId('chart-status')).toHaveText(TOP_NUMBER_REFUSAL);
  assert.equal((await liveHistory()).vitals.length, before + 2);
});

test('each risk flag asks its own detail prompt and is recorded with that detail, and a second active flag of one type shows the server sentence', async () => {
  await openChartAsClinician(page, FLAGS_PATIENT);
  await page.startKeyboardOnly();
  const regimen = `amoxicillin 2 g ${marker()}`;
  const drug = `warfarin ${marker()}`;
  const joint = `L knee ${marker()}`;
  const wanted = [
    { key: '1', prompt: 'Class', typed: 'iii', flag: 'asa', stored: 'III', label: 'ASA class' },
    { key: '3', prompt: 'Regimen', typed: regimen, flag: 'premedication', stored: regimen, label: 'premedication' },
    { key: '4', prompt: 'Drug', typed: drug, flag: 'anticoagulant', stored: drug, label: 'anticoagulant' },
    { key: '7', prompt: 'Joint and year', typed: joint, flag: 'prosthetic_joint', stored: joint, label: 'prosthetic joint' },
  ];
  for (const item of wanted) {
    await pickFlag(item.key, item.prompt, item.typed);
    await confirmWithY(page, 'Record risk flag', `Record ${item.label} for ${FLAGS_PATIENT}?`);
    await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');
    const stored = (await liveHistory()).risk_flags.find((entry) => entry.name === item.flag && entry.status === 'active');
    assert.ok(stored, item.flag);
    assert.equal(stored.detail, item.stored);
  }

  await pickFlag('3', 'Regimen', 'penicillin');
  await confirmWithY(page, 'Record risk flag', `Record premedication for ${FLAGS_PATIENT}?`);
  await expect(page.getByTestId('chart-status')).toHaveText('This chart already has that risk flag. Revise it or end it first.');
});

test('premed taken names the active regimen and records it, an ended flag leaves the list, and without an active premed flag the server sentence shows', async () => {
  await openChartAsClinician(page, FLAGS_PATIENT);
  await page.startKeyboardOnly();
  const active = (await liveHistory()).risk_flags.find((entry) => entry.name === 'premedication' && entry.status === 'active');
  assert.ok(active, 'the premedication flag recorded by the previous test');
  assert.equal((await liveHistory()).premed_taken_today, null);

  await openHistoryMenu('t');
  await confirmWithY(page, 'Premed taken', `Record premedication (${active.detail}) taken for ${FLAGS_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Premed taken');
  assert.ok((await liveHistory()).premed_taken_today);

  await openHistoryMenu('e');
  await chooseEntry('Entry that has ended', active.detail ?? '');
  await answer(page, 'Reason', 'Course finished');
  await confirmWithY(page, 'End entry', `End risk flag Premedication for ${FLAGS_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History entry ended');
  const ended = (await liveHistory()).risk_flags.find((entry) => entry.id === active.id);
  assert.equal(ended?.status, 'inactive');
  assert.deepEqual(ended?.allowed_actions, ['enter_in_error']);

  await openHistoryMenu('t');
  await confirmWithY(page, 'Premed taken', `Record premedication taken for ${FLAGS_PATIENT}?`);
  await expect(page.getByTestId('chart-status')).toHaveText(NO_PREMED_REFUSAL);
});

test('a risk flag is corrected with a reason that keeps the earlier version and is then entered in error', async () => {
  await openChartAsClinician(page, VITALS_PATIENT);
  await page.startKeyboardOnly();
  const first = `alendronate ${marker()}`;
  const second = `risedronate ${marker()}`;

  await pickFlag('5', 'Drug', first);
  await confirmWithY(page, 'Record risk flag', `Record bisphosphonate for ${VITALS_PATIENT}?`);
  const recorded = (await liveHistory()).risk_flags.find((entry) => entry.name === 'bisphosphonate' && entry.status === 'active');
  assert.ok(recorded);
  assert.equal(recorded.detail, first);

  await openHistoryMenu('c');
  await chooseEntry('Entry to correct', first);
  await answer(page, 'Reason', 'Wrong drug');
  await expect(page.getByTestId('menu-title')).toHaveText('Drug');
  await expect(page.getByTestId('menu-filter')).toHaveValue(first);
  for (let index = 0; index < first.length; index += 1) await page.press('Backspace');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), second);
  await page.press('Enter');
  await confirmWithY(page, 'Save correction', `Save correction of risk flag Bisphosphonate for ${VITALS_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History corrected');
  const revised = (await liveHistory()).risk_flags.find((entry) => entry.id === recorded.id);
  assert.equal(revised?.detail, second);
  assert.equal(revised?.name, 'bisphosphonate');
  assert.equal(revised?.superseded[0]?.reason, 'Wrong drug');

  await openHistoryMenu('x');
  await chooseEntry('Entry entered in error', second);
  await answer(page, 'Reason', 'Wrong patient');
  await confirmWithY(page, 'Entered in error', `Mark risk flag Bisphosphonate entered in error for ${VITALS_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History entry marked in error');
  assert.equal((await liveHistory()).risk_flags.find((entry) => entry.id === recorded.id)?.status, 'entered_in_error');
});

test("a review at today's visit with the patient's confirmation shows both on the History card, and a review without the patient on a chart with no visit today shows neither", async () => {
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  const visit = await pageJson(page, `/api/charts/${await chartIdOf(page)}/today-visit`);
  assert.equal(visit.ok, true);
  const appointmentId = (visit.body as { appointment_id: string }).appointment_id;
  assert.equal(typeof appointmentId, 'string');
  const cursor = await page.fetchCursor();
  await openHistoryMenu('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient confirmed');
  await page.press('y');
  await confirmWithY(
    page,
    'Reviewed',
    'Mark the allergy, medication and risk flag lists reviewed and confirmed by the patient for Marisol Vega?',
  );
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History reviewed');
  const [post] = await waitForCommands(page, cursor, 1);
  const sent = requestJson<{ commands: Array<Record<string, unknown>> }>(post).commands[0];
  assert.equal(sent?.command, 'review_history');
  assert.equal(sent?.patient_confirmed, true);
  assert.deepEqual(sent?.lists, ['allergy', 'medication', 'risk_flag']);
  assert.equal(sent?.appointment_id, appointmentId);
  const review = (await liveHistory()).last_review;
  assert.ok(review);
  assert.equal(review.patient_confirmed, true);
  assert.equal(review.at_visit, true);
  await expect(page.getByTestId('history-review')).toHaveText(
    `Reviewed by ${review.user_name} · ${await officeLocal(page, review.recorded_at)} · allergies, medications, risk flags · confirmed by the patient · at the visit`,
  );

  await openChartAsClinician(page, 'Wren Ashdown');
  await page.startKeyboardOnly();
  const none = await pageJson(page, `/api/charts/${await chartIdOf(page)}/today-visit`);
  assert.equal(none.ok, true);
  assert.equal(none.body, null);
  const wrenCursor = await page.fetchCursor();
  await openHistoryMenu('r');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient confirmed');
  await page.press('n');
  await confirmWithY(page, 'Reviewed', 'Mark the allergy, medication and risk flag lists reviewed for Wren Ashdown?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History reviewed');
  const [wrenPost] = await waitForCommands(page, wrenCursor, 1);
  const wrenSent = requestJson<{ commands: Array<Record<string, unknown>> }>(wrenPost).commands[0];
  assert.equal(wrenSent?.command, 'review_history');
  assert.equal(wrenSent?.patient_confirmed, false);
  assert.deepEqual(wrenSent?.lists, ['allergy', 'medication', 'risk_flag']);
  assert.equal(Object.hasOwn(wrenSent ?? {}, 'appointment_id'), false);
  const wrenReview = (await liveHistory()).last_review;
  assert.ok(wrenReview);
  assert.equal(wrenReview.patient_confirmed, false);
  assert.equal(wrenReview.at_visit, false);
  await expect(page.getByTestId('history-review')).toHaveText(
    `Reviewed by ${wrenReview.user_name} · ${await officeLocal(page, wrenReview.recorded_at)} · allergies, medications, risk flags`,
  );
});

test('reconciling medications at a visit adds two new medications with date and source, revises a source, and documents patient confirmation on the visit', async () => {
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  const chartId = await chartIdOf(page);
  const addedIds: string[] = [];
  try {
    const visit = await pageJson(page, `/api/charts/${chartId}/today-visit`);
    assert.equal(visit.ok, true);
    const appointmentId = (visit.body as { appointment_id: string }).appointment_id;
    assert.equal(typeof appointmentId, 'string');

    const tag = marker();
    const firstMed = `Metformin ${tag}`;
    const secondMed = `Atorvastatin ${tag}`;

    const firstCursor = await page.fetchCursor();
    await openHistoryMenu('m');
    await answer(page, 'Medication', firstMed);
    await answer(page, 'Dosage', '500 mg twice daily');
    await answer(page, 'Source', 'Patient');
    await confirmWithY(page, 'Record medication', `Record medication ${firstMed} for Marisol Vega?`);
    const [firstPost] = await waitForCommands(page, firstCursor, 1);
    assert.deepEqual(requestJson<{ commands: Array<Record<string, unknown>> }>(firstPost).commands[0], {
      command: 'record_history',
      kind: 'medication',
      name: firstMed,
      detail: '500 mg twice daily',
      source: 'Patient',
    });
    const firstRecord = (await liveHistory()).medications.find((item) => item.name === firstMed);
    assert.ok(firstRecord);
    addedIds.push(firstRecord.id);
    assert.equal(firstRecord.detail, '500 mg twice daily');
    assert.equal(firstRecord.source, 'Patient');
    assert.equal(firstRecord.recorded_on, (await officeLocal(page, firstRecord.recorded_at)).slice(0, 10));

    const secondCursor = await page.fetchCursor();
    await openHistoryMenu('m');
    await answer(page, 'Medication', secondMed);
    await answer(page, 'Dosage', '20 mg nightly');
    await answer(page, 'Source', 'Pharmacy');
    await confirmWithY(page, 'Record medication', `Record medication ${secondMed} for Marisol Vega?`);
    const [secondPost] = await waitForCommands(page, secondCursor, 1);
    assert.deepEqual(requestJson<{ commands: Array<Record<string, unknown>> }>(secondPost).commands[0], {
      command: 'record_history',
      kind: 'medication',
      name: secondMed,
      detail: '20 mg nightly',
      source: 'Pharmacy',
    });
    const secondRecord = (await liveHistory()).medications.find((item) => item.name === secondMed);
    assert.ok(secondRecord);
    addedIds.push(secondRecord.id);
    assert.equal(secondRecord.detail, '20 mg nightly');
    assert.equal(secondRecord.source, 'Pharmacy');
    assert.equal(secondRecord.recorded_on, (await officeLocal(page, secondRecord.recorded_at)).slice(0, 10));

    const firstRow = page.locator(`[data-testid="history-entry"][data-entry-id="${firstRecord.id}"]`);
    const secondRow = page.locator(`[data-testid="history-entry"][data-entry-id="${secondRecord.id}"]`);
    await expect(firstRow.getByTestId('history-entry-text')).toHaveText(`${firstMed} · 500 mg twice daily`);
    await expect(firstRow.getByTestId('history-entry-meta')).toHaveText(`${firstRecord.recorded_on} · Patient`);
    await expect(secondRow.getByTestId('history-entry-text')).toHaveText(`${secondMed} · 20 mg nightly`);
    await expect(secondRow.getByTestId('history-entry-meta')).toHaveText(`${secondRecord.recorded_on} · Pharmacy`);

    const reviseCursor = await page.fetchCursor();
    await openHistoryMenu('c');
    await chooseEntry('Entry to correct', secondMed);
    await answer(page, 'Reason', 'Confirmed with primary care');
    await expect(page.getByTestId('menu-title')).toHaveText('Medication');
    await expect(page.getByTestId('menu-filter')).toHaveValue(secondMed);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Dosage');
    await expect(page.getByTestId('menu-filter')).toHaveValue('20 mg nightly');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Source');
    await expect(page.getByTestId('menu-filter')).toHaveValue('Pharmacy');
    for (let index = 0; index < 'Pharmacy'.length; index += 1) await page.press('Backspace');
    await expect(page.getByTestId('menu-filter')).toHaveValue('');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Primary care');
    await page.press('Enter');
    await confirmWithY(page, 'Save correction', `Save correction of medication ${secondMed} for Marisol Vega?`);
    await waitForCommands(page, reviseCursor, 1);

    const revised = (await liveHistory()).medications.find((item) => item.id === secondRecord.id);
    assert.ok(revised);
    assert.equal(revised.source, 'Primary care');
    assert.equal(revised.superseded.length, 1);
    assert.equal(revised.superseded[0].source, 'Pharmacy');
    await expect(secondRow.getByTestId('history-entry-meta')).toHaveText(`${secondRecord.recorded_on} · Primary care`);
    await expect(secondRow.getByTestId('history-superseded')).toHaveText(
      `was: ${secondMed} · 20 mg nightly · Pharmacy, superseded ${(await officeLocal(page, revised.superseded[0].superseded_at)).slice(0, 10)}, Confirmed with primary care`,
    );

    const reviewCursor = await page.fetchCursor();
    await openHistoryMenu('r');
    await expect(page.getByTestId('menu-title')).toHaveText('Patient confirmed');
    await page.press('y');
    await confirmWithY(
      page,
      'Reviewed',
      'Mark the allergy, medication and risk flag lists reviewed and confirmed by the patient for Marisol Vega?',
    );
    const [reviewPost] = await waitForCommands(page, reviewCursor, 1);
    assert.deepEqual(requestJson<{ commands: Array<Record<string, unknown>> }>(reviewPost).commands[0], {
      command: 'review_history',
      lists: ['allergy', 'medication', 'risk_flag'],
      patient_confirmed: true,
      appointment_id: appointmentId,
    });
    const review = (await liveHistory()).last_review;
    assert.ok(review);
    assert.equal(review.patient_confirmed, true);
    assert.equal(review.at_visit, true);
    await expect(page.getByTestId('history-review')).toHaveText(
      `Reviewed by ${review.user_name} · ${await officeLocal(page, review.recorded_at)} · allergies, medications, risk flags · confirmed by the patient · at the visit`,
    );
    await expect(firstRow.getByTestId('history-entry-text')).toHaveText(`${firstMed} · 500 mg twice daily`);
    await expect(firstRow.getByTestId('history-entry-meta')).toHaveText(`${firstRecord.recorded_on} · Patient`);
    await expect(secondRow.getByTestId('history-entry-text')).toHaveText(`${secondMed} · 20 mg nightly`);
    await expect(secondRow.getByTestId('history-entry-meta')).toHaveText(`${secondRecord.recorded_on} · Primary care`);
    const lisinopril = (await liveHistory()).medications.find(
      (item) => item.name === 'Lisinopril' && item.detail === '10 mg daily' && item.status === 'active',
    );
    assert.ok(lisinopril);
    assert.equal(lisinopril.source, null);
    const seeded = page.locator(`[data-testid="history-entry"][data-entry-id="${lisinopril.id}"]`);
    await expect(seeded.getByTestId('history-entry-text')).toHaveText('Lisinopril · 10 mg daily');
    await expect(seeded.getByTestId('history-entry-meta')).toHaveText(lisinopril.recorded_on);
  } finally {
    for (const id of addedIds) {
      const response = await pageJson(page, `/api/charts/${chartId}/commands`, {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          commands: [{ command: 'history_entered_in_error', kind: 'medication', id, reason: 'Test cleanup' }],
        },
      });
      assert.equal(response.ok, true);
    }
  }
});
