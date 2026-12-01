import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach } from 'node:test';

import type {
  ChartNotePayload,
  InsurancePlanPayload,
  MedicalHistoryPayload,
  PatientClaimsPayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { shiftDate, todayIn } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  DENTIST_ID,
  chartIdOf,
  officeLocal,
  openChartAsClinician,
  openDayBook,
  pageJson,
} from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  pressSequence,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';
import { answer, confirmWithY, marker } from './notes.ts';

const page = new Browser('prakari-clinical-records', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const EMPTY_HISTORY_PATIENT = 'Priya Nandakumar';
const EMPTY_HISTORY_CARD = '[data-testid="appointment-card"][aria-label^="Priya Nandakumar"]';
const PDF_BYTES = Buffer.from('%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n');
const PNG_BYTES = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

let fileSerial = 0;

function shareDirectory(): string {
  const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
  assert.ok(directory, 'the runner gives each worker a demo share directory');
  return directory;
}

function placeShareFile(chartId: string, name: string, bytes: Buffer): string {
  mkdirSync(join(shareDirectory(), chartId), { recursive: true });
  writeFileSync(join(shareDirectory(), chartId, name), bytes);
  return name;
}

function removeShareFiles(chartId: string, names: readonly string[]): void {
  for (const name of names) {
    rmSync(join(shareDirectory(), chartId, name), { force: true });
  }
}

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

test('W12-08: updating medical history with penicillin allergy and blood thinner alerts chart, prescription screen and appointment, retains superseded date, and records patient acknowledgment', async () => {
  await openChartAsClinician(page, EMPTY_HISTORY_PATIENT);
  await page.startKeyboardOnly();
  const tag = marker();
  const initialMed = `Aspirin ${tag}`;
  const bloodThinner = `Warfarin ${tag}`;
  const reviseReason = `Adjusted for new blood thinner ${tag}`;
  const ackNote = `Patient signed allergy and blood thinner update ${tag}`;

  await openHistoryMenu('m');
  await answer(page, 'Medication', initialMed);
  await answer(page, 'Dosage', '81 mg daily');
  await answer(page, 'Source', 'Patient');
  await confirmWithY(page, 'Record medication', `Record medication ${initialMed} for ${EMPTY_HISTORY_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');

  await openHistoryMenu('a');
  await answer(page, 'Allergen', 'Penicillin');
  await answer(page, 'Reaction', 'Hives');
  await confirmWithY(page, 'Record allergy', `Record allergy Penicillin for ${EMPTY_HISTORY_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');

  await openHistoryMenu('m');
  await answer(page, 'Medication', bloodThinner);
  await answer(page, 'Dosage', '5 mg daily');
  await answer(page, 'Source', 'Patient');
  await confirmWithY(page, 'Record medication', `Record medication ${bloodThinner} for ${EMPTY_HISTORY_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');

  await openHistoryMenu('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Entry to correct');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), initialMed);
  await page.press('Enter');
  await answer(page, 'Reason', reviseReason);
  await expect(page.getByTestId('menu-title')).toHaveText('Medication');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Dosage');
  for (let index = 0; index < '81 mg daily'.length; index += 1) await page.press('Backspace');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '81 mg every other day');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Source');
  await page.press('Enter');
  await confirmWithY(page, 'Save correction', `Save correction of medication ${initialMed} for ${EMPTY_HISTORY_PATIENT}?`);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History corrected');

  const afterRevise = await liveHistory();
  const revisedMed = afterRevise.medications.find((item) => item.name === initialMed);
  assert.ok(revisedMed);
  assert.equal(revisedMed.superseded.length, 1);
  const supersededDay = (await officeLocal(page, revisedMed.superseded[0].superseded_at)).slice(0, 10);
  const revisedRow = page.locator(`[data-testid="history-entry"][data-entry-id="${revisedMed.id}"]`);
  await expect(revisedRow.getByTestId('history-superseded')).toHaveText(
    `was: ${initialMed} · 81 mg daily · Patient, superseded ${supersededDay}, ${reviseReason}`,
  );

  await openHistoryMenu('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Signed by');
  await expect(page.getByTestId('menu-filter')).toHaveValue(EMPTY_HISTORY_PATIENT);
  await page.press('Enter');
  await answer(page, 'Acknowledgment note (optional)', ackNote);
  await confirmWithY(
    page,
    'Record acknowledgment',
    `Record patient acknowledgment signed by ${EMPTY_HISTORY_PATIENT} for ${EMPTY_HISTORY_PATIENT}?`,
  );
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Patient acknowledgment recorded');

  const withAck = await liveHistory();
  assert.ok(withAck.acknowledgments.length >= 1);
  const latestAck = withAck.acknowledgments[0];
  assert.equal(latestAck.signer_name, EMPTY_HISTORY_PATIENT);
  assert.equal(latestAck.note, ackNote);
  await expect(page.getByTestId('history-acknowledgment')).toContainText(`Acknowledged by ${EMPTY_HISTORY_PATIENT}`);
  await expect(page.getByTestId('history-acknowledgment')).toContainText(latestAck.signed_on);
  await expect(page.getByTestId('history-acknowledgment')).toContainText(ackNote);

  await expect(page.getByTestId('chart-alert')).toContainText('Penicillin');

  await pressSequence(page, ['Control+k', 'r', 'z', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Medication');
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Allergy block: Penicillin (Hives)');
  await expect(page.getByTestId('command-menu')).toContainText('Penicillin');
  await page.press('c');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await backToDayBook();
  await expect(page.locator(`${EMPTY_HISTORY_CARD} [data-testid="medical-alert-glyph"]`)).toHaveAttribute(
    'aria-label',
    'Medical alert',
  );
});

test('W12-09: office manager pulls defensible care-dispute record bundle for an eight-month-old procedure showing note, chart state, radiograph, consent, claim, and named-user timestamp audit trail', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const tag = marker();
  const firstName = 'Clara';
  const lastName = `Dispute${tag}`;
  const fullName = `${firstName} ${lastName}`;

  const officesReply = await pageJson(page, '/api/offices');
  assert.equal(officesReply.ok, true);
  const office = (officesReply.body as Array<{ id: string; timezone: string }>)[0];
  const officeId = office.id;
  const today = todayIn(office.timezone, new Date());
  const eightMonthsAgo = shiftDate(today, -240);

  const personReply = await pageJson(page, '/api/people', {
    method: 'POST',
    body: {
      idempotency_key: `person-${tag}`,
      first_name: firstName,
      last_name: lastName,
      birth_date: '1982-06-15',
    },
  });
  assert.equal(personReply.ok, true);
  const personId = (personReply.body as { person_id: string }).person_id;

  const patientReply = await pageJson(page, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: `patient-${tag}`,
      person_id: personId,
      home_office_id: officeId,
    },
  });
  assert.equal(patientReply.ok, true);
  const registered = patientReply.body as RegisteredPatientPayload;
  const patientId = registered.patient_id;
  const chartId = registered.chart_id;

  const placedFiles: string[] = [];
  try {
    const plansReply = await pageJson(page, '/api/insurance-plans');
    assert.equal(plansReply.ok, true);
    const plan = (plansReply.body as InsurancePlanPayload[]).find((item) => item.name.includes('PPO')) ?? (plansReply.body as InsurancePlanPayload[])[0];
    assert.ok(plan);

    const covReply = await pageJson(page, `/api/patients/${patientId}/coverage`, {
      method: 'POST',
      body: {
        idempotency_key: `cov-${tag}`,
        insurance_plan_id: plan.insurance_plan_id,
        subscriber_person_id: personId,
        subscriber_relationship: 'self',
        member_id: `MEM-${tag}`,
        group_number: 'GRP-900',
        ordinal: 'primary',
        effective_from: shiftDate(eightMonthsAgo, -30),
        demote_existing_primary: false,
      },
    });
    assert.equal(covReply.ok, true);
    const coverageId = (covReply.body as { coverage_id: string }).coverage_id;

    fileSerial += 1;
    const consentFile = placeShareFile(chartId, `consent-${process.pid}-${fileSerial}.pdf`, PDF_BYTES);
    placedFiles.push(consentFile);
    const consentReply = await pageJson(page, `/api/patients/${patientId}/forms`, {
      method: 'POST',
      body: {
        idempotency_key: `consent-${tag}`,
        relative_path: `${chartId}/${consentFile}`,
        form_type: 'treatment_consent',
        signer_name: fullName,
        signer_person_id: personId,
        signed_on: eightMonthsAgo,
      },
    });
    assert.equal(consentReply.ok, true);

    await openDayBook(page, DEMO_USERS.clinician);
    const codesReply = await pageJson(page, `/api/charts/${chartId}/procedure-codes`);
    assert.equal(codesReply.ok, true);
    const rctCode = (codesReply.body as ProcedureCodeCatalogPayload).codes.find((c) => c.code === 'DEMO-RCT');
    assert.ok(rctCode);

    const completeReply = await pageJson(page, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: `complete-${tag}`,
        commands: [
          {
            command: 'complete_procedure',
            input: {
              chart_id: chartId,
              procedure_code_id: rctCode.id,
              service_date: eightMonthsAgo,
              provider_id: DENTIST_ID,
              office_id: officeId,
              target: { numbering_system: 'universal', tooth: '14' },
            },
          },
        ],
      },
    });
    assert.equal(completeReply.ok, true);

    const entriesReply = await pageJson(page, `/api/charts/${chartId}/entries`);
    assert.equal(entriesReply.ok, true);
    const completedProc = (entriesReply.body as Array<{ id: string; stream: string }>).find(
      (entry) => entry.stream === 'procedure',
    );
    assert.ok(completedProc);
    const procedureId = completedProc.id;

    const noteBody = `S: Patient fractured #14 cusp. O: PA verified root. A: Full crown indicated. P: Crown seated ${tag}.`;
    const noteWrite = await pageJson(page, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: `note-write-${tag}`,
        commands: [{ command: 'add_note_revision', body: noteBody, teeth: ['14'] }],
      },
    });
    assert.equal(noteWrite.ok, true);

    const notesReply = await pageJson(page, `/api/charts/${chartId}/notes`);
    assert.equal(notesReply.ok, true);
    const createdNote = (notesReply.body as ChartNotePayload[])[0];
    assert.ok(createdNote);

    const noteSign = await pageJson(page, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: `note-sign-${tag}`,
        commands: [{ command: 'sign_note', note_id: createdNote.id, revision_hash: createdNote.revision_hash }],
      },
    });
    assert.equal(noteSign.ok, true);

    fileSerial += 1;
    const radFile = placeShareFile(chartId, `pa-14-${process.pid}-${fileSerial}.png`, PNG_BYTES);
    placedFiles.push(radFile);
    const regDoc = await pageJson(page, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: `rad-${tag}`,
        commands: [
          {
            command: 'register_document',
            relative_path: `${chartId}/${radFile}`,
            kind: 'radiograph',
            teeth: ['14'],
            procedure_id: procedureId,
            provider_id: DENTIST_ID,
            acquired_on: eightMonthsAgo,
          },
        ],
      },
    });
    assert.equal(regDoc.ok, true);

    const ackReply = await pageJson(page, `/api/charts/${chartId}/commands`, {
      method: 'POST',
      body: {
        idempotency_key: `ack-${tag}`,
        commands: [
          {
            command: 'acknowledge_history',
            signer_name: fullName,
            signer_person_id: personId,
            signed_on: eightMonthsAgo,
            note: 'Pre-crown medical history signed',
          },
        ],
      },
    });
    assert.equal(ackReply.ok, true);

    const stateRead = await pageJson(page, `/api/charts/${chartId}/state`);
    assert.equal(stateRead.ok, true);

    await openDayBook(page, DEMO_USERS.billing);
    const chargeReply = await pageJson(page, `/api/patients/${patientId}/charges`, {
      method: 'POST',
      body: { idempotency_key: `charge-${tag}`, procedure_ids: [procedureId] },
    });
    assert.equal(chargeReply.ok, true);

    const claimReply = await pageJson(page, `/api/patients/${patientId}/claims`, {
      method: 'POST',
      body: {
        idempotency_key: `claim-${tag}`,
        coverage_id: coverageId,
        procedure_ids: [procedureId],
        document_ids: [],
      },
    });
    assert.equal(claimReply.ok, true);

    const claimsRead = await pageJson(page, `/api/patients/${patientId}/claims`);
    assert.equal(claimsRead.ok, true);
    const claimId = (claimsRead.body as PatientClaimsPayload).claims[0].claim_id;

    const submitReply = await pageJson(page, `/api/claims/${claimId}/submit`, {
      method: 'POST',
      body: {
        idempotency_key: `submit-${tag}`,
        override_reason: 'Historical filing override for dispute test',
      },
    });
    assert.equal(submitReply.ok, true);

    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();

    await page.press('/');
    await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), lastName);
    await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(fullName) })).toBeVisible();
    await page.press('Enter');
    await expect(page.getByTestId('menu-row-patient.details')).toBeVisible();
    await page.press('Escape');
    await page.press('Escape');
    await page.press('Escape');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    await expect(page.getByTestId('current-patient-name')).toHaveText(fullName);

    const disputeReason = `Patient questions crown charge from 8 months ago ${tag}`;
    await pressSequence(page, ['Control+Space', 'g', 'e']);
    await answer(page, 'Dispute or audit reason', disputeReason);

    await expect(page.getByTestId('record-bundle-card')).toBeVisible();
    await expect(page.getByTestId('bundle-title')).toContainText(fullName);
    await expect(page.getByTestId('bundle-meta')).toContainText(disputeReason);

    await page.press('Enter');
    await untilRequestsSettle(page);

    const procRow = page.locator(`[data-testid="bundle-procedure-row"][data-procedure-id="${procedureId}"]`);
    await expect(procRow).toHaveAttribute('data-selected', 'true');
    await expect(procRow).toContainText(eightMonthsAgo);
    await expect(procRow).toContainText('DEMO-RCT');
    await expect(procRow).toContainText('#14');

    await expect(page.getByTestId('bundle-chart-state')).toContainText(`Chart state as of ${eightMonthsAgo}`);
    await expect(page.locator('[data-testid="bundle-chart-tooth"][data-tooth="14"]')).toContainText('completed');

    await expect(page.getByTestId('bundle-notes')).toContainText(noteBody);
    await expect(page.getByTestId('bundle-notes')).toContainText('Signed by');

    await expect(page.getByTestId('bundle-radiographs')).toContainText('radiograph');
    await expect(page.getByTestId('bundle-radiographs')).toContainText('14');
    await expect(page.getByTestId('bundle-radiographs')).toContainText(radFile);

    await expect(page.getByTestId('bundle-consents')).toContainText('Treatment consent');
    await expect(page.getByTestId('bundle-consents')).toContainText(`Signed by ${fullName}`);
    await expect(page.getByTestId('bundle-consents')).toContainText('Medical history acknowledgment');

    await expect(page.getByTestId('bundle-claims')).toContainText(plan.carrier_name);
    await expect(page.getByTestId('bundle-claims')).toContainText('submitted');
    await expect(page.getByTestId('bundle-claims')).toContainText('DEMO-RCT #14');

    const auditTrail = page.getByTestId('bundle-audit-trail');
    await expect(auditTrail.locator('[data-testid="bundle-audit-row"][data-kind="view"][data-action="pull_record_bundle"]').first()).toContainText(disputeReason);
    await expect(auditTrail.locator('[data-testid="bundle-audit-row"][data-kind="view"][data-action="chart_state"]').first()).toBeVisible();
    await expect(auditTrail.locator('[data-testid="bundle-audit-row"][data-kind="edit"][data-action="complete_procedure"]').first()).toBeVisible();
    await expect(auditTrail.locator('[data-testid="bundle-audit-row"][data-kind="edit"][data-action="file_signed_form"]').first()).toBeVisible();
    await expect(auditTrail.locator('[data-testid="bundle-audit-row"][data-kind="edit"][data-action="submit_claim_paper"]').first()).toBeVisible();

    await page.press('a');
    await untilRequestsSettle(page);
    await expect(page.getByTestId('bundle-meta')).toContainText('Scope: All records');

    await page.press('Escape');
    await expect(page.getByTestId('record-bundle-card')).toHaveCount(0);
  } finally {
    removeShareFiles(chartId, placedFiles);
  }
});
