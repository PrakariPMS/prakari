import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';

import type { BookingProvidersPayload, DayBookPayload } from '../src/lib/api/types.ts';
import { minutesOfDay, shiftDate } from '../src/lib/time.ts';
import { expectLocator as expect, type Browser, type FetchEntry, type FetchRule } from './browser.ts';
import { officeLocal, pageJson } from './chart.ts';
import { settledPostsTo, typeIntoFocused } from './keyboard.ts';

export const EMERGENCY_TYPE_ID = '01JD0000000000000000000055';
const MINUTE_MS = 60_000;
const SECONDS_INTO_THE_MINUTE_MS = 20_000;

type SessionRead = { user_id: string; provider_id: string | null; server_now: string };

export type Opened = { day: string; providerId: string | null; token: string; officeId: string };

function minutesOf(time: string): number {
  const [hours, minutes] = time.split(':').map(Number);
  return hours * 60 + minutes;
}

export async function openAt(
  page: Browser,
  userId: string,
  time: string | ((officeTime: string) => string),
  options: { path?: string; ready?: string; linkLastListedProvider?: boolean; rules?: FetchRule[] } = {},
): Promise<Opened> {
  const token = await page.signInAs(userId);
  const read = await page.request('/api/session', { headers: { cookie: `session=${token}` } });
  assert.equal(read.status, 200);
  const real = (await read.json()) as SessionRead;
  await page.open('/');
  const local = await officeLocal(page, real.server_now);
  const day = local.slice(0, 10);
  const linked = options.linkLastListedProvider === true ? await lastListedProvider(page, token, day) : real.provider_id ?? null;
  const base = Date.parse(real.server_now);
  const wanted = typeof time === 'string' ? time : time(local.slice(11, 16));
  const shift = (minutesOf(wanted) - minutesOf(local.slice(11, 16))) * MINUTE_MS;
  const instant = new Date(base - (base % MINUTE_MS) + shift + SECONDS_INTO_THE_MINUTE_MS).toISOString();
  await page.setFetchRules([
    { urlIncludes: '/api/session', method: 'GET', respond: { body: { ...real, provider_id: linked, server_now: instant } } },
    ...(options.rules ?? []),
  ]);
  if (options.path === undefined) await page.reload();
  else await page.open(options.path);
  await page.waitUntilAll(
    [page.getByTestId(options.ready ?? 'operatory-header').probe('result.count > 0')],
    'the screen to be drawn',
  );
  const offices = (await pageJson(page, '/api/offices')).body as Array<{ id: string }>;
  return { day, providerId: linked, token, officeId: offices[0]?.id ?? '' };
}

async function lastListedProvider(page: Browser, token: string, day: string): Promise<string> {
  const headers = { cookie: `session=${token}` };
  const offices = (await (await page.request('/api/offices', { headers })).json()) as Array<{ id: string }>;
  const people = (await (await page.request('/api/people?q=Ashdown', { headers })).json()) as Array<{ patient_id: string | null }>;
  const query = `office_id=${offices[0]?.id}&date=${day}&appointment_type_id=${EMERGENCY_TYPE_ID}&patient_id=${people[0]?.patient_id}`;
  const listed = (await (await page.request(`/api/booking-providers?${query}`, { headers })).json()) as BookingProvidersPayload;
  const last = listed.providers[listed.providers.length - 1];
  assert.ok(last && listed.providers.length > 1);
  return last.id;
}

export async function dayBookOf(page: Browser, officeId: string, day: string): Promise<DayBookPayload> {
  const response = await pageJson(page, `/api/day-book?office_id=${officeId}&date=${day}`);
  assert.equal(response.ok, true);
  return response.body as DayBookPayload;
}

export async function providersFor(page: Browser, opened: Opened, patientId: string): Promise<BookingProvidersPayload> {
  const query = `office_id=${opened.officeId}&date=${opened.day}&appointment_type_id=${EMERGENCY_TYPE_ID}&patient_id=${patientId}`;
  const response = await pageJson(page, `/api/booking-providers?${query}`);
  assert.equal(response.ok, true);
  return response.body as BookingProvidersPayload;
}

export async function patientIdNamed(page: Browser, name: string): Promise<string> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(name)}`);
  assert.equal(response.ok, true);
  const match = (response.body as Array<{ patient_id: string | null; display_name: string }>).find((person) =>
    person.display_name.startsWith(name),
  );
  assert.ok(match?.patient_id, `no patient named ${name}`);
  return match.patient_id;
}

export async function bookEmergency(
  page: Browser,
  opened: Opened,
  patientId: string,
  at: { time: string; providerId: string; chairId: string; minutes?: number; day?: string },
): Promise<string> {
  const response = await pageJson(page, '/api/appointments', {
    method: 'POST',
    body: {
      idempotency_key: randomUUID(),
      patient_id: patientId,
      office_id: opened.officeId,
      appointment_type_id: EMERGENCY_TYPE_ID,
      starts_local: `${at.day ?? opened.day}T${at.time}:00`,
      minutes: at.minutes ?? 30,
      operatory_id: at.chairId,
      provider_id: at.providerId,
      exam_dentist_id: null,
    },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
  return (response.body as { appointment_id: string }).appointment_id;
}

export async function findPatientByKeys(page: Browser, name: string): Promise<void> {
  await page.press('/');
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
}

export async function highlightedRowId(page: Browser): Promise<string> {
  const testId = await page.locator('[data-testid^="menu-row-"].hi').attribute('data-testid');
  assert.ok(testId);
  return testId.slice('menu-row-'.length);
}

export async function rowIds(page: Browser): Promise<string[]> {
  const found: string[] = [];
  const count = await page.locator('[data-testid^="menu-row-"]').count();
  for (let index = 0; index < count; index += 1) {
    const id = await page.locator('[data-testid^="menu-row-"]').nth(index).attribute('data-testid');
    found.push((id ?? '').slice('menu-row-'.length));
  }
  return found;
}

function overlapsSpan(book: DayBookPayload, startsLocal: string, endsLocal: string, start: string, minutes: number): boolean {
  const from = minutesOf(start);
  return minutesOfDay(book.date, startsLocal) < from + minutes && from < minutesOfDay(book.date, endsLocal);
}

export function heldChairs(book: DayBookPayload, start: string, minutes: number): string[] {
  const held = book.appointments
    .filter((visit) => visit.operatory_id !== null && visit.status !== 'cancelled' && visit.status !== 'no-show')
    .filter((visit) => overlapsSpan(book, visit.starts_local, visit.ends_local, start, minutes))
    .map((visit) => visit.operatory_id ?? '');
  const blocked = book.blockouts
    .filter((entry) => entry.resource.kind === 'operatory' && overlapsSpan(book, entry.starts_local, entry.ends_local, start, minutes))
    .map((entry) => entry.resource.id);
  return [...new Set([...held, ...blocked])];
}

const MINUTES_PER_DAY = 24 * 60;

export async function heldChairsAcrossMidnight(page: Browser, opened: Opened, start: string, minutes: number): Promise<string[]> {
  const held = heldChairs(await dayBookOf(page, opened.officeId, opened.day), start, minutes);
  const pastMidnight = minutesOf(start) + minutes - MINUTES_PER_DAY;
  if (pastMidnight <= 0) return held;
  const tomorrow = await dayBookOf(page, opened.officeId, shiftDate(opened.day, 1));
  return [...new Set([...held, ...heldChairs(tomorrow, '00:00', pastMidnight)])];
}

export function providerBusy(book: DayBookPayload, providerId: string, start: string, minutes: number): boolean {
  return book.appointments.some(
    (visit) =>
      visit.status !== 'cancelled' &&
      visit.status !== 'no-show' &&
      visit.provider_segments.some(
        (segment) => segment.provider_id === providerId && overlapsSpan(book, segment.starts_local, segment.ends_local, start, minutes),
      ),
  );
}

export function refuseBookings(role: 'operatory' | 'dentist' | 'patient', message: string): FetchRule {
  return {
    urlIncludes: '/api/appointments',
    method: 'POST',
    respond: { status: 409, body: { error: 'resource_already_reserved', message, role, override_allowed: false, conflicts: [] } },
  };
}

export async function patientWithoutVisit(page: Browser, opened: Opened): Promise<{ name: string; patientId: string; chartId: string }> {
  const book = await dayBookOf(page, opened.officeId, opened.day);
  const busy = new Set(book.appointments.map((visit) => visit.patient_id));
  for (const letter of ['a', 'e', 'i', 'o', 'u']) {
    const response = await pageJson(page, `/api/people?q=${letter}`);
    const people = response.body as Array<{ patient_id: string | null; chart_id: string | null; display_name: string }>;
    const found = people.find((person) => person.patient_id && person.chart_id && !busy.has(person.patient_id));
    if (found?.patient_id && found.chart_id) return { name: found.display_name, patientId: found.patient_id, chartId: found.chart_id };
  }
  throw new Error('every patient has a visit today');
}

export async function finishBooking(page: Browser, cursor: number): Promise<FetchEntry> {
  let posts = await settledPostsTo(page, cursor, /\/api\/appointments$/, 1);
  const [first] = posts;
  assert.ok(first);
  if (first.status === 409) {
    const refused = JSON.parse(first.responseBody) as { override_allowed: boolean; message: string };
    assert.equal(refused.override_allowed, true, refused.message);
    await expect(page.getByTestId('menu-title')).toHaveText(refused.message);
    await page.press('o');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Emergency, doctor already committed');
    await page.press('Enter');
    posts = await settledPostsTo(page, cursor, /\/api\/appointments$/, 2);
  }
  const last = posts[posts.length - 1];
  assert.ok(last);
  assert.equal(last.status, 200, last.responseBody);
  return last;
}
