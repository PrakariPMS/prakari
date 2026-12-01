import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { ChartVisitPayload, DayBookPayload, ProcedureCodePayload } from '../src/lib/api/types.ts';
import { minutesOfDay } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  bindChartTests,
  chartIdNamed,
  commandIdsOf,
  delay,
  differentId,
  firstOfficeId,
  officeLocal,
  openChart,
  openNamedChart,
  pageJson,
  requestJson,
  signInClinician,
  typeText,
} from './chart.ts';
import { undoWrites } from './appointment-undo.ts';
import { settledPostsTo } from './keyboard.ts';
import { internalError } from './stubs.ts';
import { waitDeadline } from './deadline.ts';

const page = new Browser('prakari-chart-visit-link', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => page.reset());
after(async () => page.close());

const test = bindChartTests(page);

const COMMANDS = /\/commands$/;
const EMERGENCY_TYPE_ID = '01JD0000000000000000000055';
const EMERGENCY_MINUTES = 30;
const RELOAD_FAILED_SENTENCE =
  'The chart could not be read again, so what it shows may be out of date. Reopen the chart to read it again.';
const STALE_VISIT_SENTENCE =
  'The visit or plan item this entry names could not be found, so nothing was recorded. The chart has been read again; send the line again.';

type PostedCommand = { command: string; input: Record<string, unknown> };
type PostedBody = { commands: PostedCommand[] };

async function liveJson<T>(path: string): Promise<T> {
  const response = await pageJson(page, path);
  assert.equal(response.ok, true, path);
  return response.body as T;
}

async function officeToday(): Promise<string> {
  return (await officeLocal(page, new Date().toISOString())).slice(0, 10);
}

async function dayBook(): Promise<DayBookPayload> {
  const officeId = await firstOfficeId(page);
  return liveJson<DayBookPayload>(`/api/day-book?office_id=${officeId}&date=${await officeToday()}`);
}

async function codesOnVisit(appointmentId: string): Promise<string[]> {
  const card = (await dayBook()).appointments.find((entry) => entry.appointment_id === appointmentId);
  assert.ok(card, `visit ${appointmentId} is on today's day book`);
  return card.procedure_codes;
}

async function todaysVisit(chartId: string): Promise<ChartVisitPayload> {
  const visit = await liveJson<ChartVisitPayload | null>(`/api/charts/${chartId}/today-visit`);
  assert.ok(visit, 'the chart has a visit today');
  return visit;
}

async function codeNumberOf(chartId: string, procedureCodeId: string): Promise<string> {
  const catalog = await liveJson<{ codes: ProcedureCodePayload[] }>(`/api/charts/${chartId}/procedure-codes`);
  const found = catalog.codes.find((code) => code.id === procedureCodeId);
  assert.ok(found, `code ${procedureCodeId} is in the catalog`);
  return found.code;
}

async function completionPosts(cursor: number, count = 1) {
  const posts = await settledPostsTo(page, cursor, COMMANDS, count);
  assert.equal(posts.length, count);
  return posts;
}

async function chipTooltip(): Promise<string> {
  return (await page.getByTestId('banner-visit').attribute('title')) ?? '';
}

async function visitReread(cursor: number): Promise<void> {
  const deadline = Date.now() + waitDeadline();
  while (Date.now() < deadline) {
    const reads = (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes('/today-visit') && entry.done);
    if (reads.length > 0) return;
    await delay(50);
  }
  throw new Error('the chart never read today\'s visit again after the completion');
}

async function typeAndSend(line: string): Promise<void> {
  await typeText(page, page.getByTestId('quick-line'), line);
  await page.press('Enter');
}

async function completeUnplanned(chartId: string, line: string, ids: string[]) {
  const cursor = await page.fetchCursor();
  await typeAndSend(line);
  const [post] = await completionPosts(cursor);
  assert.equal(post.ok, true);
  ids.push(...commandIdsOf(post));
  const sent = requestJson<PostedBody>(post).commands;
  assert.equal(sent.length, 1);
  assert.equal(sent[0].command, 'record_completed_procedure');
  return { sent: sent[0], code: await codeNumberOf(chartId, String(sent[0].input.procedure_code_id)) };
}

test('a procedure completed from the quick line during a visit is posted with that visit and shows on the visit', async (ids) => {
  await signInClinician(page);
  const chartId = await openNamedChart(page, 'Marisol');
  const visit = await todaysVisit(chartId);
  const before = await codesOnVisit(visit.appointment_id);
  const { sent, code } = await completeUnplanned(chartId, 'd 5 x', ids);
  assert.equal(sent.input.appointment_id, visit.appointment_id);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', new RegExp(code));
  assert.deepEqual(await codesOnVisit(visit.appointment_id), [...before, code].sort());
  assert.match(await chipTooltip(), new RegExp(`${[...before, code].sort().join(', ')}`));
}, true);

test('completing the planned item on a tooth posts the visit too', async (ids) => {
  await signInClinician(page);
  const chartId = await openNamedChart(page, 'Marisol');
  const visit = await todaysVisit(chartId);
  const before = await codesOnVisit(visit.appointment_id);
  const cursor = await page.fetchCursor();
  await typeText(page, page.getByTestId('quick-line'), 'd 32');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toBeVisible();
  await page.press('Enter');
  const [post] = await completionPosts(cursor);
  assert.equal(post.ok, true);
  ids.push(...commandIdsOf(post));
  const sent = requestJson<PostedBody>(post).commands;
  assert.equal(sent[0].command, 'complete_procedure');
  assert.equal(sent[0].input.appointment_id, visit.appointment_id);
  await expect(page.getByTestId('glyph-32-extraction')).toHaveCount(0);
  const code = await codeNumberOf(chartId, String(sent[0].input.procedure_code_id));
  await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', new RegExp(code));
  assert.deepEqual(await codesOnVisit(visit.appointment_id), [...before, code].sort());
}, true);

test('repeating a completion on another tooth posts the visit too', async (ids) => {
  await signInClinician(page);
  const chartId = await openNamedChart(page, 'Marisol');
  const visit = await todaysVisit(chartId);
  await completeUnplanned(chartId, 'd 5 x', ids);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  await page.getByTestId('tooth-6').click();
  const cursor = await page.fetchCursor();
  await typeAndSend('.');
  const [post] = await completionPosts(cursor);
  assert.equal(post.ok, true);
  ids.push(...commandIdsOf(post));
  const sent = requestJson<PostedBody>(post).commands[0];
  assert.equal(sent.input.appointment_id, visit.appointment_id);
  assert.deepEqual((sent.input.target as { tooth: string }).tooth, '6');
}, true);

test('with no visit today a completion succeeds and the posted body has no appointment_id', async (ids) => {
  await signInClinician(page);
  const chartId = await openNamedChart(page, 'Wren');
  assert.equal(await liveJson(`/api/charts/${chartId}/today-visit`), null);
  const { sent } = await completeUnplanned(chartId, 'd 14 x', ids);
  assert.equal(Object.hasOwn(sent.input, 'appointment_id'), false);
  assert.equal(JSON.stringify(sent).includes('appointment_id'), false);
}, true);

test('a completion dated before today is posted without the visit and still records', async (ids) => {
  await signInClinician(page);
  const chartId = await openNamedChart(page, 'Marisol');
  const visit = await todaysVisit(chartId);
  const before = await codesOnVisit(visit.appointment_id);
  const backDate = '2026-01-05';
  await page.evalScript(`(() => {
    const input = document.querySelector('[data-testid="entry-date"]');
    input.value = ${JSON.stringify(backDate)};
    input.dispatchEvent(new Event('input', { bubbles: true }));
    input.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);
  await expect(page.getByTestId('entry-date')).toHaveValue(backDate);
  const { sent } = await completeUnplanned(chartId, 'd 5 x', ids);
  assert.equal(sent.input.service_date, backDate);
  assert.equal(Object.hasOwn(sent.input, 'appointment_id'), false);
  assert.deepEqual(await codesOnVisit(visit.appointment_id), before);
}, true);

type Booked = { appointment_id: string; event_id: string };

const OVERRIDE_REASON = 'Emergency while the doctor is with another patient';
const FREE_CHAIR_START = '10:00';

async function placeAtFreeProviderAndChair(
  path: string,
  startsLocal: string,
  fields: Record<string, unknown>,
): Promise<Booked> {
  const officeId = await firstOfficeId(page);
  const chairs = (await dayBook()).operatories;
  const providers = await liveJson<Array<{ id: string }>>(`/api/providers?office_id=${officeId}`);
  const send = (operatoryId: string, providerId: string, override: string | null) =>
    pageJson(page, path, {
      method: 'POST',
      body: {
        idempotency_key: crypto.randomUUID(),
        starts_local: startsLocal,
        minutes: EMERGENCY_MINUTES,
        operatory_id: operatoryId,
        provider_id: providerId,
        exam_dentist_id: null,
        ...(override === null ? {} : { double_booking_override: override }),
        ...fields,
      },
    });
  let lastRefusal: unknown = null;
  for (const provider of providers) {
    for (const chair of chairs) {
      const response = await send(chair.id, provider.id, null);
      if (response.ok) return response.body as Booked;
      lastRefusal = response.body;
    }
  }
  for (const chair of chairs) {
    const overridden = await send(chair.id, providers[0].id, OVERRIDE_REASON);
    if (overridden.ok) return overridden.body as Booked;
    lastRefusal = overridden.body;
  }
  throw new Error(`no free provider and chair, and no free chair for an override: ${JSON.stringify(lastRefusal)}`);
}

async function patientIdOf(chartId: string, name: string): Promise<string> {
  const people = await liveJson<Array<{ chart_id: string | null; patient_id: string }>>(`/api/people?q=${name}`);
  const found = people.find((person) => person.chart_id === chartId);
  assert.ok(found);
  return found.patient_id;
}

async function undoBooking(booked: Booked): Promise<void> {
  const response = await pageJson(page, `/api/appointments/${booked.appointment_id}/undo`, {
    method: 'POST',
    body: { event_id: booked.event_id },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

function halfHourLater(startsLocal: string): string {
  const day = startsLocal.slice(0, 10);
  const minutes = minutesOfDay(day, startsLocal) + EMERGENCY_MINUTES;
  return `${day}T${String(Math.floor(minutes / 60)).padStart(2, '0')}:${String(minutes % 60).padStart(2, '0')}:00`;
}

async function bookEmergency(patientId: string, startsLocal: string): Promise<Booked> {
  return placeAtFreeProviderAndChair('/api/appointments', startsLocal, {
    patient_id: patientId,
    office_id: await firstOfficeId(page),
    appointment_type_id: EMERGENCY_TYPE_ID,
  });
}

let emergencyVisit: Booked | null = null;
const ROLLOVER_ATTEMPTS = 2;

async function openEmergencyVisitToday(chartId: string, patientId: string): Promise<{ booked: Booked; day: string }> {
  for (let attempt = 0; attempt < ROLLOVER_ATTEMPTS; attempt += 1) {
    const day = await officeToday();
    const booked = await bookEmergency(patientId, `${day}T${FREE_CHAIR_START}:00`);
    emergencyVisit = booked;
    await openChart(page, chartId);
    const visit = await liveJson<ChartVisitPayload | null>(`/api/charts/${chartId}/today-visit`);
    if (visit?.appointment_id === booked.appointment_id) return { booked, day };
    const rolled = (await officeToday()) !== day;
    assert.equal(rolled, true, `the emergency visit is not today's visit although the office day is still ${day}`);
    await undoBooking(booked);
    emergencyVisit = null;
  }
  throw new Error('the office day rolled over on every attempt');
}

test('an emergency booked today shows the work completed from the chart on the emergency visit', async (ids) => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Lowell');
  assert.equal(await liveJson(`/api/charts/${chartId}/today-visit`), null);
  const { booked, day } = await openEmergencyVisitToday(chartId, await patientIdOf(chartId, 'Lowell'));
  const officeId = await firstOfficeId(page);
  const card = (await liveJson<DayBookPayload>(`/api/day-book?office_id=${officeId}&date=${day}`)).appointments.find(
    (entry) => entry.appointment_id === booked.appointment_id,
  );
  assert.equal(card?.appointment_type?.is_emergency, true);
  assert.deepEqual(card?.procedure_codes, []);
  const { sent, code } = await completeUnplanned(chartId, 'd 14 x', ids);
  assert.equal(sent.input.appointment_id, booked.appointment_id);
  await expect(page.getByTestId('banner-visit')).toHaveAttribute('title', new RegExp(code));
  const after = (await liveJson<DayBookPayload>(`/api/day-book?office_id=${officeId}&date=${day}`)).appointments.find(
    (entry) => entry.appointment_id === booked.appointment_id,
  );
  assert.deepEqual(after?.procedure_codes, [code]);
}, {
  undo: true,
  after: async () => {
    if (emergencyVisit === null) return;
    const booked = emergencyVisit;
    emergencyVisit = null;
    await undoBooking(booked);
  },
});

let writesCursor: number | null = null;

test('after a completion the chart holds the visit that replaced a cancelled one, and the next completion carries its id', async (ids) => {
  await signInClinician(page);
  const chartId = await openNamedChart(page, 'Marisol');
  const original = await todaysVisit(chartId);
  const startOfOriginal = (await dayBook()).appointments.find((entry) => entry.appointment_id === original.appointment_id)?.starts_local;
  assert.ok(startOfOriginal);
  writesCursor = await page.fetchCursor();
  const cancelled = await pageJson(page, `/api/appointments/${original.appointment_id}/cancel`, { method: 'POST' });
  assert.equal(cancelled.ok, true, JSON.stringify(cancelled.body));
  const replacement = await bookEmergency(await patientIdOf(chartId, 'Marisol'), halfHourLater(startOfOriginal));
  const chipBefore = await page.getByTestId('banner-visit').text();
  const postCursor = await page.fetchCursor();
  const first = await completeUnplanned(chartId, 'd 5 x', ids);
  assert.equal(first.sent.input.appointment_id, original.appointment_id);
  await visitReread(postCursor);
  await expect(page.getByTestId('banner-visit')).not.toContainText(chipBefore.replace(/\s+/g, ' ').trim());
  assert.deepEqual(await codesOnVisit(replacement.appointment_id), []);
  await expect(page.getByTestId('quick-line')).toHaveValue('');
  const second = await completeUnplanned(chartId, 'd 6 x', ids);
  assert.equal(second.sent.input.appointment_id, replacement.appointment_id);
  assert.notEqual(replacement.appointment_id, original.appointment_id);
  assert.deepEqual(await codesOnVisit(replacement.appointment_id), [second.code]);
  assert.equal((await todaysVisit(chartId)).appointment_id, replacement.appointment_id);
}, {
  undo: true,
  after: async () => {
    if (writesCursor !== null) await undoWrites(page, writesCursor);
    writesCursor = null;
  },
});

test('a stale visit id gets a sentence, records nothing, and the next send carries the re-read visit', async (ids) => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol');
  const real = await todaysVisit(chartId);
  const staleId = differentId(real.appointment_id);
  await page.setFetchRules([
    { urlIncludes: '/today-visit', method: 'GET', respond: { status: 200, body: { ...real, appointment_id: staleId } } },
  ]);
  await openChart(page, chartId);
  await page.setFetchRules([]);
  const before = await codesOnVisit(real.appointment_id);
  const entriesBefore = await liveJson<unknown[]>(`/api/charts/${chartId}/entries`);
  const cursor = await page.fetchCursor();
  await typeAndSend('d 5 x');
  const [refused] = await completionPosts(cursor);
  assert.equal(refused.status, 404);
  assert.equal(requestJson<PostedBody>(refused).commands[0].input.appointment_id, staleId);
  await expect(page.getByTestId('quick-line-error')).toHaveText(STALE_VISIT_SENTENCE);
  await expect(page.getByTestId('quick-line')).toHaveValue('d 5 x');
  assert.deepEqual(await liveJson<unknown[]>(`/api/charts/${chartId}/entries`), entriesBefore);
  assert.deepEqual(await codesOnVisit(real.appointment_id), before);
  const retryCursor = await page.fetchCursor();
  await page.press('Enter');
  const [retried] = await completionPosts(retryCursor);
  assert.equal(retried.ok, true);
  ids.push(...commandIdsOf(retried));
  assert.equal(requestJson<PostedBody>(retried).commands[0].input.appointment_id, real.appointment_id);
  assert.equal((await codesOnVisit(real.appointment_id)).length, before.length + 1);
}, true);

test('a stale visit id whose re-read also fails shows the reload sentence and records nothing', async () => {
  await signInClinician(page);
  const chartId = await chartIdNamed(page, 'Marisol');
  const real = await todaysVisit(chartId);
  await page.setFetchRules([
    { urlIncludes: '/today-visit', method: 'GET', respond: { status: 200, body: { ...real, appointment_id: differentId(real.appointment_id) } } },
  ]);
  await openChart(page, chartId);
  const entriesBefore = await liveJson<unknown[]>(`/api/charts/${chartId}/entries`);
  await page.setFetchRules([
    { urlIncludes: '/entries', method: 'GET', respond: internalError() },
  ]);
  const cursor = await page.fetchCursor();
  await typeAndSend('d 5 x');
  const [refused] = await completionPosts(cursor);
  assert.equal(refused.status, 404);
  await expect(page.getByTestId('quick-line-error')).toHaveText(RELOAD_FAILED_SENTENCE);
  await page.setFetchRules([]);
  assert.deepEqual(await liveJson<unknown[]>(`/api/charts/${chartId}/entries`), entriesBefore);
});
