import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  DueRecallPayload,
  OfficePayload,
  RegisteredPatientPayload,
  RegistrationPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { undoWrites } from './appointment-undo.ts';
import { Browser, expectLocator as expect, type FetchEntry, type Locator } from './browser.ts';
import { openDayBook, pageJson, signIn } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const PERIO_PATIENT = 'Perrin Kessler';
const DECLINING_PATIENT = 'Tobias Marchetti';
const REACTIVATION_PATIENT = 'Odette Brandvold';
const REACTIVATION_ROW_NAME = 'Brandvold, Odette';
const VISIT_WINDOW_DAYS = 14;
const PATIENT_EDIT_REFUSAL =
  'Needs patient editing access. Billing, Dentist, Front desk or Office manager can do this.';

const page = new Browser('prakari-keyboard-recall-outcome', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const stopped = new Set<string>();

async function resumeEveryone(): Promise<void> {
  for (const patientId of [...stopped]) {
    const response = await pageJson(page, outreachPath(patientId), {
      method: 'POST',
      body: { idempotency_key: crypto.randomUUID(), reason: null },
    });
    const alreadyResumed = response.status === 409 && (response.body as { error?: string }).error === 'outreach_unchanged';
    assert.equal(response.ok || alreadyResumed, true, 'resume ' + patientId + ': ' + JSON.stringify(response.body));
    stopped.delete(patientId);
  }
}

function test(name: string, run: () => Promise<void>): void {
  it(name, () =>
    runKeyboardTest(page, name, run, (cursor) => [() => undoWrites(page, cursor), resumeEveryone]),
  );
}

function outreachPath(patientId: string): string {
  return '/api/patients/' + encodeURIComponent(patientId) + '/outreach-stop';
}

async function call<T>(path: string, body?: unknown): Promise<T> {
  const response = await pageJson(page, path, body === undefined ? undefined : { method: 'POST', body });
  assert.equal(response.ok, true, path + ' ' + JSON.stringify(response.body));
  return response.body as T;
}

async function patientIdNamed(name: string): Promise<string> {
  const people = await call<Array<{ display_name: string; patient_id: string | null }>>('/api/people?q=' + encodeURIComponent(name));
  const found = people.find((person) => person.display_name === name)?.patient_id;
  assert.ok(found, 'no patient named ' + name);
  return found;
}

async function dueRows(): Promise<DueRecallPayload[]> {
  return call<DueRecallPayload[]>('/api/recall/due');
}

async function dueRow(name: string): Promise<DueRecallPayload | undefined> {
  return (await dueRows()).find((row) => row.patient_name === name);
}

async function registration(patientId: string): Promise<RegistrationPayload> {
  return call<RegistrationPayload>('/api/patients/' + encodeURIComponent(patientId) + '/registration');
}

async function stopByApi(patientId: string, reason: string): Promise<void> {
  stopped.add(patientId);
  await call(outreachPath(patientId), { idempotency_key: crypto.randomUUID(), reason });
}

async function todayOnSchedule(): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date !== null, 'schedule date is missing');
  return date;
}

function recallRow(name: string): Locator {
  return page.locator('[data-testid="recall-row"][data-patient="' + name + '"]');
}

async function openRecallList(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'g', 'r']);
  await expect(page.getByTestId('recall-list')).toBeVisible();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
}

async function highlightRow(name: string): Promise<void> {
  const names = (await dueRows()).map((row) => row.patient_name);
  const wanted = names.indexOf(name);
  assert.notEqual(wanted, -1, name + ' is not on the due list');
  const shown = await page.locator('[data-testid="recall-row"][data-highlighted="true"]').attribute('data-patient');
  const from = names.indexOf(shown ?? '');
  assert.notEqual(from, -1, 'no highlighted recall row');
  for (let step = from; step !== wanted; step += wanted > from ? 1 : -1) {
    await page.press(wanted > from ? 'j' : 'k');
  }
  await expect(recallRow(name)).toHaveAttribute('data-highlighted', 'true');
}

async function selectPatientByFind(name: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, name);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toBeVisible();
  await expect(firstMatch).toContainText(name);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(name);
}

async function postsTo(cursor: number, fragment: string): Promise<FetchEntry[]> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes(fragment));
}

async function postedReasons(cursor: number): Promise<unknown[]> {
  return (await postsTo(cursor, '/outreach-stop')).map((entry) => (JSON.parse(entry.requestBody) as { reason: unknown }).reason);
}

function apiFetchesAfter(log: readonly FetchEntry[], cursor: number): string[] {
  return log
    .slice(cursor)
    .filter((entry) => entry.url.includes('/api/'))
    .map((entry) => entry.method + ' ' + entry.url);
}

async function registrationToast(): Promise<Locator> {
  return page.getByTestId('registration-toast');
}

async function chooseOutreach(letter: string, sentence: string, title: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'o']);
  await expect(page.getByTestId('menu-title')).toHaveText('Outreach');
  await page.press(letter);
  await confirmWithY(page, title, sentence);
}

function stopSentence(name: string, words: string): string {
  return 'Stop outreach to ' + name + ': ' + words + '? Off the recall and reactivation lists; record and ledger unchanged.';
}

const STOP_TITLE = 'Stop outreach';

async function officeId(): Promise<string> {
  return (await call<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
}

async function registerWithVisit(first: string, last: string, from: string): Promise<string> {
  const office = await officeId();
  const registered = await call<RegisteredPatientPayload>('/api/patients', {
    idempotency_key: crypto.randomUUID(),
    home_office_id: office,
    person: { first_name: first, last_name: last, birth_date: '1980-02-03' },
  });
  const types = await call<BookingAppointmentTypePayload[]>('/api/appointment-types?office_id=' + office);
  const type = types
    .filter((entry) => !entry.is_emergency && entry.default_minutes !== null)
    .sort((left, right) => (left.default_minutes ?? 0) - (right.default_minutes ?? 0))[0];
  assert.ok(type?.default_minutes, 'a bookable appointment type');
  const query = new URLSearchParams({
    office_id: office,
    appointment_type_id: type.id,
    patient_id: registered.patient_id,
    minutes: String(type.default_minutes),
    from,
    through: shiftDate(from, VISIT_WINDOW_DAYS),
    provider: 'first_available',
  });
  const slot = (await call<BookingOpeningsPayload>('/api/booking-openings?' + query.toString())).slots[0];
  assert.ok(slot, 'an opening after ' + from);
  await call<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: registered.patient_id,
    office_id: office,
    appointment_type_id: type.id,
    starts_local: slot.starts_local,
    minutes: type.default_minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
  });
  return registered.patient_id;
}

function randomLetters(): string {
  return Array.from({ length: 8 }, () => String.fromCharCode(97 + Math.floor(Math.random() * 26))).join('');
}

test('W3-03: l o w shows Will call with today on the row and keeps the patient due, a later l o m replaces it, and l o x asks first, then removes the declined patient who is still found by patient search', async () => {
  await signIn(page);
  const today = await todayOnSchedule();
  const tobiasId = await patientIdNamed(DECLINING_PATIENT);
  assert.equal((await dueRow(PERIO_PATIENT))?.last_contact, null);
  assert.equal((await dueRow(DECLINING_PATIENT))?.last_contact, null);
  await page.startKeyboardOnly();
  await openRecallList();
  await expect(recallRow(PERIO_PATIENT).getByTestId('recall-last-contact')).toHaveText('\u2014');

  await highlightRow(PERIO_PATIENT);
  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await expect(page.getByTestId('menu-title')).toHaveText('Contact outcome');
  await page.press('w');
  await expect(page.getByTestId('appointment-toast')).toHaveText('Recorded will call for ' + PERIO_PATIENT + '.');
  await expect(recallRow(PERIO_PATIENT).getByTestId('recall-last-contact')).toHaveText('Will call ' + today);
  await expect(recallRow(PERIO_PATIENT)).toHaveCount(1);
  await expect(recallRow(PERIO_PATIENT)).toHaveAttribute('data-highlighted', 'true');
  assert.deepEqual((await dueRow(PERIO_PATIENT))?.last_contact, { contacted_on: today, outcome: 'will_call' });

  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await expect(page.getByTestId('menu-title')).toHaveText('Contact outcome');
  await page.press('m');
  await expect(page.getByTestId('appointment-toast')).toHaveText('Recorded left message for ' + PERIO_PATIENT + '.');
  await expect(recallRow(PERIO_PATIENT).getByTestId('recall-last-contact')).toHaveText('Left message ' + today);
  assert.deepEqual((await dueRow(PERIO_PATIENT))?.last_contact, { contacted_on: today, outcome: 'left_message' });

  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await page.press('n');
  await expect(page.getByTestId('appointment-toast')).toHaveText('Recorded no answer for ' + PERIO_PATIENT + '.');
  await expect(recallRow(PERIO_PATIENT).getByTestId('recall-last-contact')).toHaveText('No answer ' + today);
  await expect(recallRow(DECLINING_PATIENT).getByTestId('recall-last-contact')).toHaveText('\u2014');

  await highlightRow(DECLINING_PATIENT);
  const cancelCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Stop recall outreach');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(await postsTo(cancelCursor, '/recall-contacts'), []);
  await expect(recallRow(DECLINING_PATIENT)).toHaveCount(1);

  stopped.add(tobiasId);
  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await page.press('x');
  await confirmWithY(
    page,
    'Stop recall outreach',
    'Stop recall outreach to ' + DECLINING_PATIENT + ': declined recall? The patient record is kept.',
  );
  await expect(page.getByTestId('appointment-toast')).toHaveText('Recorded declined recall for ' + DECLINING_PATIENT + '.');
  await expect(recallRow(DECLINING_PATIENT)).toHaveCount(0);
  await expect(recallRow(PERIO_PATIENT)).toHaveCount(1);
  assert.equal(await dueRow(DECLINING_PATIENT), undefined);
  assert.equal((await registration(tobiasId)).outreach_stop?.reason, 'declined_recall');

  await selectPatientByFind(DECLINING_PATIENT);
  await page.press('Escape');
});

test('l o w on a row whose patient was stopped elsewhere shows the server sentence and records nothing', async () => {
  await signIn(page);
  const perioId = await patientIdNamed(PERIO_PATIENT);
  const before = (await dueRow(PERIO_PATIENT))?.last_contact;
  await page.startKeyboardOnly();
  await openRecallList();
  await highlightRow(PERIO_PATIENT);
  await stopByApi(perioId, 'do_not_contact');
  const cursor = await page.fetchCursor();

  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await expect(page.getByTestId('menu-title')).toHaveText('Contact outcome');
  await page.press('w');
  await expect(page.getByTestId('appointment-toast')).toHaveText(
    'Outreach to ' + PERIO_PATIENT + ' is stopped: do not contact. Resume outreach first.',
  );
  const posts = await postsTo(cursor, '/recall-contacts');
  assert.equal(posts.length, 1);
  assert.equal(posts[0]?.status, 409);
  await resumeEveryone();
  assert.deepEqual((await dueRow(PERIO_PATIENT))?.last_contact, before);
});

test('W3-06: p o d asks first, removes the patient from the reactivation worklist and p d shows the reason, and p o c brings them back', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const today = await todayOnSchedule();
  const odetteId = await patientIdNamed(REACTIVATION_PATIENT);
  const listed = (await call<ReportPayload>('/api/reports/reactivation')).rows.map((row) => row.cells[0]);
  assert.deepEqual(listed, [REACTIVATION_ROW_NAME]);
  await page.startKeyboardOnly();
  await openRecallList();
  await expect(recallRow(REACTIVATION_PATIENT)).toHaveCount(1);

  await selectPatientByFind(REACTIVATION_PATIENT);
  const cancelCursor = await page.fetchCursor();
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Outreach');
  await page.press('d');
  await expect(page.getByTestId('menu-title')).toHaveText(STOP_TITLE);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(await postsTo(cancelCursor, '/outreach-stop'), []);
  assert.equal((await registration(odetteId)).outreach_stop, null);

  stopped.add(odetteId);
  const cursor = await page.fetchCursor();
  await chooseOutreach('d', stopSentence(REACTIVATION_PATIENT, 'deceased'), STOP_TITLE);
  await expect(await registrationToast()).toHaveText('Stopped outreach to ' + REACTIVATION_PATIENT + ': deceased.');
  assert.deepEqual(await postedReasons(cursor), ['deceased']);
  assert.deepEqual((await registration(odetteId)).outreach_stop, { reason: 'deceased', stopped_on: today });
  assert.equal(await dueRow(REACTIVATION_PATIENT), undefined);
  await expect(recallRow(REACTIVATION_PATIENT)).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'g', 'w', 'r']);
  await expect(page.getByTestId('report-title')).toHaveText('Reactivation');
  await expect(page.getByTestId('report-empty')).toBeVisible();
  await expect(page.getByTestId('report-row')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card-outreach')).toHaveText('Stopped \u00B7 Deceased \u00B7 ' + today);
  const label = await page.evalScript('document.querySelector(\'[data-testid="patient-card-outreach"]\').previousElementSibling.textContent');
  assert.equal(label.result, 'Outreach');
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'p', 'o']);
  await page.press('c');
  await confirmWithY(page, 'Resume outreach', 'Resume outreach to ' + REACTIVATION_PATIENT + '?');
  await expect(await registrationToast()).toHaveText('Resumed outreach to ' + REACTIVATION_PATIENT + '.');
  assert.deepEqual(await postedReasons(cursor), ['deceased', null]);
  assert.equal((await registration(odetteId)).outreach_stop, null);
  await expect(recallRow(REACTIVATION_PATIENT)).toHaveCount(1);

  await pressSequence(page, ['Control+Space', 'g', 'w', 'r']);
  await expect(page.getByTestId('report-title')).toHaveText('Reactivation');
  await expect(page.getByTestId('report-row')).toHaveCount(1);
  await expect(page.getByTestId('report-row').locator('td').first()).toHaveText(REACTIVATION_ROW_NAME);
  await page.press('Escape');
  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card-outreach')).toHaveText('\u2014');
});

test('W3-06: p o m and p o d are refused with the server sentence while a visit is booked and p o n is not', async () => {
  await signIn(page);
  const today = await todayOnSchedule();
  const last = 'Visit' + randomLetters();
  const name = 'Outreach ' + last;
  const patientId = await registerWithVisit('Outreach', last, shiftDate(today, 1));
  stopped.add(patientId);
  await page.startKeyboardOnly();

  await selectPatientByFind(name);
  const refusedCursor = await page.fetchCursor();
  await page.press('o');
  await page.press('m');
  await confirmWithY(page, STOP_TITLE, stopSentence(name, 'moved away'));
  await expect(await registrationToast()).toHaveText(name + ' has a visit booked. Cancel it first.');
  assert.equal((await registration(patientId)).outreach_stop, null);

  await chooseOutreach('d', stopSentence(name, 'deceased'), STOP_TITLE);
  await expect(await registrationToast()).toHaveText(name + ' has a visit booked. Cancel it first.');
  assert.deepEqual(await postedReasons(refusedCursor), ['moved', 'deceased']);
  assert.equal((await registration(patientId)).outreach_stop, null);

  await chooseOutreach('n', stopSentence(name, 'do not contact'), STOP_TITLE);
  await expect(await registrationToast()).toHaveText('Stopped outreach to ' + name + ': do not contact.');
  assert.deepEqual((await registration(patientId)).outreach_stop, { reason: 'do_not_contact', stopped_on: today });
  assert.deepEqual(await postedReasons(refusedCursor), ['moved', 'deceased', 'do_not_contact']);
});

test('p o r stops outreach for declined recall, a second stop and a resume of a patient not stopped show the server sentences', async () => {
  await signIn(page);
  const today = await todayOnSchedule();
  const patientId = await patientIdNamed(PERIO_PATIENT);
  stopped.add(patientId);
  await page.startKeyboardOnly();
  await selectPatientByFind(PERIO_PATIENT);
  const cursor = await page.fetchCursor();

  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Outreach');
  await page.press('c');
  await confirmWithY(page, 'Resume outreach', 'Resume outreach to ' + PERIO_PATIENT + '?');
  await expect(await registrationToast()).toHaveText('Outreach to ' + PERIO_PATIENT + ' is not stopped.');

  await chooseOutreach('r', stopSentence(PERIO_PATIENT, 'declined recall'), STOP_TITLE);
  await expect(await registrationToast()).toHaveText('Stopped outreach to ' + PERIO_PATIENT + ': declined recall.');
  assert.deepEqual((await registration(patientId)).outreach_stop, { reason: 'declined_recall', stopped_on: today });

  await chooseOutreach('r', stopSentence(PERIO_PATIENT, 'declined recall'), STOP_TITLE);
  await expect(await registrationToast()).toHaveText('Outreach to ' + PERIO_PATIENT + ' is already stopped: declined recall.');
  assert.deepEqual(await postedReasons(cursor), [null, 'declined_recall', 'declined_recall']);
  assert.deepEqual((await registration(patientId)).outreach_stop, { reason: 'declined_recall', stopped_on: today });
});

test('hygienist without patient.edit sees Outreach and Contact outcome dimmed naming patient.edit and pressing o sends no request', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  await page.startKeyboardOnly();
  await openRecallList();
  await highlightRow(PERIO_PATIENT);

  await pressSequence(page, ['Control+Space', 'l']);
  const outcome = page.getByTestId('menu-row-recall.outcome');
  await expect(outcome).toBeVisible();
  await expect(outcome).toHaveClass(/dimmed/);
  await expect(outcome).toContainText('Needs patient editing access');
  const recallCursor = await page.fetchCursor();
  await page.press('o');
  await untilRequestsSettle(page);
  const recallMenu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(recallMenu.getByRole('status')).toHaveText(PATIENT_EDIT_REFUSAL);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), recallCursor), []);
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);

  await selectPatientByFind(PERIO_PATIENT);
  const row = page.getByTestId('menu-row-patient.outreach');
  await expect(row).toBeVisible();
  await expect(row).toHaveClass(/dimmed/);
  await expect(row).toContainText('Needs patient editing access');
  const cursor = await page.fetchCursor();
  await page.press('o');
  await untilRequestsSettle(page);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('status')).toHaveText(PATIENT_EDIT_REFUSAL);
  assert.deepEqual(apiFetchesAfter(await page.fetchLog(), cursor), []);
});

async function stepThroughBookingFlow(): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Plan items for this visit');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('Enter');
  await expect(page.getByTestId('appointment-toast')).toContainText('Booked ' + REACTIVATION_PATIENT + '.');
}

async function contactBodies(cursor: number): Promise<unknown[]> {
  return (await postsTo(cursor, '/recall-contacts')).map((entry) => JSON.parse(entry.requestBody));
}

async function followUpCall(letter: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'f']);
  await expect(page.getByTestId('menu-title')).toHaveText('Follow-up call');
  await page.press(letter);
}

test('p f m records a treatment call that does not show on the recall row, and l b after a left message shows Booked', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const today = await todayOnSchedule();
  const odetteId = await patientIdNamed(REACTIVATION_PATIENT);
  assert.equal((await dueRow(REACTIVATION_PATIENT))?.last_contact, null);
  await page.startKeyboardOnly();
  await openRecallList();
  await selectPatientByFind(REACTIVATION_PATIENT);
  await expect(page.getByTestId('menu-row-patient.follow_up')).toContainText('Follow-up call\u2026');
  const treatmentCursor = await page.fetchCursor();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Follow-up call');
  await expect(page.getByTestId('command-menu')).toContainText('Declined treatment');
  await page.press('m');
  await expect(await registrationToast()).toHaveText('Recorded treatment follow-up: left message for ' + REACTIVATION_PATIENT + '.');
  const treatmentBodies = (await contactBodies(treatmentCursor)) as Array<{ outcome: string; purpose?: string }>;
  assert.deepEqual(
    treatmentBodies.map((body) => [body.outcome, body.purpose]),
    [['left_message', 'treatment']],
  );
  assert.equal((await dueRow(REACTIVATION_PATIENT))?.last_contact, null);

  await followUpCall('x');
  await expect(await registrationToast()).toHaveText('Recorded treatment follow-up: declined treatment for ' + REACTIVATION_PATIENT + '.');
  assert.equal((await registration(odetteId)).outreach_stop, null);
  assert.equal((await dueRow(REACTIVATION_PATIENT))?.last_contact, null);
  await pressSequence(page, ['Control+Space', 'l', 'c']);
  await expect(page.getByTestId('recall-list')).toHaveCount(0);
  await openRecallList();
  await expect(recallRow(REACTIVATION_PATIENT).getByTestId('recall-last-contact')).toHaveText('\u2014');

  await highlightRow(REACTIVATION_PATIENT);
  await pressSequence(page, ['Control+Space', 'l', 'o']);
  await page.press('m');
  await expect(page.getByTestId('appointment-toast')).toHaveText('Recorded left message for ' + REACTIVATION_PATIENT + '.');
  await expect(recallRow(REACTIVATION_PATIENT).getByTestId('recall-last-contact')).toHaveText('Left message ' + today);

  const cancelledCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'l', 'b']);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await untilRequestsSettle(page);
  assert.deepEqual(await contactBodies(cancelledCursor), []);

  const bookedCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'l', 'b']);
  await stepThroughBookingFlow();
  await expect(recallRow(REACTIVATION_PATIENT).getByTestId('recall-last-contact')).toHaveText('Booked ' + today);
  await expect(recallRow(REACTIVATION_PATIENT).getByTestId('recall-next-visit')).toHaveText(/^Booked \d{4}-\d{2}-\d{2} \d{2}:\d{2}$/);
  assert.deepEqual(await dueRow(REACTIVATION_PATIENT).then((row) => row?.last_contact), { contacted_on: today, outcome: 'booked' });
  const bookedBodies = (await contactBodies(bookedCursor)) as Array<{ outcome: string; purpose?: string }>;
  assert.deepEqual(
    bookedBodies.map((body) => [body.outcome, body.purpose]),
    [['booked', undefined]],
  );
  const log = await page.fetchLog();
  const bookingAt = log.findIndex((entry, index) => index >= bookedCursor && entry.method === 'POST' && entry.url.endsWith('/api/appointments'));
  const contactAt = log.findIndex((entry, index) => index >= bookedCursor && entry.method === 'POST' && entry.url.includes('/recall-contacts'));
  assert.ok(bookingAt !== -1 && contactAt > bookingAt, 'the booked outcome is posted after the booking');

  await stopByApi(odetteId, 'declined_recall');
  const declinedCursor = await page.fetchCursor();
  await followUpCall('w');
  await expect(await registrationToast()).toHaveText('Recorded treatment follow-up: will call for ' + REACTIVATION_PATIENT + '.');
  assert.equal((await postsTo(declinedCursor, '/recall-contacts'))[0]?.status, 200);
  assert.equal((await registration(odetteId)).outreach_stop?.reason, 'declined_recall');
});
