import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { it } from 'node:test';
import { runInNewContext } from 'node:vm';
import type { FetchEntry, FetchRule } from './browser.ts';

const source = readFileSync(new URL('./observe-fetch.js', import.meta.url), 'utf8');

function observe(rules: FetchRule[], payload: unknown, status = 200) {
  const calls: unknown[][] = [];
  const context = {
    window: {
      fetch: async (...args: unknown[]) => {
        calls.push(args);
        return new Response(JSON.stringify(payload), { status, headers: { 'content-type': 'application/json' } });
      },
    },
    __abFetchRules: rules,
    __abFetchLog: [] as FetchEntry[],
    Response,
    Request,
    URL,
    Date,
    setTimeout,
  };
  runInNewContext(source, context);
  return { context, calls };
}

it('the day book undo stub clears every undo and preserves live card fields and response status', async () => {
  const payload = { date: '2026-11-09', appointments: [
    { appointment_id: 'a', undo: { event_id: '01ARZ3NDEKTSV4RRFFQ69G5FAV' }, allowed_actions: ['arrive'] },
    { appointment_id: 'b', undo: null, allowed_actions: ['cancel'] },
  ] };
  const { context, calls } = observe([{ urlIncludes: '/api/day-book?', method: 'GET', clearAppointmentUndo: true }], payload, 201);
  const response = await context.window.fetch('/api/day-book?office_id=office');
  assert.equal(response.status, 201);
  assert.deepEqual(await response.json(), { ...payload, appointments: payload.appointments.map((card) => ({ ...card, undo: null })) });
  assert.equal(calls.length, 1);
  assert.equal(payload.appointments[0].undo?.event_id, '01ARZ3NDEKTSV4RRFFQ69G5FAV');
});

it('the entry undo stub clears undoable_by_reader and undo_command_id and keeps every other entry field', async () => {
  const payload = [{ id: 'finding-1', undoable_by_reader: true, undo_command_id: 'cmd-1', allowed_actions: ['entered_in_error'] }];
  const { context, calls } = observe([{ urlIncludes: '/entries', method: 'GET', clearEntryUndo: true }], payload, 200);
  const response = await context.window.fetch('/api/charts/chart/entries');
  assert.deepEqual(await response.json(), [{ id: 'finding-1', undoable_by_reader: false, undo_command_id: null, allowed_actions: ['entered_in_error'] }]);
  assert.equal(calls.length, 1);
  assert.equal(payload[0].undoable_by_reader, true);
});

it('the grant stub removes only chart view while preserving held permissions and holders', async () => {
  const payload = { held: ['breakglass.use'], holders: { 'chart.view': ['Dentist'] }, break_glass_grants: ['chart.view', 'note.view'], break_glass_reasons: ['patient_on_phone'] };
  const { context, calls } = observe([{ urlIncludes: '/api/permissions?', method: 'GET', dropBreakGlassGrant: 'chart.view' }], payload);
  const response = await context.window.fetch('/api/permissions?office_id=office');
  assert.deepEqual(await response.json(), { ...payload, break_glass_grants: ['note.view'] });
  const entry = context.__abFetchLog[0];
  assert.equal(entry.done, true);
  assert.deepEqual(JSON.parse(entry.responseBody), { ...payload, break_glass_grants: ['note.view'] });
  assert.equal(calls.length, 1);
});

it('appointment observation preserves request bodies and records the returned event before marking completion', async () => {
  const body = JSON.stringify({ event_id: '01ARZ3NDEKTSV4RRFFQ69G5FAW' });
  const { context, calls } = observe([], { event_id: '01ARZ3NDEKTSV4RRFFQ69G5FAX' });
  await context.window.fetch('/api/appointments/visit/undo', { method: 'POST', body });
  const entry = context.__abFetchLog[0];
  assert.equal(entry.requestBody, body);
  assert.equal(entry.method, 'POST');
  assert.equal(entry.done, true);
  assert.equal(entry.ok, true);
  assert.deepEqual(JSON.parse(entry.responseBody), { event_id: '01ARZ3NDEKTSV4RRFFQ69G5FAX' });
  assert.equal(calls.length, 1);
});

it('the response body of a booking post is recorded so clean-up can undo the new visit', async () => {
  const payload = { appointment_id: 'new-visit', event_id: '01ARZ3NDEKTSV4RRFFQ69G5FAV', warnings: [] };
  const { context } = observe([], payload, 201);
  await context.window.fetch('/api/appointments', { method: 'POST', body: '{}' });
  const entry = context.__abFetchLog[0];
  assert.equal(entry.done, true);
  assert.deepEqual(JSON.parse(entry.responseBody), payload);
});

it('the response body of a patient or person post is recorded, including a refusal, and a read of them is not', async () => {
  const refusal = { error: 'duplicate_patient', message: 'm', candidates: [] };
  const refused = observe([], refusal, 409);
  await refused.context.window.fetch('/api/patients', { method: 'POST', body: '{}' });
  assert.deepEqual(JSON.parse(refused.context.__abFetchLog[0].responseBody), refusal);
  const person = observe([], { person_id: 'p' }, 200);
  await person.context.window.fetch('/api/people', { method: 'POST', body: '{}' });
  assert.deepEqual(JSON.parse(person.context.__abFetchLog[0].responseBody), { person_id: 'p' });
  const read = observe([], [], 200);
  await read.context.window.fetch('/api/people?q=a', { method: 'GET' });
  assert.equal(read.context.__abFetchLog[0].responseBody, '');
});

it('a response drop calls the server and records its committed result before rejecting only the first delivery', async () => {
  const payload = { command_ids: ['committed'], undoable: true };
  const { context, calls } = observe([{ urlIncludes: '/commands', method: 'POST', dropFirstResponse: true, skipBodyIncludes: '"undo"' }], payload);
  const url = '/api/charts/chart/commands';
  await context.window.fetch(url, { method: 'POST', body: '{"commands":[{"command":"undo"}]}' });
  await assert.rejects(context.window.fetch(url, { method: 'POST', body: '{}' }), { message: 'Committed response dropped' });
  assert.equal(calls.length, 2);
  const dropped = context.__abFetchLog[1];
  assert.equal(dropped.done, true);
  assert.equal(dropped.status, 200);
  assert.equal(dropped.ok, true);
  assert.deepEqual(JSON.parse(dropped.responseBody), payload);
  const retry = await context.window.fetch(url, { method: 'POST', body: '{}' });
  assert.deepEqual(await retry.json(), payload);
  assert.equal(calls.length, 3);
});

it('a failing request rejects with a network error without calling the server and is logged as done and not ok, until the rules are cleared', async () => {
  const rules: FetchRule[] = [{ urlIncludes: '/commands', method: 'POST', failRequest: true, skipBodyIncludes: '"undo"' }];
  const { context, calls } = observe(rules, { command_ids: ['c'] });
  const url = '/api/charts/chart/commands';
  await assert.rejects(context.window.fetch(url, { method: 'POST', body: '{"n":1}' }), { name: 'TypeError', message: 'Failed to fetch' });
  await assert.rejects(context.window.fetch(url, { method: 'POST', body: '{"n":2}' }), { name: 'TypeError', message: 'Failed to fetch' });
  assert.equal(calls.length, 0);
  assert.deepEqual(Array.from(context.__abFetchLog, (entry) => [entry.requestBody, entry.done, entry.ok]), [['{"n":1}', true, false], ['{"n":2}', true, false]]);
  await context.window.fetch(url, { method: 'POST', body: '{"commands":[{"command":"undo"}]}' });
  await context.window.fetch('/api/charts/chart/entries', { method: 'GET' });
  assert.equal(calls.length, 2);
  rules.length = 0;
  const retry = await context.window.fetch(url, { method: 'POST', body: '{"n":3}' });
  assert.deepEqual(await retry.json(), { command_ids: ['c'] });
  assert.equal(calls.length, 3);
});

it('the log says whether the page passed an abort signal with the request', async () => {
  const { context } = observe([], {});
  await context.window.fetch('/api/a', { method: 'POST', body: '{}', signal: new AbortController().signal });
  await context.window.fetch('/api/b', { method: 'POST', body: '{}' });
  await context.window.fetch('/api/c');
  assert.deepEqual(Array.from(context.__abFetchLog, (entry) => entry.signalled), [true, false, false]);
});

it('the response body of a coverage post is recorded, including a refusal, and a read of the registration is not', async () => {
  const refusal = { error: 'coverage_overlaps', message: 'm' };
  const refused = observe([], refusal, 409);
  await refused.context.window.fetch('/api/patients/p1/coverage', { method: 'POST', body: '{}' });
  assert.deepEqual(JSON.parse(refused.context.__abFetchLog[0].responseBody), refusal);
  const read = observe([], {}, 200);
  await read.context.window.fetch('/api/patients/p1/registration', { method: 'GET' });
  assert.equal(read.context.__abFetchLog[0].responseBody, '');
});

it('a hold that waits until released outlasts the timed hold limit and sends once the release flag is set', async () => {
  const realNow = Date.now;
  const start = realNow();
  const { context, calls } = observe([{ urlIncludes: '/api/deposits', method: 'POST', holdFirst: true, holdUntilReleased: true }], {});
  const pending = context.window.fetch('/api/deposits', { method: 'POST', body: '{}' });
  await new Promise((resolve) => setTimeout(resolve, 100));
  Date.now = () => start + 60_000;
  try {
    await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal(calls.length, 0);
  } finally {
    Date.now = realNow;
  }
  (context as Record<string, unknown>).__abReleaseHold = true;
  await pending;
  assert.equal(calls.length, 1);
});

function pinnedClock(offset: string | null) {
  const context: Record<string, unknown> = {
    window: { fetch: async () => new Response('{}') },
    sessionStorage: { getItem: (key: string) => (key === '__abClockOffsetMs' ? offset : null) },
    __abFetchRules: [],
    Response,
    Request,
    URL,
  };
  runInNewContext('const realNow = Date.now(); globalThis.realNow = realNow;', context);
  runInNewContext(source, context);
  return context;
}

it('the clock pin moves Date.now and a bare new Date by the stored offset and leaves dated constructors alone', () => {
  const twoDays = -2 * 24 * 60 * 60 * 1000;
  const context = pinnedClock(String(twoDays));
  const behind = runInNewContext('Date.now()', context) as number;
  const bare = runInNewContext('new Date().getTime()', context) as number;
  const real = context.realNow as number;
  assert.ok(Math.abs(behind - (real + twoDays)) < 5_000);
  assert.ok(Math.abs(bare - (real + twoDays)) < 5_000);
  assert.equal(runInNewContext("new Date('2026-11-04T02:00:00Z').toISOString()", context), '2026-11-04T02:00:00.000Z');
});

it('the clock pin leaves Date alone when no offset is stored', () => {
  const context = pinnedClock(null);
  const now = runInNewContext('Date.now()', context) as number;
  assert.ok(Math.abs(now - (context.realNow as number)) < 5_000);
});
