import type { ChartEntryPayload, ChartNotePayload, NoteRevisionPayload, NoteSignedPayload } from '../api/types.ts';
import { localDateOf } from '../menu/notes.ts';
import { localDateTime } from '../time.ts';

export const NOT_SIGNED = 'Not signed';

export function signedText(signed: NoteSignedPayload | null, timeZone: string): string {
  return signed === null ? NOT_SIGNED : `Signed by ${signed.signer_name} · ${localDateTime(timeZone, signed.signed_at)}`;
}

export function earlierRevisions(note: ChartNotePayload): NoteRevisionPayload[] {
  return note.revisions.filter((revision) => revision.event_id !== note.revision_event_id);
}

export function procedureLabels(ids: readonly string[], entries: readonly ChartEntryPayload[]): string[] {
  return ids.flatMap((id) => {
    const entry = entries.find((item) => item.stream === 'procedure' && item.id === id);
    return entry === undefined ? [] : [entry.label];
  });
}

export function correctionReason(note: ChartNotePayload): string | null {
  return note.revisions.find((revision) => revision.event_id === note.revision_event_id)?.reason ?? null;
}

export const RECENT_NOTES = 1;

export function recentNotes(notes: readonly ChartNotePayload[], count: number = RECENT_NOTES): ChartNotePayload[] {
  return [...notes].reverse().slice(0, count);
}

export function notesCountText(count: number): string {
  return count === 1 ? '1 note' : `Newest of ${count} notes`;
}

function onOfficeDay(timeZone: string, stamp: string, viewedDay: string): boolean {
  return localDateOf(timeZone, stamp) <= viewedDay;
}

function signatureAsOf(signed: NoteSignedPayload | null, viewedDay: string, timeZone: string): NoteSignedPayload | null {
  if (signed === null || !onOfficeDay(timeZone, signed.signed_at, viewedDay)) return null;
  return signed;
}

function revisionOnDay(revision: NoteRevisionPayload, viewedDay: string, timeZone: string): NoteRevisionPayload {
  const signed = signatureAsOf(revision.signed, viewedDay, timeZone);
  return signed === revision.signed ? revision : { ...revision, signed };
}

function firstWrittenAt(note: ChartNotePayload): string {
  return note.revisions.reduce(
    (earliest, revision) => (revision.recorded_at < earliest ? revision.recorded_at : earliest),
    note.revisions[0]?.recorded_at ?? note.recorded_at,
  );
}

function chosenRevision(note: ChartNotePayload, viewedDay: string, timeZone: string): NoteRevisionPayload | null {
  let chosen = -1;
  note.revisions.forEach((revision, index) => {
    if (!onOfficeDay(timeZone, revision.recorded_at, viewedDay)) return;
    if (chosen < 0 || revision.recorded_at >= note.revisions[chosen].recorded_at) chosen = index;
  });
  return chosen < 0 ? null : note.revisions[chosen];
}

function noteAsStood(note: ChartNotePayload, viewedDay: string, timeZone: string): ChartNotePayload | null {
  if (!onOfficeDay(timeZone, firstWrittenAt(note), viewedDay)) return null;
  const chosen = chosenRevision(note, viewedDay, timeZone);
  if (chosen === null) {
    const signed = signatureAsOf(note.signed, viewedDay, timeZone);
    return signed === note.signed ? note : { ...note, signed };
  }
  return {
    ...note,
    body: chosen.body,
    recorded_at: chosen.recorded_at,
    author_name: chosen.author_name,
    revision_event_id: chosen.event_id,
    signed: signatureAsOf(chosen.signed, viewedDay, timeZone),
    revisions: note.revisions
      .filter((revision) => onOfficeDay(timeZone, revision.recorded_at, viewedDay))
      .map((revision) => revisionOnDay(revision, viewedDay, timeZone)),
  };
}

export function notesAsStood(notes: readonly ChartNotePayload[], viewedDay: string | null, timeZone: string): ChartNotePayload[] {
  if (viewedDay === null) return [...notes];
  return notes.flatMap((note) => {
    const stood = noteAsStood(note, viewedDay, timeZone);
    return stood === null ? [] : [stood];
  });
}
