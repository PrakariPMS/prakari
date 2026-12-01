import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { AppointmentPayload } from './api/types.ts';
import { attentionIds, attentionLabel, attentionOptions, attentionQueues, dimmedIds } from './attention.ts';

function card(id: string, patch: Partial<AppointmentPayload>): AppointmentPayload {
  return {
    appointment_id: id,
    chart_id: 'chart-' + id,
    patient_id: 'patient-' + id,
    patient_name: 'Name ' + id,
    chart_number: null,
    birth_date: null,
    plan_name: null,
    balance_cents: null,
    lab: null,
    alerts: [],
    appointment_type: null,
    starts_local: '2031-03-04T09:00:00',
    ends_local: '2031-03-04T10:00:00',
    status: 'scheduled',
    confirmation: 'confirmed',
    asap: false,
    time_review: false,
    procedure_codes: [],
    items: [],
    medical_alert: false,
    operatory_id: null,
    provider_segments: [],
    flow: null,
    arrived_at: null,
    allowed_actions: [],
    undo: null,
    ...patch,
  };
}

const CARDS = [
  card('a', { confirmation: 'unconfirmed', allowed_actions: ['confirm', 'cancel'] }),
  card('b', { confirmation: 'confirmed', time_review: true, allowed_actions: ['cancel'] }),
  card('c', { confirmation: 'unconfirmed', time_review: true, allowed_actions: ['confirm'] }),
  card('d', { confirmation: 'unconfirmed', allowed_actions: ['cancel'] }),
  card('e', { confirmation: 'left message', allowed_actions: ['confirm'] }),
  card('f', { confirmation: 'confirmed', medical_alert: true }),
  card('g', { confirmation: 'unconfirmed', time_review: true, medical_alert: true, allowed_actions: ['confirm'] }),
];

describe('needs attention queues', () => {
  it('puts an unconfirmed visit in the unconfirmed queue only when the server still allows confirming it', () => {
    assert.deepEqual([...attentionIds(CARDS, 'unconfirmed')].sort(), ['a', 'c', 'g']);
  });

  it('puts a visit whose time needs review in the time review queue whatever its confirmation', () => {
    assert.deepEqual([...attentionIds(CARDS, 'time_review')].sort(), ['b', 'c', 'g']);
  });

  it('puts a visit with a medical alert in the medical alert review queue whatever its confirmation', () => {
    assert.deepEqual([...attentionIds(CARDS, 'medical_alert')].sort(), ['f', 'g']);
  });

  it('counts each queue and names it', () => {
    assert.deepEqual(attentionQueues(CARDS), [
      { queue: 'unconfirmed', label: 'Unconfirmed', count: 3 },
      { queue: 'time_review', label: 'Time needs review', count: 3 },
      { queue: 'medical_alert', label: 'Medical alert review', count: 2 },
      { queue: 'lab_overdue', label: 'Lab not back', count: 0 },
    ]);
    assert.deepEqual(attentionQueues([CARDS[0]]), [
      { queue: 'unconfirmed', label: 'Unconfirmed', count: 1 },
      { queue: 'time_review', label: 'Time needs review', count: 0 },
      { queue: 'medical_alert', label: 'Medical alert review', count: 0 },
      { queue: 'lab_overdue', label: 'Lab not back', count: 0 },
    ]);
  });

  it('offers only queues that have visits, with the count in the label', () => {
    assert.deepEqual(attentionOptions([CARDS[1]]), [
      { id: 'time_review', label: 'Time needs review (1)', glyph: 'clock', key: 't' },
    ]);
    assert.deepEqual(attentionOptions(CARDS), [
      { id: 'unconfirmed', label: 'Unconfirmed (3)', glyph: 'check', key: 'u' },
      { id: 'time_review', label: 'Time needs review (3)', glyph: 'clock', key: 't' },
      { id: 'medical_alert', label: 'Medical alert review (2)', glyph: 'eye', key: 'm' },
    ]);
    assert.deepEqual(attentionOptions([CARDS[4]]), []);
  });

  it('labels the filter pill by queue', () => {
    assert.equal(attentionLabel('unconfirmed'), 'Unconfirmed');
    assert.equal(attentionLabel('time_review'), 'Time needs review');
    assert.equal(attentionLabel('medical_alert'), 'Medical alert review');
    assert.equal(attentionLabel('lab_overdue'), 'Lab not back');
  });

  it('dims every card outside the filter and none when no filter is set', () => {
    assert.deepEqual([...dimmedIds(CARDS, 'unconfirmed')].sort(), ['b', 'd', 'e', 'f']);
    assert.deepEqual([...dimmedIds(CARDS, 'time_review')].sort(), ['a', 'd', 'e', 'f']);
    assert.deepEqual([...dimmedIds(CARDS, 'medical_alert')].sort(), ['a', 'b', 'c', 'd', 'e']);
    assert.deepEqual([...dimmedIds(CARDS, null)], []);
  });
});
