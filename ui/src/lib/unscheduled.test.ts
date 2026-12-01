import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { CancelledVisitPayload, ShortNoticePayload } from './api/types.ts';
import {
  asapLabel,
  asapRows,
  chooseOptions,
  NOTHING_TO_DO,
  rebookAllowed,
  rowActions,
  unscheduledLabel,
  visitChoice,
} from './unscheduled.ts';

function cancelled(id: string, patch: Partial<CancelledVisitPayload>): CancelledVisitPayload {
  return {
    appointment_id: id,
    chart_id: 'chart-' + id,
    patient_id: 'patient-' + id,
    patient_name: 'Name ' + id,
    office_id: 'office-' + id,
    starts_local: '2031-03-04T09:30:00',
    ends_local: '2031-03-04T10:30:00',
    status: 'cancelled',
    cancel_reason: null,
    appointment_type_id: 'type-' + id,
    allowed_actions: ['rebook'],
    ...patch,
  };
}

function asap(id: string, patch: Partial<ShortNoticePayload>): ShortNoticePayload {
  return {
    appointment_id: id,
    chart_id: 'chart-' + id,
    office_id: 'office-' + id,
    starts_local: '2031-03-05T14:15:00',
    items: [],
    ...patch,
  };
}

const TYPED = cancelled('t', { patient_name: 'Tess Typed', cancel_reason: 'schedule_conflict' });
const UNTYPED = cancelled('u', {
  patient_name: 'Una Untyped',
  status: 'no-show',
  starts_local: '2031-03-06T08:00:00',
  appointment_type_id: null,
  allowed_actions: [],
});
const REPLACEABLE_ELSEWHERE = cancelled('r', { patient_name: 'Rey Replace', allowed_actions: ['rebook', 'cancel'] });

describe('unscheduled list', () => {
  it('offers rebook exactly when the server lists it among the allowed actions', () => {
    assert.equal(rebookAllowed(TYPED), true);
    assert.equal(rebookAllowed(REPLACEABLE_ELSEWHERE), true);
    assert.equal(rebookAllowed(UNTYPED), false);
  });

  it('offers the rebook action only on a row that allows it', () => {
    assert.deepEqual(rowActions(TYPED), [{ id: 'rebook', label: 'Rebook', glyph: 'calendar', key: 'r' }]);
    assert.deepEqual(rowActions(UNTYPED), []);
  });

  it('labels a row with the patient, the date and time and the status as the server gave it', () => {
    assert.equal(unscheduledLabel(TYPED, false), 'Tess Typed · 2031-03-04 09:30 · cancelled · schedule conflict');
    assert.equal(unscheduledLabel(UNTYPED, false), 'Una Untyped · 2031-03-06 08:00 · no-show');
  });

  it('appends the cancel reason in words after the status and appends nothing when the reason is absent', () => {
    assert.equal(
      unscheduledLabel(cancelled('maya', { patient_name: 'Maya Chen', starts_local: '2026-12-02T09:30:00', cancel_reason: 'schedule_conflict' }), false),
      'Maya Chen · 2026-12-02 09:30 · cancelled · schedule conflict',
    );
    assert.equal(
      unscheduledLabel(cancelled('ill', { patient_name: 'Ivy Ill', starts_local: '2026-12-03T10:00:00', cancel_reason: 'illness' }), false),
      'Ivy Ill · 2026-12-03 10:00 · cancelled · illness',
    );
    assert.equal(
      unscheduledLabel(cancelled('cost', { patient_name: 'Cora Cost', starts_local: '2026-12-04T11:15:00', cancel_reason: 'cost' }), false),
      'Cora Cost · 2026-12-04 11:15 · cancelled · cost',
    );
    assert.equal(
      unscheduledLabel(cancelled('other', { patient_name: 'Otto Other', starts_local: '2026-12-05T16:45:00', cancel_reason: 'other' }), false),
      'Otto Other · 2026-12-05 16:45 · cancelled · other',
    );
    assert.equal(
      unscheduledLabel(cancelled('none', { patient_name: 'Nora None', cancel_reason: null }), false),
      'Nora None · 2031-03-04 09:30 · cancelled',
    );
    assert.equal(
      unscheduledLabel(cancelled('unknown', { patient_name: 'Uma Unknown', cancel_reason: 'vacation' }), false),
      'Uma Unknown · 2031-03-04 09:30 · cancelled',
    );
  });

  it('masks the patient name under privacy', () => {
    assert.equal(unscheduledLabel(TYPED, true), 'T. Typed · 2031-03-04 09:30 · cancelled · schedule conflict');
  });

  it('labels an ASAP row by its time and the number of procedures it holds', () => {
    assert.equal(
      asapLabel(asap('x', { items: [{ plan_item_id: 'p', procedure_id: null }, { plan_item_id: null, procedure_id: 'q' }] })),
      'ASAP · 2031-03-05 14:15 · 2 procedures',
    );
    assert.equal(asapLabel(asap('y', { items: [{ plan_item_id: 'p', procedure_id: null }] })), 'ASAP · 2031-03-05 14:15 · 1 procedure');
    assert.equal(asapLabel(asap('z', {})), 'ASAP · 2031-03-05 14:15');
  });

  it('lists cancelled rows first then ASAP rows, each under its own prefixed id', () => {
    const rows = chooseOptions([TYPED, UNTYPED], [asap('x', {})], false);
    assert.deepEqual(
      rows.map((row) => row.id),
      ['cancelled:t', 'cancelled:u', 'asap:x'],
    );
    assert.equal(rows[2].label, 'ASAP · 2031-03-05 14:15');
  });

  it('reads a chosen id back to the list it came from', () => {
    assert.deepEqual(visitChoice('cancelled:t'), { list: 'cancelled', appointmentId: 't' });
    assert.deepEqual(visitChoice('asap:x'), { list: 'asap', appointmentId: 'x' });
    assert.equal(visitChoice('other:x'), null);
  });

  it('turns each ASAP row into the visit, office and day to show', () => {
    assert.deepEqual(asapRows([asap('x', { office_id: 'o1', starts_local: '2031-03-05T14:15:00' })]), [
      { appointmentId: 'x', officeId: 'o1', date: '2031-03-05' },
    ]);
  });

  it('says nothing can be done when a row has no action', () => {
    assert.equal(NOTHING_TO_DO, 'No action is available for this visit.');
  });
});
