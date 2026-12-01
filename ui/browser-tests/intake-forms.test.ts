import assert from 'node:assert/strict';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, beforeEach } from 'node:test';

import type {
  BookAppointmentRequest,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  CreatedPersonPayload,
  FileSignedFormRequest,
  PatientFormsPayload,
  RegisterPatientRequest,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, type FetchEntry } from './browser.ts';
import { openChartAsClinician, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-intake-forms', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PDF_BYTES = Buffer.from('%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n');
const ADULT_BIRTH = '1986-04-12';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';
const CLINICAL_CHART_READ =
  /\/api\/charts\/[^/?#]+\/(?:state|header|summary|history|notes|entries|stops|plan-version|planned-items|procedure-codes|today-visit|documents(?:\/files)?|perio(?:\/[^?#]*)?)(?:[?#]|$)/;

let fileSerial = 0;

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) {
    text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  }
  return text[0].toUpperCase() + text.slice(1);
}

function shareDirectory(): string {
  const directory = process.env.PRAKARI_DEMO_SHARE_DIR;
  assert.ok(directory, 'the runner gives each worker a demo share directory');
  return directory;
}

function placeFile(chartId: string, stem: string): string {
  fileSerial += 1;
  const name = `${stem}-${process.pid}-${fileSerial}.pdf`;
  mkdirSync(join(shareDirectory(), chartId), { recursive: true });
  writeFileSync(join(shareDirectory(), chartId, name), PDF_BYTES);
  return name;
}

function removeFiles(chartId: string, names: readonly string[]): void {
  for (const name of names) {
    rmSync(join(shareDirectory(), chartId, name), { force: true });
  }
}

async function api<T>(
  path: string,
  init?: { method?: string; body?: unknown },
): Promise<{ status: number; body: T }> {
  const response = await pageJson(page, path, init);
  return { status: response.status, body: response.body as T };
}

async function registerAdult(): Promise<{ patient: RegisteredPatientPayload; name: string }> {
  const first = letters(6);
  const last = letters(8);
  const book = await liveBook(page);
  const body: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: book.office_id,
    person: { first_name: first, last_name: last, birth_date: ADULT_BIRTH, mobile_phone: null },
    responsible_person_id: null,
  };
  const response = await api<RegisteredPatientPayload>('/api/patients', { method: 'POST', body });
  assert.equal(response.status, 201);
  return { patient: response.body, name: `${first} ${last}` };
}

async function registerMinorWithGuardian(today: string): Promise<{
  minor: RegisteredPatientPayload;
  minorName: string;
  guardianId: string;
  guardianName: string;
}> {
  const last = letters(8);
  const guardianFirst = letters(6);
  const minorFirst = letters(6);
  const book = await liveBook(page);
  const createdGuardian = await api<CreatedPersonPayload>('/api/people', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      first_name: guardianFirst,
      last_name: last,
      birth_date: '1980-05-10',
      mobile_phone: '5554001122',
    },
  });
  assert.equal(createdGuardian.status, 200);
  const minorYear = Number(today.slice(0, 4)) - 9;
  const minorBody: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: book.office_id,
    person: {
      first_name: minorFirst,
      last_name: last,
      birth_date: `${minorYear}-06-15`,
      mobile_phone: null,
    },
    responsible_person_id: createdGuardian.body.person_id,
  };
  const createdMinor = await api<RegisteredPatientPayload>('/api/patients', {
    method: 'POST',
    body: minorBody,
  });
  assert.equal(createdMinor.status, 201);
  return {
    minor: createdMinor.body,
    minorName: `${minorFirst} ${last}`,
    guardianId: createdGuardian.body.person_id,
    guardianName: `${guardianFirst} ${last}`,
  };
}

async function bookVisitToday(patientId: string): Promise<string> {
  const book = await liveBook(page);
  const types = await api<BookingAppointmentTypePayload[]>(
    `/api/appointment-types?office_id=${encodeURIComponent(book.office_id)}`,
  );
  assert.equal(types.status, 200);
  const appointmentType = types.body.find((entry) => entry.is_emergency) ?? types.body[0];
  assert.ok(appointmentType);
  const chair =
    book.operatories.find(
      (entry) =>
        entry.kind === 'chair' &&
        (appointmentType.operatory_ids.length === 0 ||
          appointmentType.operatory_ids.includes(entry.id)),
    ) ?? book.operatories.find((entry) => entry.kind === 'chair');
  assert.ok(chair);
  const providers = await api<Array<{ id: string; role: string }>>(
    `/api/providers?office_id=${encodeURIComponent(book.office_id)}`,
  );
  assert.equal(providers.status, 200);
  const provider =
    providers.body.find(
      (entry) =>
        appointmentType.provider_role === null || entry.role === appointmentType.provider_role,
    ) ?? providers.body[0];
  assert.ok(provider);
  const request: BookAppointmentRequest = {
    idempotency_key: crypto.randomUUID(),
    patient_id: patientId,
    office_id: book.office_id,
    appointment_type_id: appointmentType.id,
    starts_local: `${book.date}T19:00:00`,
    minutes: appointmentType.default_minutes ?? 30,
    operatory_id: chair.id,
    provider_id: provider.id,
    exam_dentist_id: null,
    double_booking_override: 'Intake forms verification',
  };
  const booked = await api<BookedAppointmentPayload>('/api/appointments', {
    method: 'POST',
    body: request,
  });
  assert.equal(booked.status, 200, JSON.stringify(booked.body));
  return booked.body.appointment_id;
}

async function selectPatientBySearch(lastName: string, patientId: string): Promise<void> {
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), lastName);
  await expect(
    page
      .getByRole('dialog', { name: 'Command menu' })
      .getByRole('button', { name: new RegExp(lastName) }),
  ).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', patientId);
  await pressSequence(page, ['Escape', 'Escape', 'Escape', 'Escape']);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

function clinicalReads(log: readonly FetchEntry[]): string[] {
  return log
    .filter((entry) => CLINICAL_CHART_READ.test(entry.url))
    .map((entry) => `${entry.method} ${entry.status} ${entry.url}`);
}

function formPosts(log: readonly FetchEntry[], cursor: number): FetchEntry[] {
  return log
    .slice(cursor)
    .filter(
      (entry) =>
        entry.method === 'POST' &&
        /\/api\/patients\/[^/]+\/forms(?:\/hipaa-refusal)?$/.test(entry.url) &&
        entry.done,
    );
}

test('stock front desk files forms and records a HIPAA refusal by keys, cancels safely with Esc, sees day-book and patient-card indicators clear, and sends zero clinical reads', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const bookBefore = await liveBook(page);
  const today = bookBefore.date;
  const { patient, name } = await registerAdult();
  const appointmentId = await bookVisitToday(patient.patient_id);
  const financialFile = placeFile(patient.chart_id, 'financial-policy');
  const consentFile = placeFile(patient.chart_id, 'treatment-consent');
  const placed = [financialFile, consentFile];

  try {
    await page.reload();
    await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
    const card = page.locator(
      `[data-testid="appointment-card"][data-appointment-id="${appointmentId}"]`,
    );
    await expect(card.getByTestId('card-forms-missing')).toHaveText('Forms missing · 3');
    const bookedVisit = (await liveBook(page)).appointments.find(
      (entry) => entry.appointment_id === appointmentId,
    );
    assert.ok(bookedVisit);

    await page.startKeyboardOnly();
    await selectVisitWithKeys(page, bookedVisit);
    await expect(page.getByTestId('current-patient')).toHaveAttribute(
      'data-patient-id',
      patient.patient_id,
    );
    await expect(page.getByTestId('panel-forms-missing')).toHaveText('Forms missing · 3');

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-form-hipaa_acknowledgment')).toHaveText('Missing');
    await expect(page.getByTestId('patient-card-form-financial_policy')).toHaveText('Missing');
    await expect(page.getByTestId('patient-card-form-treatment_consent')).toHaveText('Missing');
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const cancelCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'j']);
    await expect(page.getByTestId('menu-title')).toHaveText('Intake forms');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);

    await pressSequence(page, ['Control+Space', 'p', 'j', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('File');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Form type');
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Signer');
    await expect(page.getByTestId('menu-filter')).toHaveValue(name);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Signed on');
    await expect(page.getByTestId('menu-filter')).toHaveValue(today);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('File intake form');
    await page.press('Escape');
    await expect(page.getByTestId('command-menu')).toHaveCount(0);
    assert.deepEqual(formPosts(await page.fetchLog(), cancelCursor), []);

    await pressSequence(page, ['Control+Space', 'p', 'j', 'd']);
    await expect(page.getByTestId('menu-title')).toHaveText('HIPAA refusal reason');
    await page.press('p');
    await expect(page.getByTestId('menu-title')).toHaveText('Good-faith effort note (optional)');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Offered notice at check-in');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Documented on');
    await expect(page.getByTestId('menu-filter')).toHaveValue(today);
    await page.press('Enter');
    await confirmWithY(
      page,
      'Record HIPAA refusal',
      `Record HIPAA refusal (Patient refused to sign) for ${name} on ${today}?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Recorded HIPAA refusal for ${name}.`,
    );
    await expect(card.getByTestId('card-forms-missing')).toHaveText('Forms missing · 2');
    await expect(page.getByTestId('panel-forms-missing')).toHaveText('Forms missing · 2');

    const fileCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'j', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('File');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Form type');
    await page.press('f');
    await expect(page.getByTestId('menu-title')).toHaveText('Signer');
    await expect(page.getByTestId('menu-filter')).toHaveValue(name);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Signed on');
    await page.press('Enter');
    await confirmWithY(
      page,
      'File intake form',
      `File Financial policy for ${name} (${financialFile}), signed by ${name} on ${today}?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Filed Financial policy for ${name}.`,
    );
    await expect(card.getByTestId('card-forms-missing')).toHaveText('Forms missing · 1');
    await expect(page.getByTestId('panel-forms-missing')).toHaveText('Forms missing · 1');

    await untilRequestsSettle(page);
    const firstFilePost = formPosts(await page.fetchLog(), fileCursor);
    assert.equal(firstFilePost.length, 1);
    const firstRequest = JSON.parse(firstFilePost[0].requestBody ?? '{}') as FileSignedFormRequest;
    assert.equal(firstRequest.signer_person_id, patient.person_id);

    const editedCursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'j', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('File');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Form type');
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Signer');
    await expect(page.getByTestId('menu-filter')).toHaveValue(name);
    for (const _ of name) await page.press('Backspace');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Jordan Proxy');
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Signed on');
    await page.press('Enter');
    await confirmWithY(
      page,
      'File intake form',
      `File Treatment consent for ${name} (${consentFile}), signed by Jordan Proxy on ${today}?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Filed Treatment consent for ${name}.`,
    );
    await expect(card.getByTestId('card-forms-missing')).toHaveCount(0);
    await expect(page.getByTestId('panel-forms-missing')).toHaveCount(0);

    await untilRequestsSettle(page);
    const secondFilePost = formPosts(await page.fetchLog(), editedCursor);
    assert.equal(secondFilePost.length, 1);
    const secondRequest = JSON.parse(secondFilePost[0].requestBody ?? '{}') as FileSignedFormRequest;
    assert.equal(secondRequest.signer_person_id, null);

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-form-hipaa_acknowledgment')).toHaveText(
      `Declined on ${today} · Patient refused to sign · Offered notice at check-in`,
    );
    await expect(page.getByTestId('patient-card-form-financial_policy')).toHaveText(
      `On file since ${today}, signed by ${name}`,
    );
    await expect(page.getByTestId('patient-card-form-treatment_consent')).toHaveText(
      `On file since ${today}, signed by Jordan Proxy`,
    );
    await page.press('Escape');

    const stored = await api<PatientFormsPayload>(`/api/patients/${patient.patient_id}/forms`);
    assert.equal(stored.status, 200);
    assert.equal(stored.body.missing_count, 0);

    assert.deepEqual(clinicalReads(await page.fetchLog()), []);

    await openChartAsClinician(page, name);
    await expect(page.getByTestId('banner-forms-missing')).toHaveCount(0);
  } finally {
    await api(`/api/appointments/${appointmentId}/cancel`, { method: 'POST' }).catch(() => undefined);
    removeFiles(patient.chart_id, placed);
  }
});

test('a minor with a guardian prefills the guardian as consent signer and the chart banner shows missing forms until all three are satisfied', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const today = (await liveBook(page)).date;
  const { minor, minorName, guardianId, guardianName } = await registerMinorWithGuardian(today);
  const consentFile = placeFile(minor.chart_id, 'minor-consent');
  const lastName = minorName.split(' ')[1];

  try {
    await page.startKeyboardOnly();
    await selectPatientBySearch(lastName, minor.patient_id);

    const cursor = await page.fetchCursor();
    await pressSequence(page, ['Control+Space', 'p', 'j', 'f']);
    await expect(page.getByTestId('menu-title')).toHaveText('File');
    await page.press('1');
    await expect(page.getByTestId('menu-title')).toHaveText('Form type');
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Signer');
    await expect(page.getByTestId('menu-filter')).toHaveValue(guardianName);
    await page.press('Enter');
    await expect(page.getByTestId('menu-title')).toHaveText('Signed on');
    await page.press('Enter');
    await confirmWithY(
      page,
      'File intake form',
      `File Treatment consent for ${minorName} (${consentFile}), signed by ${guardianName} on ${today}?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(
      `Filed Treatment consent for ${minorName}.`,
    );
    await untilRequestsSettle(page);
    const posts = formPosts(await page.fetchLog(), cursor);
    assert.equal(posts.length, 1);
    const body = JSON.parse(posts[0].requestBody ?? '{}') as FileSignedFormRequest;
    assert.equal(body.signer_person_id, guardianId);
    assert.equal(body.signer_name, guardianName);

    await openChartAsClinician(page, minorName);
    await expect(page.getByTestId('banner-forms-missing')).toHaveText('Forms missing · 2');
    await expect(page.getByTestId('banner-forms-missing')).toHaveAttribute('data-kind', 'warning');
  } finally {
    removeFiles(minor.chart_id, [consentFile]);
  }
});
