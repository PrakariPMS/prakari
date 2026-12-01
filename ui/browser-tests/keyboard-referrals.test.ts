import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach } from 'node:test';

import type {
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  ChartSummaryPayload,
  DocumentPayload,
  OfficePayload,
  OfficeProviderPayload,
  OutgoingReferralPayload,
  ReferralProviderPayload,
  RegisteredPatientPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openChartAsClinician, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { findPatientByKeys } from './emergency.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-referrals', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const SPECIALIST_NAME = 'Dr. Nadia Okafor';
const REFERRING_DENTIST_SOURCE = 'Dr. Samuel Reyes (General Dentistry)';
const REFERRING_DENTIST_NAME = 'Dr. Samuel Reyes';
const PNG_BYTES = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

let fileSerial = 0;

function shareDirectory(): string {
  const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
  assert.ok(directory, 'expected PRAKARI_DEMO_SHARE_DIR');
  return directory;
}

function placeChartFile(chartId: string, prefix: string): string {
  fileSerial += 1;
  const name = `${prefix}-${process.pid}-${fileSerial}.png`;
  mkdirSync(join(shareDirectory(), chartId), { recursive: true });
  writeFileSync(join(shareDirectory(), chartId, name), PNG_BYTES);
  return name;
}

function removeChartFile(chartId: string, name: string): void {
  rmSync(join(shareDirectory(), chartId, name), { force: true });
}

function letters(length: number): string {
  let out = '';
  for (let i = 0; i < length; i += 1) out += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  return out[0].toUpperCase() + out.slice(1);
}

function menuTitle() {
  return page.getByTestId('menu-title');
}

async function confirmContaining(title: string, fragment: string): Promise<void> {
  await expect(menuTitle()).toHaveText(title);
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toContainText(fragment);
  await page.press('y');
}

async function call<T>(path: string, body?: unknown): Promise<T> {
  const response = await pageJson(page, path, body === undefined ? undefined : { method: 'POST', body });
  assert.equal(response.ok, true, `${path} failed: ${response.status} ${JSON.stringify(response.body)}`);
  return response.body as T;
}

async function officeId(): Promise<string> {
  return (await call<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
}

async function firstDentistId(office: string): Promise<string> {
  const providers = await call<OfficeProviderPayload[]>(`/api/providers?office_id=${encodeURIComponent(office)}`);
  const dentist = providers.find((entry) => entry.provider_role === 'dentist');
  assert.ok(dentist, 'expected a dentist at the demo office');
  return dentist.id;
}

async function providerNamed(name: string): Promise<ReferralProviderPayload> {
  const rows = await call<ReferralProviderPayload[]>('/api/referral-providers');
  const found = rows.find((entry) => entry.name === name);
  assert.ok(found, `expected referral provider ${name}`);
  return found;
}

async function registerQuickPatient(first: string, last: string, birthDate: string): Promise<RegisteredPatientPayload> {
  return call<RegisteredPatientPayload>('/api/patients', {
    idempotency_key: crypto.randomUUID(),
    home_office_id: await officeId(),
    person: { first_name: first, last_name: last, birth_date: birthDate },
    responsible_person_id: null,
  });
}

async function checkOutVisit(patientId: string, day: string): Promise<Array<{ appointmentId: string; eventId: string }>> {
  const office = await officeId();
  const types = await call<BookingAppointmentTypePayload[]>(`/api/appointment-types?office_id=${office}`);
  const bookable = types.filter((entry) => !entry.is_emergency && entry.default_minutes !== null);
  const type = bookable.sort((a, b) => (a.default_minutes ?? 0) - (b.default_minutes ?? 0))[0];
  assert.ok(type?.default_minutes, 'expected bookable appointment type');
  const query = new URLSearchParams({
    office_id: office,
    appointment_type_id: type.id,
    patient_id: patientId,
    minutes: String(type.default_minutes),
    from: day,
    through: day,
    provider: 'first_available',
  });
  const openings = await call<BookingOpeningsPayload>(`/api/booking-openings?${query.toString()}`);
  const slot = openings.slots[0];
  assert.ok(slot, `expected booking slot on ${day}`);
  const booked = await call<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: patientId,
    office_id: office,
    appointment_type_id: type.id,
    starts_local: slot.starts_local,
    minutes: type.default_minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
  });
  const events: Array<{ appointmentId: string; eventId: string }> = [
    { appointmentId: booked.appointment_id, eventId: booked.event_id },
  ];
  for (const step of ['arrive', 'seat', 'check-out']) {
    const done = await call<{ event_id: string }>(`/api/appointments/${booked.appointment_id}/${step}`, {});
    events.push({ appointmentId: booked.appointment_id, eventId: done.event_id });
  }
  return events;
}

test('office manager adds and retires a referral provider in Setup by keys', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const name = `Dr. Elena ${letters(6)}`;
  let createdId: string | null = null;
  try {
    await pressSequence(page, ['Control+Space', 's', 'k']);
    await expect(menuTitle()).toHaveText('Referral providers');
    await page.press('a');
    await answer(page, 'Provider name', name);
    await answer(page, 'Specialty', 'Periodontics');
    await answer(page, 'Practice name (optional)', 'Valley Perio');
    await answer(page, 'Phone (optional)', '555-0199');
    await answer(page, 'Email (optional)', 'perio@example.test');
    await expect(menuTitle()).toHaveText('Direction');
    await page.press('o');
    await confirmWithY(page, 'Add referral provider', `Add ${name} (Periodontics, outgoing)?`);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Added ${name} (Periodontics).`);

    const saved = await providerNamed(name);
    createdId = saved.id;
    assert.equal(saved.specialty, 'Periodontics');
    assert.equal(saved.practice_name, 'Valley Perio');
    assert.equal(saved.direction, 'outgoing');
    assert.equal(saved.retired, false);

    await pressSequence(page, ['Control+Space', 's', 'k']);
    await expect(menuTitle()).toHaveText('Referral providers');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
    await page.press('Enter');
    await expect(menuTitle()).toHaveText(name);
    await page.press('t');
    await confirmWithY(page, 'Retire referral provider', `Retire ${name}?`);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Retired ${name}.`);
    assert.equal((await providerNamed(name)).retired, true);
  } finally {
    if (createdId !== null) {
      await pageJson(page, '/api/referral-providers', {
        method: 'POST',
        body: {
          idempotency_key: crypto.randomUUID(),
          id: createdId,
          name,
          specialty: 'Periodontics',
          practice_name: 'Valley Perio',
          phone: '555-0199',
          email: 'perio@example.test',
          direction: 'outgoing',
          retired: true,
        },
      });
    }
  }
});

async function serverCall<T>(path: string, body?: unknown): Promise<T> {
  const cookie = await page.sessionCookie();
  const response = await fetch(new URL(path, page.baseURL), {
    method: body === undefined ? 'GET' : 'POST',
    headers: {
      ...(body === undefined ? {} : { 'content-type': 'application/json' }),
      cookie: `session=${cookie}`,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const parsed = await response.json();
  assert.equal(response.ok, true, `${path} failed: ${response.status} ${JSON.stringify(parsed)}`);
  return parsed as T;
}

test('dentist refers a patient to an endodontist with records attached, updates status, and closes the loop on the treatment plan', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);
  const office = await officeId();
  const dentistId = await firstDentistId(office);
  const last = `Endo${letters(6)}`;
  const fullName = `Sonia ${last}`;
  const patient = await registerQuickPatient('Sonia', last, '1986-02-14');
  const plans = await call<Array<{ insurance_plan_id: string }>>('/api/insurance-plans');
  assert.ok(plans[0], 'expected at least one demo insurance plan');
  await call(`/api/patients/${patient.patient_id}/coverage`, {
    idempotency_key: crypto.randomUUID(),
    insurance_plan_id: plans[0].insurance_plan_id,
    ordinal: 'primary',
    subscriber_person_id: patient.person_id,
    subscriber_relationship: 'self',
    member_id: 'END-77412',
    group_number: 'GRP-901',
    effective_from: '2025-01-01',
  });

  const placedFiles: string[] = [];
  try {
    await page.signInAs(DEMO_USERS.clinician);
    const catalog = await serverCall<{ codes: Array<{ id: string; code: string; chart_effect: string | null }> }>(
      `/api/charts/${patient.chart_id}/procedure-codes`,
    );
    const rcCode = catalog.codes.find((entry) => entry.chart_effect === 'root_canal');
    assert.ok(rcCode, 'expected root canal procedure code');

    const xrayFile = placeChartFile(patient.chart_id, 'xray-19');
    placedFiles.push(xrayFile);
    await serverCall(`/api/charts/${patient.chart_id}/commands`, {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'plan_items',
          items: [
            {
              procedure_code_id: rcCode.id,
              phase: 1,
              target: { numbering_system: 'universal', tooth: '19', surfaces: null, region_kind: null, region: null },
              material: null,
              alloy: null,
            },
          ],
        },
        {
          command: 'add_note_revision',
          body: 'S: Lingering cold pain on #19.\nO: Percussion tender #19.\nA: Irreversible pulpitis.\nP: Refer to endodontics.',
          teeth: ['19'],
        },
        {
          command: 'register_document',
          relative_path: `${patient.chart_id}/${xrayFile}`,
          kind: 'radiograph',
          teeth: ['19'],
          procedure_id: null,
          provider_id: dentistId,
          acquired_on: today,
        },
      ],
    });

    const docsAfterXray = await serverCall<DocumentPayload[]>(`/api/charts/${patient.chart_id}/documents`);
    const xrayDoc = docsAfterXray.find((doc) => doc.kind === 'radiograph' && doc.teeth.includes('19'));
    assert.ok(xrayDoc, 'expected registered radiograph on #19');

    await openChartAsClinician(page, fullName);
    await page.startKeyboardOnly();
    await expect(page.getByTestId('plan-card')).toContainText('#19');

    const reason = `Irreversible pulpitis ${letters(4)}`;
    await pressSequence(page, ['Control+Space', 'r', 'q', 's']);
    await expect(menuTitle()).toHaveText('Recipient specialist');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), SPECIALIST_NAME);
    await page.press('Enter');

    await expect(menuTitle()).toHaveText('Referring dentist');
    await page.press('Enter');

    await expect(menuTitle()).toHaveText('Treatment plan item');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), '#19');
    await page.press('Enter');

    await answer(page, 'Reason for referral', reason);
    await expect(menuTitle()).toHaveText('Urgency');
    await page.press('u');

    await expect(menuTitle()).toHaveText('Attach radiographs or documents');
    await page.press('1');
    await page.press('Enter');

    await expect(menuTitle()).toHaveText('Attach clinical note');
    await page.press('1');

    await expect(menuTitle()).toHaveText('Share insurance details');
    await page.press('y');

    await confirmContaining('Send referral', SPECIALIST_NAME);
    await untilRequestsSettle(page);

    await expect(page.getByTestId('plan-card')).toContainText(reason);
    const referralTextsSent = await page.getByTestId('plan-referral').allTextContents();
    const sentLine = referralTextsSent.find((text) => text.includes(reason));
    assert.ok(sentLine, `expected referral footer line containing ${reason}`);
    assert.ok(sentLine.includes(SPECIALIST_NAME), sentLine);
    assert.ok(sentLine.includes('Endodontics'), sentLine);
    assert.ok(sentLine.includes('#19'), sentLine);
    assert.ok(sentLine.includes('Urgent'), sentLine);
    assert.ok(sentLine.includes('Sent'), sentLine);
    assert.ok(sentLine.includes('1 document'), sentLine);
    assert.ok(sentLine.includes('note'), sentLine);
    assert.ok(sentLine.includes('insurance'), sentLine);

    const savedAfterSend = await serverCall<OutgoingReferralPayload[]>(`/api/charts/${patient.chart_id}/referrals`);
    const createdReferral = savedAfterSend.find((entry) => entry.reason === reason);
    assert.ok(createdReferral, 'expected saved outgoing referral');
    assert.deepEqual(
      createdReferral.documents.map((doc) => doc.document_id),
      [xrayDoc.id],
    );

    await pressSequence(page, ['Control+Space', 'r', 'q', 'u']);
    await expect(menuTitle()).toHaveText('Outgoing referral');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), reason);
    await page.press('Enter');
    await expect(menuTitle()).toHaveText('Update status');
    await page.press('s');
    await answer(page, 'Scheduled date (optional)', today);
    await confirmContaining('Update status', `Mark scheduled: ${SPECIALIST_NAME}`);
    await untilRequestsSettle(page);
    await expect(page.getByTestId('plan-card')).toContainText('Scheduled');

    const reportFile = placeChartFile(patient.chart_id, 'endo-report-19');
    placedFiles.push(reportFile);
    await serverCall(`/api/charts/${patient.chart_id}/commands`, {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'register_document',
          relative_path: `${patient.chart_id}/${reportFile}`,
          kind: 'narrative',
          teeth: ['19'],
          procedure_id: null,
          provider_id: dentistId,
          acquired_on: today,
        },
      ],
    });
    const docsAfterReport = await serverCall<DocumentPayload[]>(`/api/charts/${patient.chart_id}/documents`);
    const reportIndex = docsAfterReport.findIndex((doc) => doc.kind === 'narrative' && doc.teeth.includes('19'));
    assert.ok(reportIndex >= 0, 'expected registered specialist report document');
    const reportDoc = docsAfterReport[reportIndex];

    const reportSummary = `Root canal completed on #19 ${letters(4)}`;
    await pressSequence(page, ['Control+Space', 'r', 'q', 'c']);
    await expect(menuTitle()).toHaveText('Outgoing referral');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), reason);
    await page.press('Enter');
    await answer(page, 'Completion date', today);
    await answer(page, 'Specialist report summary', reportSummary);
    await expect(menuTitle()).toHaveText('Attach specialist report document');
    await page.press(String(reportIndex + 1));
    await confirmContaining('File specialist report', `File specialist report from ${SPECIALIST_NAME}`);
    await untilRequestsSettle(page);

    await expect(page.getByTestId('plan-card')).toContainText(reportSummary);
    const referralTextsDone = await page.getByTestId('plan-referral').allTextContents();
    const doneLine = referralTextsDone.find((text) => text.includes(reason));
    assert.ok(doneLine, `expected completed referral footer line containing ${reason}`);
    assert.ok(doneLine.includes(`Completed ${today}`), doneLine);
    assert.ok(doneLine.includes(reportSummary), doneLine);

    const savedAfterReport = await serverCall<OutgoingReferralPayload[]>(`/api/charts/${patient.chart_id}/referrals`);
    const closedReferral = savedAfterReport.find((entry) => entry.id === createdReferral.id);
    assert.equal(closedReferral?.report_document_id, reportDoc.id);

    const planItems = await page.getByTestId('plan-item').allTextContents();
    const completedText = planItems.find((text) => text.includes('#19'));
    assert.ok(completedText, 'expected #19 plan item');
    assert.ok(completedText.includes(`Completed by specialist (${SPECIALIST_NAME}, ${today})`), completedText);
  } finally {
    for (const file of placedFiles) removeChartFile(patient.chart_id, file);
  }
});

test('open outgoing referrals older than 60 days appear on the Referrals worklist while lost ones do not', async () => {
  const last = `Follow${letters(6)}`;
  const openName = `Clara ${last}`;
  const lostName = `Darius ${last}`;
  try {
    await page.timecop.freeze('2031-03-01T15:00:00Z');
    await openDayBook(page, DEMO_USERS.manager);
    const office = await officeId();
    const dentistId = await firstDentistId(office);
    const specialist = await providerNamed(SPECIALIST_NAME);

    const openPatient = await registerQuickPatient('Clara', last, '1980-04-12');
    const lostPatient = await registerQuickPatient('Darius', last, '1982-09-05');

    await page.signInAs(DEMO_USERS.clinician);
    const openReason = `Overdue endo ${letters(4)}`;
    await call(`/api/charts/${openPatient.chart_id}/referrals`, {
      idempotency_key: crypto.randomUUID(),
      recipient_provider_id: specialist.id,
      referring_provider_id: dentistId,
      tooth: '19',
      reason: openReason,
      urgency: 'urgent',
    });

    const lostReason = `Lost endo ${letters(4)}`;
    const lostCreated = await call<{ id: string }>(`/api/charts/${lostPatient.chart_id}/referrals`, {
      idempotency_key: crypto.randomUUID(),
      recipient_provider_id: specialist.id,
      referring_provider_id: dentistId,
      tooth: '30',
      reason: lostReason,
      urgency: 'routine',
    });

    await openChartAsClinician(page, lostName);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'r', 'q', 'u']);
    await expect(menuTitle()).toHaveText('Outgoing referral');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), lostReason);
    await page.press('Enter');
    await expect(menuTitle()).toHaveText('Update status');
    await page.press('l');
    await confirmContaining('Update status', `Mark lost: ${SPECIALIST_NAME}`);
    await untilRequestsSettle(page);
    const lostAfter = await call<OutgoingReferralPayload[]>(`/api/charts/${lostPatient.chart_id}/referrals`);
    assert.equal(lostAfter.find((entry) => entry.id === lostCreated.id)?.status, 'lost');

    await page.timecop.freeze('2031-05-05T15:00:00Z');
    await openDayBook(page, DEMO_USERS.clinician);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 't']);
    await expect(menuTitle()).toHaveText('Reports');
    await page.press('2');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('Referrals');

    const reportRows = await page.getByTestId('report-row').allTextContents();
    const openRow = reportRows.find((text) => text.includes(openName));
    assert.ok(openRow, `expected ${openName} in Referrals worklist: ${JSON.stringify(reportRows)}`);
    assert.ok(openRow.includes(SPECIALIST_NAME), openRow);
    assert.ok(openRow.includes(openReason), openRow);
    assert.ok(openRow.includes('65'), openRow);
    assert.equal(reportRows.some((text) => text.includes(lostName)), false);
  } finally {
    await page.timecop.reset();
  }
});

test('incoming referral at registration links referring provider, sends consult report, and counts in new patient source report', async () => {
  const last = `Implant${letters(6)}`;
  const fullName = `Maya ${last}`;
  const reason = `Implant consultation ${letters(4)}`;
  const consultSummary = `CBCT clear on #19, recommended single implant ${letters(4)}`;
  const undoEvents: Array<{ appointmentId: string; eventId: string }> = [];
  try {
    await page.timecop.freeze('2031-08-15T15:00:00Z');
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();

    await pressSequence(page, ['Control+Space', 'p', 'r']);
    await answer(page, 'Name', fullName);
    await answer(page, 'Birth date', '1983-06-20');
    await answer(page, 'Mobile', '');
    await expect(menuTitle()).toHaveText('Responsible party');
    await page.press('s');
    await expect(menuTitle()).toHaveText('How did they hear about us?');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), REFERRING_DENTIST_NAME);
    await page.press('Enter');
    await answer(page, 'Anything else they mentioned (optional)', reason);
    await confirmContaining('Confirm', fullName);
    await expect(page.getByTestId('registration-toast')).toContainText(fullName);

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-referral')).toContainText(REFERRING_DENTIST_SOURCE);
    await expect(page.getByTestId('patient-card-referral')).toContainText(reason);
    const incomingTable = page.getByTestId('patient-card-incoming-referrals');
    await expect(incomingTable).toBeVisible();
    await expect(incomingTable).toContainText(REFERRING_DENTIST_NAME);
    await expect(incomingTable).toContainText('General Dentistry');
    await expect(incomingTable).toContainText(reason);
    await expect(incomingTable).toContainText('Consult report pending');
    const patientId = await page.getByTestId('current-patient').attribute('data-patient-id');
    assert.ok(patientId, 'expected registered patient id');
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    await openChartAsClinician(page, fullName);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 'r', 'q', 'b']);
    await expect(menuTitle()).toHaveText('Incoming referral');
    await page.press('1');
    await answer(page, 'Consult report summary', consultSummary);
    await confirmWithY(page, 'Send consult report', `Send consult report for ${fullName} back to ${REFERRING_DENTIST_NAME}?`);
    await untilRequestsSettle(page);

    await findPatientByKeys(page, fullName);
    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-incoming-referrals')).toContainText('Consult report sent 2031-08-15');
    await expect(page.getByTestId('patient-card-incoming-referrals')).toContainText(consultSummary);
    await page.press('Escape');

    await page.signInAs(DEMO_USERS.manager);
    undoEvents.push(...(await checkOutVisit(patientId, '2031-08-15')));

    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    await pressSequence(page, ['Control+Space', 't']);
    await expect(menuTitle()).toHaveText('Reports');
    await page.press('j');
    await expect(page.getByTestId('report-card')).toBeVisible();
    await expect(page.getByTestId('report-title')).toHaveText('New patients');
    await pressSequence(page, ['t', 'm']);
    await expect(page.getByTestId('report-subtitle')).toContainText('Aug 1, 2031 to Aug 31, 2031');

    const sourceRows = await page.getByTestId('report-row').allTextContents();
    const sourceRow = sourceRows.find((text) => text.includes(REFERRING_DENTIST_SOURCE));
    assert.ok(sourceRow, `expected ${REFERRING_DENTIST_SOURCE} in New patients report: ${JSON.stringify(sourceRows)}`);
    assert.ok(sourceRow.includes('1'), sourceRow);

    const report = await call<ReportPayload>('/api/reports/new_patients?period=this_month');
    const matching = report.rows.find((row) => row.cells[0] === REFERRING_DENTIST_SOURCE);
    assert.ok(matching, 'expected referring dentist source row in new_patients report');
    assert.equal(matching.cells[1], 1);
  } finally {
    if (undoEvents.length > 0) {
      await page.signInAs(DEMO_USERS.manager);
      for (const item of [...undoEvents].reverse()) {
        await pageJson(page, `/api/appointments/${item.appointmentId}/undo`, {
          method: 'POST',
          body: { event_id: item.eventId },
        });
      }
    }
    await page.timecop.reset();
  }
});
