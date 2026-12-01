import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { ApiError, apiErrorFrom, isUnreadableAnswer, readMode, runChartCommands, signOut } from './api.ts';

describe('ApiError', () => {
  it('keeps a code-only error working for existing callers', () => {
    const error = new ApiError(409, 'refused');
    assert.equal(error.status, 409);
    assert.equal(error.code, 'refused');
    assert.equal(error.message, 'refused');
    assert.deepEqual(error.body, { error: 'refused', message: null });
  });

  it('keeps the slot_conflict appointment ids from the response body', async () => {
    const response = new Response(
      JSON.stringify({
        error: 'slot_conflict',
        conflicts: [
          { role: 'operatory', appointment_id: 'appt-held' },
          { role: 'dentist', appointment_id: null },
        ],
      }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.equal(error.status, 409);
    assert.equal(error.code, 'slot_conflict');
    assert.equal(error.message, 'slot_conflict');
    assert.deepEqual(error.body, {
      error: 'slot_conflict',
      override_allowed: false,
      message: null,
      conflicts: [
        {
          role: 'operatory',
          appointment_id: 'appt-held',
          patient_name: null,
          starts_local: null,
          ends_local: null,
          office_id: null,
        },
        {
          role: 'dentist',
          appointment_id: null,
          patient_name: null,
          starts_local: null,
          ends_local: null,
          office_id: null,
        },
      ],
    });
  });

  it('keeps the slot_conflict patient name and local times', async () => {
    const response = new Response(
      JSON.stringify({
        error: 'slot_conflict',
        message: 'That time is no longer free.',
        conflicts: [
          {
            role: 'operatory',
            appointment_id: 'appt-held',
            patient_name: 'Amara Castellanos',
            starts_local: '2026-11-07T09:00:00',
            ends_local: '2026-11-07T10:00:00',
            office_id: 'office-1',
          },
        ],
      }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.deepEqual(error.body, {
      error: 'slot_conflict',
      override_allowed: false,
      message: 'That time is no longer free.',
      conflicts: [
        {
          role: 'operatory',
          appointment_id: 'appt-held',
          patient_name: 'Amara Castellanos',
          starts_local: '2026-11-07T09:00:00',
          ends_local: '2026-11-07T10:00:00',
          office_id: 'office-1',
        },
      ],
    });
  });

  it('keeps a staff message from the response body', async () => {
    const response = new Response(
      JSON.stringify({
        error: 'exam_does_not_fit',
        message: 'The dentist exam does not fit in this visit.',
      }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.equal(error.status, 409);
    assert.equal(error.code, 'exam_does_not_fit');
    assert.equal(error.message, 'exam_does_not_fit');
    assert.deepEqual(error.body, {
      error: 'exam_does_not_fit',
      message: 'The dentist exam does not fit in this visit.',
    });
  });

  it('keeps the replacement visit date and local times', async () => {
    const response = new Response(
      JSON.stringify({
        error: 'replacement_still_booked',
        message: 'The replacement visit is still booked.',
        date: '2027-01-04',
        starts_local: '2027-01-04T09:00:00',
        ends_local: '2027-01-04T10:00:00',
      }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.equal(error.code, 'replacement_still_booked');
    assert.deepEqual(error.body, {
      error: 'replacement_still_booked',
      message: 'The replacement visit is still booked.',
      date: '2027-01-04',
      starts_local: '2027-01-04T09:00:00',
      ends_local: '2027-01-04T10:00:00',
    });
  });

  it('keeps the displaced figure beside the EOB confirmation sentence', async () => {
    const response = new Response(
      JSON.stringify({
        error: 'eob_displaces_patient_payments',
        message: 'Delta is paying $40.00 that the patient already paid on DEMO-CRN. Move $40.00 of the patient\'s payments to credit?',
        displaced_cents: 4_000,
      }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.equal(error.code, 'eob_displaces_patient_payments');
    assert.deepEqual(error.body, {
      error: 'eob_displaces_patient_payments',
      message: 'Delta is paying $40.00 that the patient already paid on DEMO-CRN. Move $40.00 of the patient\'s payments to credit?',
      displaced_cents: 4_000,
    });
  });

  it('leaves a refusal plain when the displaced figure is not a number', async () => {
    const response = new Response(
      JSON.stringify({ error: 'eob_displaces_patient_payments', message: 'Move it?', displaced_cents: '4000' }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.deepEqual(error.body, { error: 'eob_displaces_patient_payments', message: 'Move it?' });
  });

  it('leaves a replacement message plain when the visit times are incomplete', async () => {
    const response = new Response(
      JSON.stringify({
        error: 'replacement_still_booked',
        message: 'The replacement visit is still booked.',
        date: '2027-01-04',
      }),
      { status: 409, headers: { 'content-type': 'application/json' } },
    );
    const error = await apiErrorFrom(response);
    assert.deepEqual(error.body, {
      error: 'replacement_still_booked',
      message: 'The replacement visit is still booked.',
    });
  });

  it('uses request_failed when the body is not json', async () => {
    const response = new Response('nope', { status: 500 });
    const error = await apiErrorFrom(response);
    assert.equal(error.code, 'request_failed');
    assert.deepEqual(error.body, { error: 'request_failed', message: null });
  });
});

describe('duplicate patient refusal', () => {
  it('keeps the candidates the server listed', async () => {
    const candidate = {
      person_id: 'person-1',
      patient_id: 'patient-1',
      display_name: 'Maya Chen',
      birth_date: '1991-04-12',
      mobile_phone: '5550142',
      chart_number: '1042',
    };
    const payload = { error: 'duplicate_patient', message: 'A match exists.', candidates: [candidate] };
    const error = await apiErrorFrom(new Response(JSON.stringify(payload), { status: 409 }));
    assert.equal(error.code, 'duplicate_patient');
    assert.deepEqual(error.candidates, [candidate]);
  });

  it('has no candidates on any other refusal', async () => {
    const error = await apiErrorFrom(new Response(JSON.stringify({ error: 'guardian_required', message: 'm' }), { status: 409 }));
    assert.deepEqual(error.candidates, []);
  });
});

describe('resource conflict metadata', () => {
  it('keeps the provider role and override permission', async () => {
    const payload = {
      error: 'resource_already_reserved',
      message: 'Current dentist is already committed.',
      role: 'dentist',
      override_allowed: true,
      conflicts: [],
    };
    const error = await apiErrorFrom(new Response(JSON.stringify(payload), { status: 409 }));
    assert.deepEqual(error.body, payload);
  });
});

describe('chart command posts', () => {
  it('hand the caller signal to fetch, and send none when the caller gives none', async () => {
    const seen: Array<AbortSignal | null | undefined> = [];
    const signal = new AbortController().signal;
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async (_path: string, init?: RequestInit) => {
      seen.push(init?.signal);
      return new Response(JSON.stringify({ command_ids: [], undoable: false }), { status: 200 });
    }) as typeof fetch;
    try {
      await runChartCommands('chart', 'key', [], signal);
      await runChartCommands('chart', 'key', []);
    } finally {
      globalThis.fetch = realFetch;
    }
    assert.equal(seen.length, 2);
    assert.equal(seen[0], signal);
    assert.equal(seen[1], undefined);
  });
});

describe('request responses', () => {
  it('rejects a 2xx response whose body is not json with ApiError status and request_failed', async () => {
    const realFetch = globalThis.fetch;
    try {
      for (const status of [200, 201]) {
        globalThis.fetch = (async () =>
          new Response('<html>proxy ok</html>', { status, headers: { 'content-type': 'text/html' } })) as typeof fetch;
        await assert.rejects(
          () => readMode(),
          (error: unknown) => {
            assert.ok(error instanceof ApiError);
            assert.equal(error.status, status);
            assert.equal(error.code, 'request_failed');
            assert.deepEqual(error.body, { error: 'request_failed', message: null });
            return true;
          },
        );
      }
    } finally {
      globalThis.fetch = realFetch;
    }
  });

  it('resolves a 2xx response with valid json', async () => {
    const payload = { mode: 'database', demo_users: [] };
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async () =>
      new Response(JSON.stringify(payload), { status: 200, headers: { 'content-type': 'application/json' } })) as typeof fetch;
    try {
      assert.deepEqual(await readMode(), payload);
    } finally {
      globalThis.fetch = realFetch;
    }
  });

  it('resolves a no-content sign-out response without parsing json', async () => {
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async () => new Response(null, { status: 204 })) as typeof fetch;
    try {
      assert.equal(await signOut(), undefined);
    } finally {
      globalThis.fetch = realFetch;
    }
  });

  it('rejects an error response whose body is not json with ApiError status and request_failed', async () => {
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async () => new Response('bad gateway', { status: 502 })) as typeof fetch;
    try {
      await assert.rejects(
        () => readMode(),
        (error: unknown) => {
          assert.ok(error instanceof ApiError);
          assert.equal(error.status, 502);
          assert.equal(error.code, 'request_failed');
          assert.deepEqual(error.body, { error: 'request_failed', message: null });
          return true;
        },
      );
    } finally {
      globalThis.fetch = realFetch;
    }
  });
});

describe('isUnreadableAnswer', () => {
  it('is true for an ApiError with a 2xx status and code request_failed', () => {
    assert.equal(isUnreadableAnswer(new ApiError(200, 'request_failed')), true);
    assert.equal(isUnreadableAnswer(new ApiError(204, 'request_failed')), true);
    assert.equal(isUnreadableAnswer(new ApiError(299, 'request_failed')), true);
  });

  it('is false for non-2xx statuses, other codes, and non-ApiError values', () => {
    assert.equal(isUnreadableAnswer(new ApiError(500, 'request_failed')), false);
    assert.equal(isUnreadableAnswer(new ApiError(409, 'conflict')), false);
    assert.equal(isUnreadableAnswer(new ApiError(200, 'other')), false);
    assert.equal(isUnreadableAnswer(new ApiError(199, 'request_failed')), false);
    assert.equal(isUnreadableAnswer(new ApiError(300, 'request_failed')), false);
    assert.equal(isUnreadableAnswer(new Error('failed')), false);
    assert.equal(isUnreadableAnswer(new SyntaxError('Unexpected token')), false);
    assert.equal(isUnreadableAnswer(null), false);
    assert.equal(isUnreadableAnswer(undefined), false);
  });
});
