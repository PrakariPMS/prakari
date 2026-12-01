import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import type { AppointmentPayload } from './api/types.ts';
import {
  digitKeyIndex,
  isNameFilterChar,
  matchingAppointmentIds,
  stepColumnIndex,
  visibleColumnCards,
} from './scheduleJump.ts';

function card(id: string, name: string, startsLocal: string): AppointmentPayload {
  return {
    appointment_id: id,
    patient_id: `p-${id}`,
    patient_name: name,
    starts_local: startsLocal,
    ends_local: startsLocal,
    status: 'booked',
    confirmation: 'unconfirmed',
    flow: null,
    allowed_actions: [],
    reservations: [],
    appointment_type: null,
    chart_id: null,
    chart_number: null,
    birth_date: null,
    asap: false,
    short_notice: false,
    note: null,
    plan_items: [],
    lab_cases: [],
    alerts: [],
    has_medical_alert: false,
    forms_missing: 0,
    deposit_required_cents: null,
    deposit_collected_cents: 0,
    unverified_coverage: false,
    family_balance_cents: 0,
    out_of_network_plan: null,
  } as unknown as AppointmentPayload;
}

describe('matchingAppointmentIds', () => {
  const cards = [
    card('b', 'Noor Abdelrahman', '2026-11-28T13:15:00'),
    card('a', 'Jasper Quill', '2026-11-28T13:00:00'),
    card('c', 'Felix Okonkwo-Bell', '2026-11-28T14:45:00'),
  ];

  it('matches case-insensitively and returns chronologically ordered ids', () => {
    assert.deepEqual(matchingAppointmentIds(cards, 'noor', false), ['b']);
    assert.deepEqual(matchingAppointmentIds(cards, 'el', false), ['b', 'c']);
    assert.deepEqual(matchingAppointmentIds(cards, '', false), []);
  });

  it('matches against masked display names under privacy mode', () => {
    assert.deepEqual(matchingAppointmentIds(cards, 'noor', true), []);
    assert.deepEqual(matchingAppointmentIds(cards, 'abdelrahman', true), ['b']);
  });
});

describe('isNameFilterChar & digitKeyIndex', () => {
  it('starts on bare letters and allows spaces/hyphens/apostrophes once active', () => {
    assert.equal(isNameFilterChar({ key: 'n' }, false), true);
    assert.equal(isNameFilterChar({ key: 'N' }, false), true);
    assert.equal(isNameFilterChar({ key: ' ' }, false), false);
    assert.equal(isNameFilterChar({ key: ' ' }, true), true);
    assert.equal(isNameFilterChar({ key: '-' }, true), true);
    assert.equal(isNameFilterChar({ key: 'n', metaKey: true }, false), false);
  });

  it('maps unmodified digits 1-9 to 0-based indices', () => {
    assert.equal(digitKeyIndex({ key: '1' }), 0);
    assert.equal(digitKeyIndex({ key: '9' }), 8);
    assert.equal(digitKeyIndex({ key: '0' }), null);
    assert.equal(digitKeyIndex({ key: '3', shiftKey: true }), null);
  });
});

describe('visibleColumnCards & stepColumnIndex', () => {
  it('returns only cards overlapping the visible scroll viewport in top-down order', () => {
    const positioned = [
      { id: 'early', top: 0, height: 100 },
      { id: 'mid2', top: 360, height: 120 },
      { id: 'mid1', top: 200, height: 120 },
      { id: 'late', top: 900, height: 120 },
    ];
    assert.deepEqual(visibleColumnCards(positioned, 180, 500, 56), ['mid1', 'mid2']);
  });

  it('wraps column index cleanly in both directions', () => {
    assert.equal(stepColumnIndex(0, 4, -1), 3);
    assert.equal(stepColumnIndex(3, 4, 1), 0);
    assert.equal(stepColumnIndex(1, 4, 1), 2);
  });
});
