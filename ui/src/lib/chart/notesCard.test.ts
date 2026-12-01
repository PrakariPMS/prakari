import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ChartEntryPayload, ChartNotePayload } from '../api/types.ts';
import type { NoteRevisionPayload, NoteSignedPayload } from '../api/types.ts';
import { NOT_SIGNED, correctionReason, earlierRevisions, notesAsStood, notesCountText, procedureLabels, recentNotes, signedText } from './notesCard.ts';

function revision(eventId: string, body: string) {
  return {
    event_id: eventId,
    body,
    recorded_at: '2026-11-11 09:00:00',
    author_name: 'Dr. Cole',
    reason: null,
    corrects_signed_event_id: null,
    signed: null,
  };
}

const note: ChartNotePayload = {
  id: 'note-1',
  body: 'S: corrected',
  revision_event_id: 'rev-2',
  revision_hash: 'hash',
  recorded_at: '2026-11-11 10:00:00',
  author_name: 'Dr. Cole',
  provider_name: null,
  appointment_id: null,
  teeth: [],
  procedure_ids: [],
  signed: null,
  allowed_actions: [],
  revisions: [revision('rev-1', 'S: original'), revision('rev-2', 'S: corrected')],
};

function entry(overrides: Partial<ChartEntryPayload>): ChartEntryPayload {
  return {
    id: 'proc-1',
    stream: 'procedure',
    command_id: 'cmd',
    tooth: null,
    surfaces: null,
    region_kind: null,
    region: null,
    kind: 'completed',
    material: null,
    label: 'Prophy',
    status: 'completed',
    date: '2026-11-11',
    provider: null,
    position: 1,
    undoable_by_reader: false,
    undo_command_id: null,
    allowed_actions: [],
    enter_in_error_refusal: null,
    ...overrides,
  };
}

describe('notes card text', () => {
  it('lists the revisions before the current one, in order', () => {
    assert.deepEqual(earlierRevisions(note).map((item) => item.event_id), ['rev-1']);
  });

  it('keeps three revisions in the order they were written and leaves out the current one', () => {
    const three = { ...note, revision_event_id: 'rev-3', revisions: [revision('rev-1', 'a'), revision('rev-2', 'b'), revision('rev-3', 'c')] };
    assert.deepEqual(earlierRevisions(three).map((item) => item.body), ['a', 'b']);
  });

  it('gives the reason of the current revision and none when it was written without one', () => {
    const corrected = { ...note, revisions: [revision('rev-1', 'S: original'), { ...revision('rev-2', 'S: corrected'), reason: 'Wrong tooth' }] };
    assert.equal(correctionReason(corrected), 'Wrong tooth');
    assert.equal(correctionReason(note), null);
  });

  it('says who signed and when, or that the note is not signed', () => {
    assert.equal(
      signedText({ signer_name: 'Dr. Cole', signed_at: '2026-11-11 18:30:00' }, 'America/Los_Angeles'),
      'Signed by Dr. Cole · 2026-11-11 10:30',
    );
    assert.equal(signedText(null, 'UTC'), NOT_SIGNED);
  });

  it('labels the visit procedures by id and ignores findings and unknown ids', () => {
    const entries = [entry({}), entry({ id: 'proc-2', label: 'Exam' }), entry({ id: 'proc-1', stream: 'finding', label: 'Caries' })];
    assert.deepEqual(procedureLabels(['proc-2', 'proc-1', 'gone'], entries), ['Exam', 'Prophy']);
  });

  it('keeps only the most recently written note for the strip, and more on request, newest first', () => {
    const written = ['a', 'b', 'c'].map((id) => ({ ...note, id }));
    assert.deepEqual(recentNotes(written).map((item) => item.id), ['c']);
    assert.deepEqual(recentNotes(written, 2).map((item) => item.id), ['c', 'b']);
    assert.deepEqual(recentNotes([note]).map((item) => item.id), [note.id]);
  });

  it('counts the notes without promising a list the chart does not show', () => {
    assert.equal(notesCountText(1), '1 note');
    assert.equal(notesCountText(3), 'Newest of 3 notes');
  });
});

const OFFICE = 'America/Los_Angeles';
const VIEWED = '2026-01-15';
const EVENING_UTC = '2026-01-16 07:30:00';
const AFTER_MIDNIGHT_UTC = '2026-01-16 08:30:00';

function stoodRevision(eventId: string, body: string, recordedAt: string, signed: NoteSignedPayload | null = null, reason: string | null = null): NoteRevisionPayload {
  return {
    event_id: eventId,
    body,
    recorded_at: recordedAt,
    author_name: 'Dr. Cole',
    reason,
    corrects_signed_event_id: null,
    signed,
  };
}

function stoodNote(id: string, revisions: NoteRevisionPayload[], body = revisions.at(-1)?.body ?? '', recordedAt = revisions.at(-1)?.recorded_at ?? ''): ChartNotePayload {
  const current = revisions.at(-1);
  return {
    id,
    body,
    revision_event_id: current?.event_id ?? 'rev',
    revision_hash: `hash-${id}`,
    recorded_at: recordedAt,
    author_name: current?.author_name ?? 'Dr. Cole',
    provider_name: 'Dr. Rao',
    appointment_id: 'appt-1',
    teeth: ['14'],
    procedure_ids: ['proc-9'],
    signed: current?.signed ?? null,
    allowed_actions: ['sign', 'correct'],
    revisions,
  };
}

describe('notes as they stood on a viewed day', () => {
  it('lists a note written before the viewed day and one written at 23:30 that office evening, and drops one written at 00:30 the next office day', () => {
    const before = stoodNote('before', [stoodRevision('before-rev', 'Written the day before', '2026-01-14 20:00:00')]);
    const evening = stoodNote('evening', [stoodRevision('evening-rev', 'Written late that evening', EVENING_UTC)]);
    const bareEvening = stoodNote('bare-evening', [], 'Written late with no revision list', EVENING_UTC);
    const afterOfficeMidnight = stoodNote('after-midnight', [stoodRevision('after-rev', 'Written after office midnight', AFTER_MIDNIGHT_UTC)]);
    const tokyoAfterMidnight = stoodNote('tokyo-after', [stoodRevision('tokyo-rev', 'Written after Tokyo midnight', '2026-01-15 15:30:00')]);
    const stood = notesAsStood([before, evening, bareEvening, afterOfficeMidnight], VIEWED, OFFICE);
    assert.deepEqual(
      stood.map((item) => [item.id, item.body, item.recorded_at, item.revision_event_id]),
      [
        ['before', 'Written the day before', '2026-01-14 20:00:00', 'before-rev'],
        ['evening', 'Written late that evening', EVENING_UTC, 'evening-rev'],
        ['bare-evening', 'Written late with no revision list', EVENING_UTC, 'rev'],
      ],
    );
    assert.deepEqual(notesAsStood([tokyoAfterMidnight], VIEWED, 'Asia/Tokyo'), []);
  });

  it('shows the earlier text when the correction was recorded after the viewed day', () => {
    const signedThen: NoteSignedPayload = { signer_name: 'Dr. Cole', signed_at: '2026-01-14 21:00:00' };
    const note = stoodNote('corrected-later', [
      stoodRevision('rev-1', 'Earlier text', '2026-01-14 20:00:00', signedThen),
      stoodRevision('rev-2', 'Corrected text', '2026-01-16 18:00:00', null, 'Wrong tooth'),
    ]);
    const [stood] = notesAsStood([note], VIEWED, OFFICE);
    assert.equal(stood.body, 'Earlier text');
    assert.equal(stood.recorded_at, '2026-01-14 20:00:00');
    assert.equal(stood.author_name, 'Dr. Cole');
    assert.equal(stood.revision_event_id, 'rev-1');
    assert.deepEqual(stood.signed, signedThen);
    assert.deepEqual(stood.revisions.map((item) => [item.event_id, item.body, item.reason, item.signed]), [
      ['rev-1', 'Earlier text', null, signedThen],
    ]);
    assert.deepEqual([stood.teeth, stood.procedure_ids, stood.provider_name, stood.allowed_actions], [['14'], ['proc-9'], 'Dr. Rao', ['sign', 'correct']]);
  });

  it('shows the corrected text when the correction was recorded before the viewed day', () => {
    const note = stoodNote('corrected-before', [
      stoodRevision('rev-1', 'Earlier text', '2026-01-13 20:00:00'),
      stoodRevision('rev-2', 'Corrected text', '2026-01-14 20:00:00', null, 'Wrong tooth'),
    ]);
    const [stood] = notesAsStood([note], VIEWED, OFFICE);
    assert.equal(stood.body, 'Corrected text');
    assert.equal(stood.recorded_at, '2026-01-14 20:00:00');
    assert.equal(stood.revision_event_id, 'rev-2');
    assert.equal(stood.revisions.find((item) => item.event_id === 'rev-2')?.reason, 'Wrong tooth');
    assert.deepEqual(stood.revisions.map((item) => item.body), ['Earlier text', 'Corrected text']);
  });

  it('hides a signature recorded after the viewed office day and keeps one recorded at 23:30 that office evening', () => {
    const signedAfter = stoodNote('signed-after', [
      stoodRevision('rev-after', 'Signed the next office day', '2026-01-14 20:00:00', { signer_name: 'Dr. Cole', signed_at: AFTER_MIDNIGHT_UTC }),
    ]);
    const signedEvening = stoodNote('signed-evening', [
      stoodRevision('rev-evening', 'Signed late that evening', '2026-01-14 20:00:00', { signer_name: 'Dr. Naomi Abernathy', signed_at: EVENING_UTC }),
    ]);
    const [hidden, kept] = notesAsStood([signedAfter, signedEvening], VIEWED, OFFICE);
    assert.equal(hidden.body, 'Signed the next office day');
    assert.equal(hidden.signed, null);
    assert.equal(hidden.revisions[0].signed, null);
    assert.deepEqual(kept.signed, { signer_name: 'Dr. Naomi Abernathy', signed_at: EVENING_UTC });
  });

  it('returns every note with its latest text when the viewed day is null', () => {
    const notes = [
      stoodNote('kept', [
        stoodRevision('rev-1', 'Earlier text', '2026-01-14 20:00:00'),
        stoodRevision('rev-2', 'Corrected text', '2026-01-16 18:00:00'),
      ]),
      stoodNote('later', [stoodRevision('later-rev', 'Written after office midnight', AFTER_MIDNIGHT_UTC)]),
    ];
    assert.deepEqual(notesAsStood(notes, null, OFFICE), notes);
  });
});
