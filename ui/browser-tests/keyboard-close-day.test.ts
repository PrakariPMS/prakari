import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AppointmentPayload,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingOpeningsPayload,
  CancelledVisitPayload,
  DayBookPayload,
  OfficePayload,
  RegisteredPatientPayload,
  RegistrationPayload,
  ReportPayload,
} from '../src/lib/api/types.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  parseOpening,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';

const FROZEN_MORNING = '2031-06-10T15:00:00Z';
const TODAY = '2031-06-10';
const CLOSED_DAY = '2031-06-12';
const REASON = 'Staff training';
const HYGIENE_TYPE = 'Hygiene / recall';
const OFFICE_NAME = 'Riverbend';
const CONFIRM_SENTENCE = 'Close ' + OFFICE_NAME + ' on Thu, Jun 12, 2031 for ' + REASON + '? 3 booked visits stay until you move or cancel each.';
const SUMMARY = 'Closed ' + OFFICE_NAME + ' on Thu, Jun 12, 2031 for ' + REASON + '. 1 moved, 1 cancelled, 1 left on the call list.';
const WHY = 'Office closed: ' + REASON;
const REPORT_NAME = 'schedule_calls';
const PEOPLE = [
  { first: 'Cassia', last: 'Alderwood', phone: '5550142101' },
  { first: 'Dorian', last: 'Birchfield', phone: '5550142102' },
  { first: 'Elspeth', last: 'Cedarholm', phone: '5550142103' },
] as const;

const page = new Browser('prakari-keyboard-close-day', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

type Booked = { id: string; name: string; phone: string; range: string; start: string; type: string };

async function api<T>(path: string, body?: unknown): Promise<T> {
  const response = await pageJson(page, path, body === undefined ? undefined : { method: 'POST', body });
  assert.equal(response.ok, true, path + ' ' + response.status + ' ' + JSON.stringify(response.body));
  return response.body as T;
}

function clock(local: string): string {
  const hour = Number(local.slice(11, 13));
  const meridiem = hour < 12 ? 'AM' : 'PM';
  const shown = hour % 12 === 0 ? 12 : hour % 12;
  return shown + ':' + local.slice(14, 16) + ' ' + meridiem;
}

function rangeText(card: AppointmentPayload): string {
  const [from, fromMeridiem] = clock(card.starts_local).split(' ');
  const [to, toMeridiem] = clock(card.ends_local).split(' ');
  return fromMeridiem === toMeridiem ? from + '–' + to + ' ' + toMeridiem : from + ' ' + fromMeridiem + '–' + to + ' ' + toMeridiem;
}

async function dayBook(office: string, day: string): Promise<DayBookPayload> {
  return api<DayBookPayload>('/api/day-book?office_id=' + office + '&date=' + day);
}

async function callList(): Promise<ReportPayload> {
  return api<ReportPayload>('/api/reports/' + REPORT_NAME);
}

async function openings(office: string, typeId: string, patientId: string, minutes: number, day: string): Promise<BookingOpeningsPayload> {
  const search = new URLSearchParams({
    office_id: office,
    appointment_type_id: typeId,
    patient_id: patientId,
    minutes: String(minutes),
    from: day,
    through: day,
    provider: 'first_available',
  });
  return api<BookingOpeningsPayload>('/api/booking-openings?' + search.toString());
}

async function registerAndBook(office: string, type: BookingAppointmentTypePayload, which: 'first' | 'middle' | 'last', person: (typeof PEOPLE)[number]): Promise<Booked> {
  const registered = await api<RegisteredPatientPayload>('/api/patients', {
    idempotency_key: crypto.randomUUID(),
    home_office_id: office,
    person: { first_name: person.first, last_name: person.last, birth_date: '1985-03-02', mobile_phone: person.phone },
  });
  const minutes = type.default_minutes ?? 0;
  const slots = (await openings(office, type.id, registered.patient_id, minutes, CLOSED_DAY)).slots;
  const slot = which === 'first' ? slots[0] : which === 'last' ? slots[slots.length - 1] : slots[Math.floor(slots.length / 2)];
  assert.ok(slot, 'an opening on ' + CLOSED_DAY);
  const booked = await api<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: registered.patient_id,
    office_id: office,
    appointment_type_id: type.id,
    starts_local: slot.starts_local,
    minutes,
    operatory_id: slot.operatory_id,
    provider_id: slot.provider_id,
    exam_dentist_id: slot.exam_dentist_id,
  });
  const registration = await api<RegistrationPayload>('/api/patients/' + registered.patient_id + '/registration');
  assert.equal(registration.mobile_phone, person.phone);
  const card = (await dayBook(office, CLOSED_DAY)).appointments.find((entry) => entry.appointment_id === booked.appointment_id);
  assert.ok(card, 'the booked visit is on the closed day');
  return { id: booked.appointment_id, name: registration.display_name, phone: person.phone, range: rangeText(card), start: clock(card.starts_local), type: type.name };
}

function callLine(visit: Booked): string {
  return 'Jun 12, 2031 ' + visit.start;
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function shownDate(): Promise<string> {
  const date = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(date !== null && date !== '', 'the schedule shows no date');
  return date;
}

async function shownReportRows(): Promise<string[][]> {
  const read = await page.evalScript(
    'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent))',
  );
  return read.result as string[][];
}

async function openCallListByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 't', REPORT_KEY]);
  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', REPORT_NAME);
  await expect(page.getByTestId('report-title')).toHaveText('Schedule change call list');
}

const REPORT_KEY = 'z';

test('W2-11: s c lists 3 visits before closing, one is moved, one cancelled, one left on the call list', async () => {
  await page.timecop.freeze(FROZEN_MORNING);
  await openDayBook(page, DEMO_USERS.manager);
  assert.equal(await shownDate(), TODAY);
  const office = (await api<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
  const types = await api<BookingAppointmentTypePayload[]>('/api/appointment-types?office_id=' + office);
  const type = types.find((entry) => entry.name === HYGIENE_TYPE);
  assert.ok(type?.default_minutes, 'the hygiene type');
  const emergencyType = types.find((entry) => entry.is_emergency && entry.default_minutes !== null);
  assert.ok(emergencyType, 'the demo emergency type');
  const [first, middle, last] = [
    await registerAndBook(office, type, 'first', PEOPLE[0]),
    await registerAndBook(office, emergencyType, 'middle', PEOPLE[1]),
    await registerAndBook(office, type, 'last', PEOPLE[2]),
  ];
  const before = await dayBook(office, CLOSED_DAY);
  assert.notEqual(before.open_hours, null);
  assert.deepEqual(before.appointments.map((card) => card.appointment_id), [first.id, middle.id, last.id]);
  assert.deepEqual((await callList()).rows, []);
  const beforeCard = before.appointments[0];
  const openBefore = await openings(office, type.id, beforeCard?.patient_id ?? '', type.default_minutes, CLOSED_DAY);
  assert.ok(openBefore.slots.length > 0, 'openings on the day before it is closed');

  await page.reload();
  await page.startKeyboardOnly();
  await waitForFetch(page, 0, '/api/permissions');
  await untilRequestsSettle(page);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's', 'c']);
  await typeStep('Close which day', CLOSED_DAY);
  await typeStep('Why is the office closed', REASON);
  await expect(page.getByTestId('menu-title')).toHaveText(CONFIRM_SENTENCE);
  await expect(page.getByTestId('menu-note')).toHaveText(
    [first, middle, last].map((visit) => visit.range + ' ' + visit.name).join('; '),
  );
  assert.deepEqual(
    (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'),
    [],
  );
  assert.notEqual((await dayBook(office, CLOSED_DAY)).open_hours, null);

  await page.press('y');
  const closing = await waitForFetch(page, cursor, '/api/offices/' + office + '/closures', 'POST');
  assert.equal(closing.status, 200);
  const sent = JSON.parse(closing.requestBody) as { on: string; name: string };
  assert.deepEqual([sent.on, sent.name], [CLOSED_DAY, REASON]);

  await expect(page.getByTestId('menu-title')).toHaveText(first.range + ' ' + first.name + ', ' + first.type + ' (1 of 3)');
  const closed = await dayBook(office, CLOSED_DAY);
  assert.equal(closed.open_hours, null);
  assert.deepEqual(
    closed.appointments.map((card) => [card.appointment_id, card.status, card.starts_local]),
    before.appointments.map((card) => [card.appointment_id, 'scheduled', card.starts_local]),
  );
  assert.deepEqual((await openings(office, type.id, beforeCard?.patient_id ?? '', type.default_minutes, CLOSED_DAY)).slots, []);
  const listed = await callList();
  assert.deepEqual(
    listed.rows.map((row) => row.cells),
    [first, middle, last].map((visit) => [visit.name, visit.name, visit.phone, callLine(visit), null, WHY]),
  );

  await page.press('m');
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  const offered = (await page.locator('[data-testid^="menu-row-slot:"] .label').allTextContents()).map((label) => parseOpening(label).date);
  assert.ok(offered.length > 0, 'openings are offered to move to');
  assert.ok(offered.every((day) => day > CLOSED_DAY), 'no opening on or before the closed day: ' + offered.join(','));
  const moveCursor = await page.fetchCursor();
  await page.press('Enter');
  const moved = await waitForFetch(page, moveCursor, '/reschedule', 'POST');
  assert.equal(moved.status, 200);

  await expect(page.getByTestId('menu-title')).toHaveText(middle.range + ' ' + middle.name + ', ' + middle.type + ' (2 of 3)');
  const cancelCursor = await page.fetchCursor();
  await page.press('x');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel reason');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Cancel ' + middle.name + ' at ' + middle.range + ' (schedule conflict)?');
  await page.press('Enter');
  const cancelled = await waitForFetch(page, cancelCursor, '/api/appointments/' + middle.id + '/cancel', 'POST');
  assert.equal(cancelled.status, 200);
  assert.deepEqual(JSON.parse(cancelled.requestBody), { reason: 'schedule_conflict' });
  await expect(page.getByTestId('menu-title')).toHaveText('Next openings for ' + middle.name);
  await page.press('n');

  await expect(page.getByTestId('menu-title')).toHaveText(last.range + ' ' + last.name + ', ' + last.type + ' (3 of 3)');
  await page.press('l');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('appointment-toast')).toHaveText(SUMMARY);

  const after = await dayBook(office, CLOSED_DAY);
  assert.equal(after.open_hours, null);
  const statuses = new Map(after.appointments.map((card) => [card.appointment_id, card.status]));
  assert.equal(statuses.has(first.id), false);
  assert.equal(statuses.has(middle.id), false);
  assert.equal(statuses.get(last.id), 'scheduled');
  assert.ok((await api<CancelledVisitPayload[]>('/api/cancelled-visits')).some((row) => row.appointment_id === middle.id));
  const remaining = await callList();
  assert.deepEqual(
    remaining.rows.map((row) => row.cells),
    [[last.name, last.name, last.phone, callLine(last), null, WHY]],
  );

  await openCallListByKeys();
  assert.deepEqual(
    (await page.locator('[data-testid="report-column"]').allTextContents()).map((label) => label.trim()),
    ['Patient', 'Call', 'Phone', 'Visit', 'Was', 'Why'],
  );
  assert.deepEqual(await shownReportRows(), [[last.name, last.name, last.phone, callLine(last), '—', WHY]]);
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await page.press('[');
  while ((await shownDate()) !== CLOSED_DAY) await page.press('[');
  const leftVisit = (await dayBook(office, CLOSED_DAY)).appointments.find((card) => card.appointment_id === last.id);
  assert.ok(leftVisit);
  await selectVisitWithKeys(page, leftVisit);
  const moveLeftCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'm']);
  await expect(page.getByTestId('menu-title')).toHaveText('Opening');
  await page.press('Enter');
  const movedLeft = await waitForFetch(page, moveLeftCursor, '/reschedule', 'POST');
  assert.equal(movedLeft.status, 200);
  await untilRequestsSettle(page);
  assert.deepEqual((await callList()).rows, []);
  await openCallListByKeys();
  await expect(page.getByTestId('report-empty')).toBeVisible();
  assert.deepEqual(await shownReportRows(), []);
  await page.press('Escape');
});
