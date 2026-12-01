import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  AppointmentPayload,
  BookedAppointmentPayload,
  BookingAppointmentTypePayload,
  BookingProvidersPayload,
  ChartSummaryPayload,
  DayBookPayload,
  OfficePayload,
  ProcedureCodeCatalogPayload,
  RegisteredPatientPayload,
  RegistrationPayload,
  ReportPayload,
  ShiftedDayPayload,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import {
  bindKeyboardTests,
  liveBook,
  pressSequence,
  selectVisitWithKeys,
  typeIntoFocused,
  untilRequestsSettle,
} from './keyboard.ts';

const FROZEN_MORNING = '2031-06-10T15:00:00Z';
const CROWN_TYPE = 'Crown / endo';
const CROWN_CODE = 'DEMO-CRN';
const LEAD_DENTIST = 'Dr. Naomi Abernathy';
const COLLEAGUE = 'Hannah Brooks, RDH';
const ANY_TYPE = 'Restorative';
const MINUTES_PROMPT = 'Minutes behind (5 to 120, in steps of 5)';
const UNTIL_PROMPT = 'Move visits that start before';
const REPORT_NAME = 'schedule_calls';
const REPORT_KEY = 'z';
const MOVED_WHY = 'Moved 25 min';
const LATE = 25;

const page = new Browser('prakari-keyboard-provider-late', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
let probes = 0;

type Person = { patientId: string; chartId: string; name: string; phone: string };
type Visit = Person & { id: string; day: string; start: string; end: string; items: string[] };
type Cast = { office: string; type: BookingAppointmentTypePayload; anyType: BookingAppointmentTypePayload; lead: string; other: string; chairs: Map<string, string> };

async function api<T>(path: string, body?: unknown): Promise<T> {
  const response = await pageJson(page, path, body === undefined ? undefined : { method: 'POST', body });
  assert.equal(response.ok, true, path + ' ' + response.status + ' ' + JSON.stringify(response.body));
  return response.body as T;
}

async function apiAs<T>(token: string, path: string, body?: unknown): Promise<T> {
  const response = await page.request(path, {
    method: body === undefined ? 'GET' : 'POST',
    headers: { cookie: 'session=' + token, 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  assert.equal(response.ok, true, path + ' ' + response.status + ' ' + text);
  return (text === '' ? null : JSON.parse(text)) as T;
}

function clock(local: string): string {
  const hour = Number(local.slice(11, 13));
  const meridiem = hour < 12 ? 'AM' : 'PM';
  const shown = hour % 12 === 0 ? 12 : hour % 12;
  return shown + ':' + local.slice(14, 16) + ' ' + meridiem;
}

function rangeText(start: string, end: string): string {
  const [from, fromMeridiem] = clock(start).split(' ');
  const [to, toMeridiem] = clock(end).split(' ');
  return fromMeridiem === toMeridiem ? from + '–' + to + ' ' + toMeridiem : from + ' ' + fromMeridiem + '–' + to + ' ' + toMeridiem;
}

function at(day: string, time: string): string {
  return day + 'T' + time + ':00';
}

function callLine(local: string): string {
  const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  return months[Number(local.slice(5, 7)) - 1] + ' ' + Number(local.slice(8, 10)) + ', ' + local.slice(0, 4) + ' ' + clock(local);
}

async function cast(): Promise<Cast> {
  const office = (await api<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
  const types = await api<BookingAppointmentTypePayload[]>('/api/appointment-types?office_id=' + office);
  const type = types.find((entry) => entry.name === CROWN_TYPE);
  assert.ok(type, 'the crown visit type');
  const book = await api<DayBookPayload>('/api/day-book?office_id=' + office + '&date=2031-06-12');
  const chairs = new Map(book.operatories.map((operatory) => [operatory.name, operatory.id]));
  probes += 1;
  const probe = await register('Probe', 'Cast' + probes, '555019' + String(probes).padStart(4, '0'));
  const anyType = types.find((entry) => entry.name === ANY_TYPE);
  assert.ok(anyType, 'the any-provider visit type');
  const search = new URLSearchParams({ office_id: office, date: '2031-06-12', appointment_type_id: anyType.id, patient_id: probe.patientId });
  const providers = (await api<BookingProvidersPayload>('/api/booking-providers?' + search.toString())).providers;
  const lead = providers.find((entry) => entry.name === LEAD_DENTIST)?.id;
  const other = providers.find((entry) => entry.name === COLLEAGUE)?.id;
  assert.ok(lead && other, 'the lead dentist and a colleague');
  return { office, type, anyType, lead, other, chairs };
}

async function register(first: string, last: string, phone: string): Promise<Person> {
  const office = (await api<OfficePayload[]>('/api/offices'))[0]?.id ?? '';
  const registered = await api<RegisteredPatientPayload>('/api/patients', {
    idempotency_key: crypto.randomUUID(),
    home_office_id: office,
    person: { first_name: first, last_name: last, birth_date: '1985-03-02', mobile_phone: phone },
  });
  const registration = await api<RegistrationPayload>('/api/patients/' + registered.patient_id + '/registration');
  assert.equal(registration.mobile_phone, phone);
  return { patientId: registered.patient_id, chartId: registered.chart_id, name: registration.display_name, phone };
}

async function plannedCrowns(people: readonly Person[], teeth: readonly string[]): Promise<string[]> {
  const token = await page.signInAs(DEMO_USERS.clinician);
  const ids: string[] = [];
  for (const [index, person] of people.entries()) {
    const catalog = await apiAs<ProcedureCodeCatalogPayload>(token, '/api/charts/' + person.chartId + '/procedure-codes');
    const code = catalog.codes.find((entry) => entry.code === CROWN_CODE);
    assert.ok(code, 'the crown code in the catalog');
    await apiAs(token, '/api/charts/' + person.chartId + '/commands', {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'plan_items',
          items: [
            {
              procedure_code_id: code.id,
              phase: 1,
              target: { numbering_system: 'universal', tooth: teeth[index], surfaces: null, region_kind: null, region: null },
              material: null,
              alloy: null,
            },
          ],
        },
      ],
    });
    const summary = await apiAs<ChartSummaryPayload>(token, '/api/charts/' + person.chartId + '/summary');
    const itemId = summary.plan?.items[0]?.plan_item_id ?? '';
    assert.notEqual(itemId, '');
    await apiAs(token, '/api/charts/' + person.chartId + '/commands', {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'accept_plan_item', plan_item_id: itemId }],
    });
    ids.push(itemId);
  }
  return ids;
}

type Slot = { day: string; from: string; to: string; chair: string; provider: string; colleague?: true };

async function bookFor(who: Person, slot: Slot, cast: Cast, planItemIds: string[] = []): Promise<Visit> {
  const minutes = (Date.parse(at(slot.day, slot.to) + 'Z') - Date.parse(at(slot.day, slot.from) + 'Z')) / 60_000;
  const booked = await api<BookedAppointmentPayload>('/api/appointments', {
    idempotency_key: crypto.randomUUID(),
    patient_id: who.patientId,
    office_id: cast.office,
    appointment_type_id: (slot.colleague === true ? cast.anyType : cast.type).id,
    starts_local: at(slot.day, slot.from),
    minutes,
    operatory_id: cast.chairs.get(slot.chair),
    provider_id: slot.provider,
    exam_dentist_id: null,
    plan_item_ids: planItemIds,
  });
  return { ...who, id: booked.appointment_id, day: slot.day, start: at(slot.day, slot.from), end: at(slot.day, slot.to), items: planItemIds };
}

async function dayBook(cast: Cast, day: string): Promise<DayBookPayload> {
  return api<DayBookPayload>('/api/day-book?office_id=' + cast.office + '&date=' + day);
}

async function card(cast: Cast, visit: Visit): Promise<AppointmentPayload> {
  const found = (await dayBook(cast, visit.day)).appointments.find((entry) => entry.appointment_id === visit.id);
  assert.ok(found, 'the visit is on its day');
  return found;
}

async function callList(): Promise<ReportPayload> {
  return api<ReportPayload>('/api/reports/' + REPORT_NAME);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function openSchedule(): Promise<void> {
  await page.timecop.freeze(FROZEN_MORNING);
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  await untilRequestsSettle(page);
}

async function showDay(day: string): Promise<void> {
  let shown = (await page.getByTestId('date-label').attribute('data-date')) ?? '';
  while (shown !== day) {
    const next = shiftDate(shown, shown < day ? 1 : -1);
    await page.press(shown < day ? ']' : '[');
    await expect(page.getByTestId('date-label')).toHaveAttribute('data-date', next);
    shown = next;
  }
  await untilRequestsSettle(page);
  assert.equal((await liveBook(page)).date, day);
}

async function undoLatest(cast: Cast, visit: Visit): Promise<void> {
  const undo = (await card(cast, visit)).undo;
  assert.ok(undo, 'an undo offer for ' + visit.name);
  await api('/api/appointments/' + visit.id + '/undo', { event_id: undo.event_id });
}

async function askShift(visit: Visit, cast: Cast, minutes: string, until: string): Promise<void> {
  await showDay(visit.day);
  await selectVisitWithKeys(page, await card(cast, visit));
  await pressSequence(page, ['Control+Space', 'a', 'd']);
  await typeStep(MINUTES_PROMPT, minutes);
  await expect(page.getByTestId('menu-title')).toHaveText(UNTIL_PROMPT);
  if (until !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), until);
  await page.press('Enter');
}

function noOverlap(book: DayBookPayload): void {
  const active = book.appointments.filter((entry) => entry.status === 'scheduled');
  const slots = active.flatMap((entry) => [
    { key: 'chair ' + entry.operatory_id, from: entry.starts_local, to: entry.ends_local, who: entry.appointment_id },
    { key: 'patient ' + entry.patient_id, from: entry.starts_local, to: entry.ends_local, who: entry.appointment_id },
    ...entry.provider_segments.map((segment) => ({ key: 'provider ' + segment.provider_id, from: segment.starts_local, to: segment.ends_local, who: entry.appointment_id })),
  ]);
  for (const left of slots) {
    for (const right of slots) {
      if (left.who < right.who && left.key === right.key) {
        assert.ok(left.to <= right.from || right.to <= left.from, left.key + ' is held twice: ' + JSON.stringify([left, right]));
      }
    }
  }
}

test('W2-06: a d 25 moves 10:30 and 11:15 to 10:55 and 11:40 with the crown still attached, and both patients are on the call list with phones', async () => {
  const day = '2031-06-12';
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const players = await cast();
  const [first, second] = [
    await register('Rosalind', 'Pennywhistle', '5550143101'),
    await register('Thaddeus', 'Quillfeather', '5550143102'),
  ];
  const bystander = await register('Bartholomew', 'Applegarth', '5550143103');
  const planned = await plannedCrowns([first, second], ['14', '19']);
  await page.signInAs(DEMO_USERS.stockFrontDesk);
  const early = await bookFor(bystander, { day, from: '09:00', to: '09:45', chair: 'Op 1', provider: players.lead }, players);
  const v1 = await bookFor(first, { day, from: '10:30', to: '11:15', chair: 'Op 1', provider: players.lead }, players, [planned[0]]);
  const v2 = await bookFor(second, { day, from: '11:15', to: '11:30', chair: 'Op 1', provider: players.lead }, players, [planned[1]]);
  const colleague = await bookFor(bystander, { day, from: '11:00', to: '11:45', chair: 'Op 2', provider: players.other, colleague: true }, players);
  const afternoon = await bookFor(bystander, { day, from: '14:00', to: '14:45', chair: 'Op 1', provider: players.lead }, players);
  const nextDay = await bookFor(bystander, { day: '2031-06-13', from: '10:30', to: '11:15', chair: 'Op 1', provider: players.lead }, players);
  const before = new Map<string, AppointmentPayload>();
  for (const visit of [early, v1, v2, colleague, afternoon, nextDay]) before.set(visit.id, await card(players, visit));
  assert.deepEqual(before.get(v1.id)?.procedure_codes, [CROWN_CODE]);
  assert.deepEqual(before.get(v2.id)?.procedure_codes, [CROWN_CODE]);
  assert.deepEqual((await callList()).rows, []);

  await openSchedule();
  await showDay(day);
  await selectVisitWithKeys(page, before.get(v1.id) as AppointmentPayload);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'd']);
  await typeStep(MINUTES_PROMPT, String(LATE));
  await typeStep(UNTIL_PROMPT, '12:00');
  await expect(page.getByTestId('menu-title')).toHaveText('Move ' + LEAD_DENTIST + "'s 2 visits from 10:30 AM by 25 minutes?");
  await expect(page.getByTestId('menu-note')).toHaveText(
    [v1, v2].map((visit) => rangeText(visit.start, visit.end) + ' ' + visit.name).join('; '),
  );
  assert.deepEqual((await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'POST'), []);
  assert.deepEqual((await callList()).rows, []);

  await page.press('y');
  const posted = await waitForFetch(page, cursor, '/api/appointments/' + v1.id + '/shift', 'POST');
  assert.equal(posted.status, 200, posted.responseBody);
  const sent = JSON.parse(posted.requestBody) as { minutes: number; until_local: string | null; idempotency_key: string };
  assert.deepEqual([sent.minutes, sent.until_local], [LATE, at(day, '12:00')]);
  const shifted = JSON.parse(posted.responseBody) as ShiftedDayPayload;
  assert.deepEqual(shifted.moved, [v1.id, v2.id]);
  await expect(page.getByTestId('appointment-toast')).toHaveText('Moved ' + LEAD_DENTIST + "'s 2 visits by 25 minutes. They are on the Schedule change call list.");

  const after = await dayBook(players, day);
  const expected = new Map([
    [v1.id, ['10:55', '11:40']],
    [v2.id, ['11:40', '11:55']],
  ]);
  for (const [id, [from, to]] of expected) {
    const moved = after.appointments.find((entry) => entry.appointment_id === id);
    assert.deepEqual([moved?.starts_local, moved?.ends_local], [at(day, from), at(day, to)]);
    assert.deepEqual(moved?.provider_segments.map((segment) => [segment.starts_local, segment.ends_local]), [[at(day, from), at(day, to)]]);
    assert.equal(moved?.operatory_id, before.get(id)?.operatory_id);
    assert.deepEqual(moved?.items, before.get(id)?.items);
    assert.deepEqual(moved?.procedure_codes, [CROWN_CODE]);
  }
  noOverlap(after);
  for (const visit of [early, colleague, afternoon]) {
    const same = after.appointments.find((entry) => entry.appointment_id === visit.id);
    assert.deepEqual([same?.starts_local, same?.ends_local], [before.get(visit.id)?.starts_local, before.get(visit.id)?.ends_local]);
  }
  const otherDay = await card(players, nextDay);
  assert.deepEqual([otherDay.starts_local, otherDay.ends_local], [nextDay.start, nextDay.end]);

  const listed = await callList();
  assert.deepEqual(
    listed.rows.map((row) => row.cells),
    [
      [v1.name, v1.name, v1.phone, callLine(at(day, '10:55')), callLine(v1.start), MOVED_WHY],
      [v2.name, v2.name, v2.phone, callLine(at(day, '11:40')), callLine(v2.start), MOVED_WHY],
    ],
  );
  await pressSequence(page, ['Control+Space', 't', REPORT_KEY]);
  await expect(page.getByTestId('report-title')).toHaveAttribute('data-report', REPORT_NAME);
  const shown = await page.evalScript(
    'Array.from(document.querySelectorAll(\'[data-testid="report-row"]\')).map((row) => Array.from(row.querySelectorAll(\'td\')).map((cell) => cell.textContent))',
  );
  assert.deepEqual(shown.result, [
    [v1.name, v1.name, v1.phone, callLine(at(day, '10:55')), callLine(v1.start), MOVED_WHY],
    [v2.name, v2.name, v2.phone, callLine(at(day, '11:40')), callLine(v2.start), MOVED_WHY],
  ]);
  await page.press('Escape');

  await selectVisitWithKeys(page, await card(players, v1));
  const confirmCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'a', 'c']);
  const confirmed = await waitForFetch(page, confirmCursor, '/api/appointments/' + v1.id + '/confirm', 'POST');
  assert.equal(confirmed.status, 200);
  assert.deepEqual((await callList()).rows.map((row) => row.cells[0]), [v2.name]);

  const secondShift = (await card(players, v2)).undo;
  assert.ok(secondShift);
  const confirmation = (await card(players, v1)).undo;
  assert.ok(confirmation);
  await api('/api/appointments/' + v1.id + '/undo', { event_id: confirmation.event_id });
  assert.deepEqual((await callList()).rows.map((row) => row.cells[0]), [v1.name, v2.name]);

  await undoLatest(players, v1);
  const restoredFirst = await card(players, v1);
  assert.deepEqual([restoredFirst.starts_local, restoredFirst.ends_local], [v1.start, v1.end]);
  assert.deepEqual(restoredFirst.provider_segments.map((segment) => [segment.starts_local, segment.ends_local]), [[v1.start, v1.end]]);
  assert.deepEqual((await callList()).rows.map((row) => row.cells[0]), [v2.name]);
  noOverlap(await dayBook(players, day));

  await api('/api/appointments/' + v2.id + '/undo', { event_id: secondShift.event_id });
  const restoredSecond = await card(players, v2);
  assert.deepEqual([restoredSecond.starts_local, restoredSecond.ends_local], [v2.start, v2.end]);
  assert.deepEqual((await callList()).rows, []);
  noOverlap(await dayBook(players, day));

  const stack = (minutes: number) =>
    api<ShiftedDayPayload>('/api/appointments/' + v2.id + '/shift', { idempotency_key: crypto.randomUUID(), minutes, until_local: at(day, '12:00') });
  const stacked = async (visit: string, was: string, why: string) =>
    assert.deepEqual((await callList()).rows.map((row) => [row.cells[3], row.cells[4], row.cells[5]]), [[callLine(at(day, visit)), callLine(at(day, was)), why]]);
  for (const minutes of [10, 5, 5]) await stack(minutes);
  await stacked('11:35', '11:15', 'Moved 20 min');
  await pageJson(page, '/api/appointments/' + v2.id + '/confirm', { method: 'POST' });
  assert.deepEqual((await callList()).rows, []);
  await stack(5);
  await stacked('11:40', '11:35', 'Moved 5 min');
  for (let events = 0; events < 5; events += 1) await undoLatest(players, v2);
  assert.deepEqual((await callList()).rows, []);
  const settled = await card(players, v2);
  assert.deepEqual([settled.starts_local, settled.ends_local], [v2.start, v2.end]);
});
