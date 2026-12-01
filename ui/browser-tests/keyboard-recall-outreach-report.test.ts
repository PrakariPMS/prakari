import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { BookedAppointmentPayload, BookingAppointmentTypePayload, BookingOpeningsPayload, LedgerPayload, OfficePayload, RegisteredPatientPayload, RegistrationPayload, ReportPayload, StaffPayload } from '../src/lib/api/types.ts';
import { formatCents } from '../src/lib/menu/ledger.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect, PERMISSIONS_PROBE } from './browser.ts';
import { waitForFetch } from './appointment-undo.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, parseOpening, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-recall-outreach-report', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const REPORT = 'recall_outreach';
const REPORT_PATH = '/api/reports/recall_outreach';
const STOPPED_QUERY = '?group_by=stopped';
const NO_VALUE = '—';
const UNCONTACTED_DUE = 'Tobias Marchetti';
const OLDER_CONTACT = 'Perrin Kessler';
const NEWER_CONTACT = 'Odette Brandvold';
const CONTACTED_COLUMNS = ['Patient', 'Due', 'Last contact', 'Outcome'];
const STOPPED_COLUMNS = ['Patient', 'Reason', 'Stopped', 'Last visit'];
const OTHER_OFFICE = '01JD00000000000000000000ZZ';
const DAYS_BEFORE_TODAY = 3;
const STOPPED_DAY = '2031-06-10';
const MORNING = 'T15:00:00Z';
const NOON_CHICAGO_UTC = 'T18:00:00Z';
const RECALL_INTERVAL_MONTHS = 6;

type Json<T> = { status: number; body: T };
type DueEntry = { patient_id: string; patient_name: string; last_trigger_date: string };
type ShownReport = { rows: Array<{ key: string; cells: string[] }>; columns: string[]; subtitle: string };

async function sessionFor(userId: string): Promise<string> {
  const response = await page.request('/api/session', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ user_id: userId }),
  });
  assert.equal(response.ok, true);
  const pair = response.headers.getSetCookie()[0]?.split(';')[0];
  assert.ok(pair);
  return pair;
}

async function asUser<T>(cookie: string, path: string, body?: unknown): Promise<Json<T>> {
  const response = await page.request(path, {
    method: body === undefined ? 'GET' : 'POST',
    headers: { cookie, 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return { status: response.status, body: (await response.json()) as T };
}

async function frontDeskCall<T>(path: string, body?: unknown): Promise<T> {
  const response = await asUser<T>(await sessionFor(DEMO_USERS.frontDesk), path, body);
  assert.ok(response.status === 200 || response.status === 201, path + ' ' + response.status + ' ' + JSON.stringify(response.body));
  return response.body;
}

async function dueEntries(): Promise<DueEntry[]> {
  return frontDeskCall<DueEntry[]>('/api/recall/due');
}

async function patientIdNamed(name: string): Promise<string> {
  const people = await frontDeskCall<Array<{ display_name: string; patient_id: string | null }>>('/api/people?q=' + encodeURIComponent(name));
  const found = people.find((person) => person.display_name === name)?.patient_id;
  assert.ok(found, 'no patient named ' + name);
  return found;
}

async function recordContact(patientId: string, outcome: string): Promise<void> {
  await frontDeskCall('/api/patients/' + patientId + '/recall-contacts', { idempotency_key: crypto.randomUUID(), outcome });
}

async function setStop(patientId: string, reason: string | null): Promise<void> {
  await frontDeskCall('/api/patients/' + patientId + '/outreach-stop', { idempotency_key: crypto.randomUUID(), reason });
}

async function resumeAll(patientIds: readonly string[]): Promise<void> {
  for (const patientId of patientIds) {
    const registration = await frontDeskCall<{ outreach_stop: unknown }>('/api/patients/' + patientId + '/registration');
    if (registration.outreach_stop !== null) await setStop(patientId, null);
  }
}

async function registerPayload(first: string): Promise<RegisteredPatientPayload> {
  const offices = await frontDeskCall<OfficePayload[]>('/api/offices');
  const last = 'Outreach' + Array.from({ length: 8 }, () => String.fromCharCode(97 + Math.floor(Math.random() * 26))).join('');
  return frontDeskCall<RegisteredPatientPayload>('/api/patients', {
    idempotency_key: crypto.randomUUID(),
    home_office_id: offices[0]?.id ?? '',
    person: { first_name: first, last_name: last, birth_date: '1980-04-05' },
  });
}

async function registerPatient(first: string): Promise<string> {
  return (await registerPayload(first)).patient_id;
}

function addMonths(date: string, months: number): string {
  const [year, month, day] = date.split('-').map(Number);
  const first = new Date(Date.UTC(year, month - 1 + months, 1));
  const lastDay = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0)).getUTCDate();
  return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), Math.min(day, lastDay))).toISOString().slice(0, 10);
}

function daysBefore(date: string, days: number): string {
  return new Date(Date.parse(date + 'T00:00:00Z') - days * 86_400_000).toISOString().slice(0, 10);
}

async function dueDateOf(name: string): Promise<string> {
  const entry = (await dueEntries()).find((candidate) => candidate.patient_name === name);
  assert.ok(entry, name + ' is not due');
  return addMonths(entry.last_trigger_date, RECALL_INTERVAL_MONTHS);
}

async function visitType(office: string): Promise<{ id: string; minutes: number }> {
  const types = await frontDeskCall<BookingAppointmentTypePayload[]>('/api/appointment-types?office_id=' + office);
  const found = types
    .filter((type) => !type.is_emergency && type.default_minutes !== null)
    .sort((left, right) => (left.default_minutes ?? 0) - (right.default_minutes ?? 0))[0];
  assert.ok(found?.default_minutes, 'a bookable non-emergency appointment type');
  return { id: found.id, minutes: found.default_minutes };
}

async function bookOn(patientId: string, day: string): Promise<BookedAppointmentPayload> {
  const office = (await frontDeskCall<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
  const type = await visitType(office);
  const query = new URLSearchParams({
    office_id: office,
    appointment_type_id: type.id,
    patient_id: patientId,
    minutes: String(type.minutes),
    from: day,
    through: day,
    provider: 'first_available',
  });
  const openings = await frontDeskCall<BookingOpeningsPayload>('/api/booking-openings?' + query.toString());
  const slot = openings.slots[0];
  assert.ok(slot, 'an opening on ' + day);
  return frontDeskCall<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: patientId,
    office_id: office,
    appointment_type_id: type.id,
    starts_local: slot.starts_local,
    minutes: type.minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
  });
}

async function checkedOut(patientId: string, day: string, undoVisits: Array<() => Promise<void>>): Promise<void> {
  const booked = await bookOn(patientId, day);
  const undoStep = (eventId: string) => async () => {
    await frontDeskCall('/api/appointments/' + booked.appointment_id + '/undo', { event_id: eventId });
  };
  undoVisits.push(undoStep(booked.event_id));
  for (const step of ['arrive', 'seat', 'check-out']) {
    const done = await frontDeskCall<{ event_id: string }>('/api/appointments/' + booked.appointment_id + '/' + step, {});
    undoVisits.push(undoStep(done.event_id));
  }
}

async function read<T>(script: string): Promise<T> {
  return (await page.evalScript(script)).result as T;
}

async function shownReport(): Promise<ShownReport> {
  const rows = await read<ShownReport['rows']>(
    'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => ({ key: row.getAttribute(\'data-key\'), cells: Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent) }))',
  );
  const columns = await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents();
  const subtitle = (await page.locator('[data-testid="report-subtitle"]').allTextContents())[0] ?? '';
  return { rows, columns, subtitle };
}

async function signInManager(): Promise<string> {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  return (await liveBook(page)).date;
}

async function openReportByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-recall_outreach')).toContainText('Recall outreach');
  await expect(page.getByTestId('menu-row-recall_outreach').locator('.key')).toHaveText('k');
  await page.press('k');
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', REPORT);
  await expect(page.getByTestId('report-title')).toHaveText('Recall outreach');
}

async function closeReport(): Promise<void> {
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);
}

async function chooseStoppedView(): Promise<void> {
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await expect(page.getByTestId('menu-title')).toHaveText('Group by');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.getByTestId('report-subtitle')).toHaveText('Outreach stopped');
}

async function auditRowsOf(patientId: string): Promise<unknown[]> {
  const audit = await asUser<ReportPayload>(await sessionFor(DEMO_USERS.owner), '/api/reports/patient_audit?patient_id=' + patientId);
  assert.equal(audit.status, 200);
  return audit.body.rows.map((row) => [row.cells[2], row.cells[3], row.cells[7], row.cells[8]]).filter((cells) => cells[0] === REPORT);
}

const SHOWN_ONCE = [[REPORT, 'patient', 'success', null]];

test('the contacted view lists due patients with a contact, oldest contact first, leaves out a due patient with no contact and one whose outreach stopped, and audits exactly the listed patients', async () => {
  const today = await signInManager();
  const older = daysBefore(today, DAYS_BEFORE_TODAY);
  const perrinId = await patientIdNamed(OLDER_CONTACT);
  const odetteId = await patientIdNamed(NEWER_CONTACT);
  const tobiasId = await patientIdNamed(UNCONTACTED_DUE);
  const perrinDue = await dueDateOf(OLDER_CONTACT);
  const odetteDue = await dueDateOf(NEWER_CONTACT);
  try {
    await page.timecop.freeze(older + NOON_CHICAGO_UTC);
    await recordContact(perrinId, 'will_call');
    await page.timecop.reset();
    await recordContact(odetteId, 'left_message');
    await recordContact(odetteId, 'no_answer');
    await setStop(perrinId, 'do_not_contact');

    await openReportByKeys();
    const whileStopped = await shownReport();
    assert.deepEqual(whileStopped.columns, CONTACTED_COLUMNS);
    assert.equal(whileStopped.subtitle, '');
    assert.deepEqual(whileStopped.rows, [
      { key: odetteId, cells: [NEWER_CONTACT, shortDate(odetteDue), shortDate(today), 'No answer'] },
    ]);
    await closeReport();
    assert.deepEqual(await auditRowsOf(odetteId), SHOWN_ONCE);
    assert.deepEqual(await auditRowsOf(perrinId), []);
    assert.deepEqual(await auditRowsOf(tobiasId), []);

    await setStop(perrinId, null);
    await openReportByKeys();
    const resumed = await shownReport();
    assert.deepEqual(resumed.rows, [
      { key: perrinId, cells: [OLDER_CONTACT, shortDate(perrinDue), shortDate(older), 'Will call'] },
      { key: odetteId, cells: [NEWER_CONTACT, shortDate(odetteDue), shortDate(today), 'No answer'] },
    ]);
    await closeReport();
    assert.deepEqual(await auditRowsOf(perrinId), SHOWN_ONCE);
    assert.deepEqual(await auditRowsOf(tobiasId), []);
  } finally {
    await resumeAll([perrinId, odetteId, tobiasId]);
  }
});

test('the stopped view lists each of the four reasons with its label, the day it stopped and the last completed visit, and audits each listed patient', async () => {
  await page.timecop.freeze(STOPPED_DAY + MORNING);
  const today = await signInManager();
  assert.equal(today, STOPPED_DAY);
  const movedId = await registerPatient('Aaron');
  const deceasedId = await registerPatient('Bea');
  const notContactId = await registerPatient('Cora');
  const declinedId = await registerPatient('Dana');
  const stoppedIds = [movedId, deceasedId, notContactId, declinedId];
  const undoVisits: Array<() => Promise<void>> = [];
  try {
    await checkedOut(notContactId, today, undoVisits);
    await checkedOut(declinedId, today, undoVisits);
    await setStop(movedId, 'moved');
    await setStop(deceasedId, 'deceased');
    await setStop(notContactId, 'do_not_contact');
    await recordContact(declinedId, 'declined');

    await openReportByKeys();
    await chooseStoppedView();
    const shown = await shownReport();
    assert.deepEqual(shown.columns, STOPPED_COLUMNS);
    assert.deepEqual(shown.rows.map((row) => row.key), stoppedIds);
    assert.deepEqual(
      shown.rows.map((row) => [row.cells[0]?.split(' ')[0], ...row.cells.slice(1)]),
      [
        ['Aaron', 'Moved away', shortDate(today), NO_VALUE],
        ['Bea', 'Deceased', shortDate(today), NO_VALUE],
        ['Cora', 'Do not contact', shortDate(today), shortDate(today)],
        ['Dana', 'Declined recall', shortDate(today), shortDate(today)],
      ],
    );

    await page.press('f');
    await page.press('x');
    await expect(page.getByTestId('report-subtitle')).toHaveCount(0);
    assert.deepEqual((await shownReport()).columns, CONTACTED_COLUMNS);
    await closeReport();

    for (const patientId of stoppedIds) assert.deepEqual(await auditRowsOf(patientId), SHOWN_ONCE);
  } finally {
    await resumeAll(stoppedIds);
    for (const undo of undoVisits.reverse()) await undo();
  }
});

test('office narrowing keeps a held office and drops another office in both views', async () => {
  await signInManager();
  const odetteId = await patientIdNamed(NEWER_CONTACT);
  const perrinId = await patientIdNamed(OLDER_CONTACT);
  const tobiasId = await patientIdNamed(UNCONTACTED_DUE);
  const officeId = (await liveBook(page)).office_id;
  try {
    await recordContact(odetteId, 'will_call');
    await setStop(perrinId, 'do_not_contact');
    const manager = await sessionFor(DEMO_USERS.manager);
    const keys = async (query: string): Promise<string[]> => {
      const response = await asUser<ReportPayload>(manager, REPORT_PATH + query);
      assert.equal(response.status, 200, JSON.stringify(response.body));
      return response.body.rows.map((row) => row.key);
    };
    const contacted = await keys('');
    assert.ok(contacted.includes(odetteId));
    assert.ok(!contacted.includes(tobiasId));
    assert.deepEqual(await keys('?office_id=' + officeId), contacted);
    assert.deepEqual(await keys('?office_id=' + OTHER_OFFICE), []);
    const stopped = await keys(STOPPED_QUERY);
    assert.ok(stopped.includes(perrinId));
    assert.deepEqual(await keys(STOPPED_QUERY + '&office_id=' + officeId), stopped);
    assert.deepEqual(await keys(STOPPED_QUERY + '&office_id=' + OTHER_OFFICE), []);
  } finally {
    await resumeAll([perrinId, odetteId]);
  }
});

test('a role without schedule.view is not offered Recall outreach and is refused its report, and the office manager is offered it on key k', async () => {
  await signInManager();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-recall_outreach')).toContainText('Recall outreach');
  await expect(page.getByTestId('menu-row-recall_outreach').locator('.key')).toHaveText('k');
  await page.press('Escape');
  await page.endKeyboardOnly();

  await page.signInAs(DEMO_USERS.outsideAccountant);
  await page.open('/');
  await page.waitUntilAll([PERMISSIONS_PROBE], 'loaded permissions without schedule.view');
  await page.startKeyboardOnly();
  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-new_patients')).toContainText('New patients');
  await expect(page.getByTestId('menu-row-recall_outreach')).toHaveCount(0);
  const accountant = await sessionFor(DEMO_USERS.outsideAccountant);
  const index = await asUser<Array<{ name: string }>>(accountant, '/api/reports');
  assert.equal(index.body.some((entry) => entry.name === REPORT), false);
  assert.equal((await asUser(accountant, REPORT_PATH)).status, 404);
  assert.equal((await asUser(accountant, REPORT_PATH + STOPPED_QUERY)).status, 404);
});

const WALK_PROPHY = 'DEMO-PROPHY';
const MONTHS_SINCE_PROPHY = 7;
const WALK_CROWN = 'DEMO-CRN';
const WALK_TOOTH = '14';
const THIS_MONTH_KEY = 'm';
const EFFECTIVENESS_KEY = 'e';
const USER_FILTER_KEY = 'u';
const EFFECTIVENESS_COLUMNS = ['Calls about', 'Contacted', 'Scheduled', 'Completed', 'Production'];
const DRILL_COLUMNS = ['Patient', 'First contact', 'Contacted by', 'Last outcome', 'Booked on', 'Visit', 'Status', 'Production'];
const RECALL_KEY = 'recall';
const TREATMENT_KEY = 'treatment';
const EFFECTIVENESS_TERMS = ['Contacted', 'Scheduled', 'Completed', 'Production', 'Booked outcome', 'Two staff members'];

type Figures = { contacted: number; scheduled: number; completed: number; cents: number };
type Effectiveness = { subtitle: string; recall: Figures; treatment: Figures; total: Figures };

function monthOf(day: string): { from: string; to: string } {
  const [year, month] = day.split('-').map(Number);
  const last = new Date(Date.UTC(year, month, 0)).getUTCDate();
  const prefix = day.slice(0, 8);
  return { from: prefix + '01', to: prefix + String(last).padStart(2, '0') };
}

function figuresOf(cells: readonly string[]): Figures {
  const dollars = /^\$(\d+)\.(\d{2})$/.exec(cells[4] ?? '');
  assert.ok(dollars, 'not a dollar amount: ' + cells[4]);
  return {
    contacted: Number(cells[1]),
    scheduled: Number(cells[2]),
    completed: Number(cells[3]),
    cents: Number(dollars[1]) * 100 + Number(dollars[2]),
  };
}

function difference(after: Figures, before: Figures): Figures {
  return {
    contacted: after.contacted - before.contacted,
    scheduled: after.scheduled - before.scheduled,
    completed: after.completed - before.completed,
    cents: after.cents - before.cents,
  };
}

function changes(contacted: number, scheduled: number, completed: number, cents: number): Figures {
  return { contacted, scheduled, completed, cents };
}

type Staff = { key: string; name: string };

async function readEffectiveness(periodText: string, staff: Staff | null): Promise<Effectiveness> {
  await openReportByKeys();
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Filter');
  await page.press('g');
  await page.press(EFFECTIVENESS_KEY);
  await expect(page.getByTestId('report-subtitle')).toContainText('Effectiveness');
  await page.press('t');
  await expect(page.getByTestId('menu-title')).toHaveText('Period');
  await page.press(THIS_MONTH_KEY);
  await expect(page.getByTestId('report-subtitle')).toHaveText(periodText + ' · Effectiveness');
  if (staff !== null) {
    await page.press('f');
    await page.press(USER_FILTER_KEY);
    await expect(page.getByTestId('menu-title')).toHaveText('User');
    await page.press(staff.key);
    await expect(page.getByTestId('report-subtitle')).toHaveText(periodText + ' · Effectiveness · ' + staff.name);
  }
  const shown = await shownReport();
  assert.deepEqual(shown.columns, EFFECTIVENESS_COLUMNS);
  assert.deepEqual(shown.rows.map((row) => row.key), [RECALL_KEY, TREATMENT_KEY]);
  assert.deepEqual(shown.rows.map((row) => row.cells[0]), ['Overdue for hygiene', 'Unscheduled treatment']);
  const totals = await read<string[]>(
    'Array.from(document.querySelectorAll(\'[data-testid="report-totals"] td\')).map((cell) => cell.textContent)',
  );
  assert.equal(totals[0], 'Total');
  const [recall, treatment] = shown.rows.map((row) => figuresOf(row.cells));
  assert.ok(recall && treatment);
  const terms = await page.locator('[data-testid="report-definitions"] dt').allTextContents();
  assert.deepEqual(terms, EFFECTIVENESS_TERMS);
  await closeReport();
  return { subtitle: shown.subtitle, recall, treatment, total: figuresOf(totals) };
}

async function highlightDueRow(name: string): Promise<void> {
  const names = (await dueEntries()).map((entry) => entry.patient_name);
  const wanted = names.indexOf(name);
  assert.notEqual(wanted, -1, name + ' is not due');
  const shown = await page.locator('[data-testid="recall-row"][data-highlighted="true"]').attribute('data-patient');
  const from = names.indexOf(shown ?? '');
  assert.notEqual(from, -1, 'no highlighted recall row');
  for (let step = from; step !== wanted; step += wanted > from ? 1 : -1) await page.press(wanted > from ? 'j' : 'k');
  await expect(page.locator('[data-testid="recall-row"][data-patient="' + name + '"]')).toHaveAttribute('data-highlighted', 'true');
}

async function selectPatientByFind(name: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, name);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toContainText(name);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(name);
}

async function followUpLeftMessage(name: string): Promise<void> {
  await selectPatientByFind(name);
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Follow-up call');
  await page.press('m');
  await expect(page.getByTestId('registration-toast')).toHaveText('Recorded treatment follow-up: left message for ' + name + '.');
}

async function bookFromRecallList(name: string, undoVisits: Array<() => Promise<void>>): Promise<string> {
  await pressSequence(page, ['Control+Space', 'l', 'b']);
  await expect(page.getByTestId('menu-title')).toHaveText('Appointment type');
  await page.press('h');
  await expect(page.getByTestId('menu-title')).toHaveText('Provider');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Dentist exam');
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Length');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(/^(Plan items for this visit|Opening)$/);
  if ((await page.getByTestId('menu-title').allTextContents())[0] === 'Plan items for this visit') await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await expect(page.locator('[data-testid^="menu-row-slot:"]').first()).toBeVisible();
  const first = (await page.locator('[data-testid^="menu-row-slot:"] .label').allTextContents())[0];
  const opening = parseOpening(first ?? '');
  const cursor = await page.fetchCursor();
  await page.press('Enter');
  const written = await waitForFetch(page, cursor, '/api/appointments', 'POST');
  const booked = JSON.parse(written.responseBody) as { appointment_id: string; event_id: string };
  undoVisits.push(async () => {
    const undone = await pageJson(page, '/api/appointments/' + booked.appointment_id + '/undo', { method: 'POST', body: { event_id: booked.event_id } });
    assert.equal(undone.ok, true, JSON.stringify(undone.body));
  });
  await expect(page.getByTestId('appointment-toast')).toContainText('Booked ' + name + '.');
  return opening.date;
}

async function stageDueRecallPatient(today: string): Promise<{ patientId: string; name: string }> {
  const patient = await registerPayload('Rina');
  const offices = await frontDeskCall<OfficePayload[]>('/api/offices');
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(clinician, '/api/charts/' + patient.chart_id + '/procedure-codes');
  const prophy = catalog.body.codes.find((entry) => entry.code === WALK_PROPHY);
  assert.ok(prophy, 'no ' + WALK_PROPHY + ' in the demo');
  const recorded = await asUser<unknown>(clinician, '/api/charts/' + patient.chart_id + '/commands', {
    idempotency_key: crypto.randomUUID(),
    commands: [
      {
        command: 'record_completed_procedure',
        input: {
          chart_id: patient.chart_id,
          procedure_code_id: prophy.id,
          service_date: addMonths(today, -MONTHS_SINCE_PROPHY),
          provider_id: DENTIST_ID,
          office_id: offices[0]?.id ?? '',
          target: { numbering_system: null, tooth: null, surfaces: null, region_kind: 'whole_mouth', region: null },
          plan_item_id: null,
          material: null,
          alloy: null,
        },
      },
    ],
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  const name = (await frontDeskCall<RegistrationPayload>('/api/patients/' + patient.patient_id + '/registration')).display_name;
  return { patientId: patient.patient_id, name };
}

async function stageCompletedCrown(patient: RegisteredPatientPayload, day: string): Promise<number> {
  const offices = await frontDeskCall<OfficePayload[]>('/api/offices');
  const clinician = await sessionFor(DEMO_USERS.clinician);
  const billing = await sessionFor(DEMO_USERS.billing);
  const catalog = await asUser<{ codes: Array<{ id: string; code: string }> }>(clinician, '/api/charts/' + patient.chart_id + '/procedure-codes');
  const crown = catalog.body.codes.find((entry) => entry.code === WALK_CROWN);
  assert.ok(crown, 'no ' + WALK_CROWN + ' in the demo');
  const recorded = await asUser<unknown>(clinician, '/api/charts/' + patient.chart_id + '/commands', {
    idempotency_key: crypto.randomUUID(),
    commands: [
      {
        command: 'record_completed_procedure',
        input: {
          chart_id: patient.chart_id,
          procedure_code_id: crown.id,
          service_date: day,
          provider_id: DENTIST_ID,
          office_id: offices[0]?.id ?? '',
          target: { numbering_system: 'universal', tooth: WALK_TOOTH, surfaces: null, region_kind: null, region: null },
          plan_item_id: null,
          material: null,
          alloy: null,
        },
      },
    ],
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));
  const ledger = await asUser<LedgerPayload>(billing, '/api/patients/' + patient.patient_id + '/ledger');
  const fee = ledger.body.uncharged[0]?.fee_cents ?? null;
  assert.ok(fee !== null && fee > 0, 'the crown has a fee');
  const charged = await asUser<unknown>(billing, '/api/patients/' + patient.patient_id + '/charges', {
    idempotency_key: crypto.randomUUID(),
    procedure_ids: ledger.body.uncharged.map((procedure) => procedure.procedure_id),
  });
  assert.equal(charged.status, 200, JSON.stringify(charged.body));
  return fee;
}

test('the effectiveness view counts recall and treatment calls against the visits booked and completed and the production that followed, for every caller and for one staff member', async () => {
  await page.timecop.freeze(STOPPED_DAY + MORNING);
  const today = await signInManager();
  assert.equal(today, STOPPED_DAY);
  const staff = await frontDeskCall<StaffPayload[]>('/api/staff');
  const managerAt = staff.findIndex((member) => member.id === DEMO_USERS.manager);
  const otherAt = staff.findIndex((member) => member.id === DEMO_USERS.frontDesk);
  assert.ok(managerAt !== -1 && managerAt < 9 && otherAt !== -1 && otherAt < 9, 'both callers are numbered staff');
  const managerName = staff[managerAt]?.name ?? '';
  const otherName = staff[otherAt]?.name ?? '';
  const month = monthOf(today);
  const periodText = shortDate(month.from) + ' to ' + shortDate(month.to);
  const rina = await stageDueRecallPatient(today);
  const tessa = await registerPayload('Tessa');
  const tessaName = (await frontDeskCall<RegistrationPayload>('/api/patients/' + tessa.patient_id + '/registration')).display_name;
  const undoVisits: Array<() => Promise<void>> = [];
  try {
    const manager = { key: String(managerAt + 1), name: managerName };
    const other = { key: String(otherAt + 1), name: otherName };
    const everyoneBefore = await readEffectiveness(periodText, null);
    const managerBefore = await readEffectiveness(periodText, manager);
    const otherBefore = await readEffectiveness(periodText, other);

    await pressSequence(page, ['Control+Space', 'g', 'r']);
    await expect(page.getByTestId('recall-list')).toBeVisible();
    await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
    await highlightDueRow(rina.name);
    await pressSequence(page, ['Control+Space', 'l', 'o']);
    await page.press('m');
    await expect(page.getByTestId('appointment-toast')).toHaveText('Recorded left message for ' + rina.name + '.');
    await expect(page.locator('[data-testid="recall-row"][data-patient="' + rina.name + '"] [data-testid="recall-last-contact"]')).toHaveText('Left message ' + today);
    const visitDay = await bookFromRecallList(rina.name, undoVisits);
    await expect(page.locator('[data-testid="recall-row"][data-patient="' + rina.name + '"] [data-testid="recall-last-contact"]')).toHaveText('Booked ' + today);
    await followUpLeftMessage(rina.name);
    await followUpLeftMessage(tessaName);
    await pressSequence(page, ['Control+Space', 'l', 'c']);
    await expect(page.getByTestId('recall-list')).toHaveCount(0);
    await checkedOut(tessa.patient_id, today, undoVisits);
    const crownCents = await stageCompletedCrown(tessa, today);

    const everyoneAfter = await readEffectiveness(periodText, null);
    const managerAfter = await readEffectiveness(periodText, manager);
    const otherAfter = await readEffectiveness(periodText, other);
    const everyone = [everyoneAfter, managerAfter];
    const befores = [everyoneBefore, managerBefore];
    for (const [index, after] of everyone.entries()) {
      const before = befores[index];
      assert.ok(before);
      assert.deepEqual(difference(after.recall, before.recall), changes(1, 1, 0, 0));
      assert.deepEqual(difference(after.treatment, before.treatment), changes(2, 2, 1, crownCents));
      assert.deepEqual(difference(after.total, before.total), changes(2, 2, 1, crownCents));
    }
    assert.deepEqual(difference(otherAfter.recall, otherBefore.recall), changes(0, 0, 0, 0));
    assert.deepEqual(difference(otherAfter.treatment, otherBefore.treatment), changes(0, 0, 0, 0));
    assert.deepEqual(difference(otherAfter.total, otherBefore.total), changes(0, 0, 0, 0));

    await openReportByKeys();
    await page.press('f');
    await page.press('g');
    await page.press(EFFECTIVENESS_KEY);
    await expect(page.getByTestId('report-subtitle')).toContainText('Effectiveness');
    await page.press('t');
    await expect(page.getByTestId('menu-title')).toHaveText('Period');
    await page.press(THIS_MONTH_KEY);
    await expect(page.getByTestId('report-subtitle')).toHaveText(periodText + ' · Effectiveness');
    await page.press('Enter');
    await expect(page.getByTestId('report-title')).toHaveText('Recall outreach · Overdue for hygiene');
    const recallDrill = await shownReport();
    assert.deepEqual(recallDrill.columns, DRILL_COLUMNS);
    const walked = recallDrill.rows.find((row) => row.cells[0] === rina.name);
    assert.deepEqual(walked?.cells, [rina.name, shortDate(today), managerName, 'Booked', shortDate(today), shortDate(visitDay), 'Scheduled', '$0.00']);
    await page.press('Backspace');
    await expect(page.getByTestId('report-title')).toHaveText('Recall outreach');
    await page.press('j');
    await page.press('Enter');
    await expect(page.getByTestId('report-title')).toHaveText('Recall outreach · Unscheduled treatment');
    const treatmentDrill = await shownReport();
    const tessaRow = treatmentDrill.rows.find((row) => row.cells[0] === tessaName);
    assert.deepEqual(tessaRow?.cells, [tessaName, shortDate(today), managerName, 'Left message', shortDate(today), shortDate(today), 'Completed', formatCents(crownCents)]);
    const treatedRina = treatmentDrill.rows.find((row) => row.cells[0] === rina.name);
    assert.deepEqual(treatedRina?.cells, [rina.name, shortDate(today), managerName, 'Left message', shortDate(today), shortDate(visitDay), 'Scheduled', '$0.00']);
    await closeReport();
  } finally {
    for (const undo of undoVisits.reverse()) await undo();
  }
});
