import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import type { ChartEntryPayload, ChartNotePayload } from '../api/types.ts';
import { buildProgressTimeline } from './progressTimeline.ts';

function makeEntry(overrides: Partial<ChartEntryPayload>): ChartEntryPayload {
  return {
    id: 'e1',
    stream: { procedure: 'p1' },
    command_id: 'c1',
    tooth: '14',
    surfaces: 'MO',
    region_kind: null,
    region: null,
    kind: 'resin',
    material: 'composite',
    label: 'Resin composite two surfaces',
    status: 'completed',
    date: '2026-11-20',
    provider: 'Dr. Naomi Abernathy',
    position: 10,
    undoable_by_reader: false,
    undo_command_id: null,
    allowed_actions: [],
    enter_in_error_refusal: null,
    ...overrides,
  };
}

function makeNote(overrides: Partial<ChartNotePayload>): ChartNotePayload {
  return {
    id: 'n1',
    body: 'Patient tolerated crown prep well.',
    revision_event_id: 'ev1',
    revision_hash: 'h1',
    recorded_at: '2026-11-22T18:00:00Z',
    author_name: 'Dr. Naomi Abernathy',
    provider_name: 'Dr. Naomi Abernathy',
    appointment_id: null,
    teeth: ['14'],
    procedure_ids: [],
    signed: null,
    allowed_actions: [],
    revisions: [],
    ...overrides,
  };
}

describe('buildProgressTimeline', () => {
  const entries = [
    makeEntry({ id: 'e1', date: '2026-11-20', status: 'completed', tooth: '14' }),
    makeEntry({ id: 'e2', date: '2026-11-24', status: 'planned', tooth: '19', surfaces: null, label: 'Crown - porcelain' }),
  ];
  const notes = [makeNote({ id: 'n1', recorded_at: '2026-11-22T18:00:00Z', teeth: ['14'] })];

  it('interleaves entries and notes newest-first', () => {
    const rows = buildProgressTimeline({
      entries,
      notes,
      timeZone: 'America/Chicago',
      viewedDay: null,
      filter: 'all',
      selectedTeeth: [],
    });
    assert.deepEqual(
      rows.map((r) => r.id),
      ['entry:e2', 'note:n1', 'entry:e1'],
    );
    assert.equal(rows[1].unsigned, true);
  });

  it('filters by selected tooth, notes, planned, and completed', () => {
    const byTooth = buildProgressTimeline({
      entries,
      notes,
      timeZone: 'America/Chicago',
      viewedDay: null,
      filter: 'tooth',
      selectedTeeth: [14],
    });
    assert.deepEqual(
      byTooth.map((r) => r.id),
      ['note:n1', 'entry:e1'],
    );

    const onlyNotes = buildProgressTimeline({
      entries,
      notes,
      timeZone: 'America/Chicago',
      viewedDay: null,
      filter: 'notes',
      selectedTeeth: [],
    });
    assert.deepEqual(onlyNotes.map((r) => r.id), ['note:n1']);

    const onlyPlanned = buildProgressTimeline({
      entries,
      notes,
      timeZone: 'America/Chicago',
      viewedDay: null,
      filter: 'planned',
      selectedTeeth: [],
    });
    assert.deepEqual(onlyPlanned.map((r) => r.id), ['entry:e2']);

    const onlyCompleted = buildProgressTimeline({
      entries,
      notes,
      timeZone: 'America/Chicago',
      viewedDay: null,
      filter: 'completed',
      selectedTeeth: [],
    });
    assert.deepEqual(onlyCompleted.map((r) => r.id), ['entry:e1']);
  });
});
