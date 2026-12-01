import type { ChartEntryPayload, ChartNotePayload } from '../api/types.ts';
import { localDateOf } from '../menu/notes.ts';
import { localDateTime, shortDate } from '../time.ts';
import { notesAsStood } from './notesCard.ts';

export type ProgressFilter = 'all' | 'tooth' | 'notes' | 'planned' | 'completed';

export type ProgressRowState = 'planned' | 'completed' | 'existing' | 'condition' | 'note';

export type ProgressRow = {
  id: string;
  kind: 'entry' | 'note';
  date: string;
  dateLabel: string;
  sortOrder: number;
  state: ProgressRowState;
  badge: string;
  target: string;
  title: string;
  meta: string;
  entryId: string | null;
  unsigned: boolean;
  teeth: string[];
};

export type ProgressTimelineInput = {
  entries: readonly ChartEntryPayload[];
  notes: readonly ChartNotePayload[] | null;
  timeZone: string;
  viewedDay: string | null;
  filter: ProgressFilter;
  selectedTeeth: readonly (string | number)[];
};

function entryState(entry: ChartEntryPayload): ProgressRowState {
  if (entry.status === 'planned') return 'planned';
  if (entry.status === 'completed') return 'completed';
  if (entry.status === 'condition') return 'condition';
  return 'existing';
}

function entryBadge(state: ProgressRowState): string {
  switch (state) {
    case 'planned':
      return 'Plan';
    case 'completed':
      return 'Done';
    case 'condition':
      return 'Cond';
    case 'existing':
      return 'Exist';
    case 'note':
      return 'Note';
  }
}

function entryTarget(entry: ChartEntryPayload): string {
  if (entry.tooth !== null && entry.tooth !== '') {
    return entry.surfaces !== null && entry.surfaces !== '' ? `#${entry.tooth} ${entry.surfaces}` : `#${entry.tooth}`;
  }
  if (entry.region !== null && entry.region !== '') return entry.region.replaceAll('_', ' ');
  if (entry.region_kind !== null && entry.region_kind !== '') return entry.region_kind.replaceAll('_', ' ');
  return '';
}

function formatEntryDate(date: string): string {
  if (date === '' || date === '0001-01-01') return 'Undated';
  return shortDate(date);
}

export function buildProgressTimeline(input: ProgressTimelineInput): ProgressRow[] {
  const rows: ProgressRow[] = [];

  for (const entry of input.entries) {
    const state = entryState(entry);
    const teeth = entry.tooth !== null && entry.tooth !== '' ? [entry.tooth] : [];
    rows.push({
      id: `entry:${entry.id}`,
      kind: 'entry',
      date: entry.date === '0001-01-01' ? '' : entry.date,
      dateLabel: formatEntryDate(entry.date),
      sortOrder: entry.position,
      state,
      badge: entryBadge(state),
      target: entryTarget(entry),
      title: entry.label,
      meta: entry.provider ?? '',
      entryId: entry.id,
      unsigned: false,
      teeth,
    });
  }

  if (input.notes !== null) {
    const stood = notesAsStood([...input.notes], input.viewedDay, input.timeZone);
    stood.forEach((note, index) => {
      const date = localDateOf(input.timeZone, note.recorded_at);
      const signedLabel = note.signed === null ? 'Unsigned' : `Signed by ${note.signed.signer_name}`;
      const metaParts = [note.author_name, localDateTime(input.timeZone, note.recorded_at), signedLabel].filter(Boolean);
      rows.push({
        id: `note:${note.id}`,
        kind: 'note',
        date,
        dateLabel: shortDate(date),
        sortOrder: 1_000_000 + index,
        state: 'note',
        badge: 'Note',
        target: note.teeth.length > 0 ? note.teeth.map((t) => `#${t}`).join(', ') : '',
        title: note.body,
        meta: metaParts.join(' · '),
        entryId: null,
        unsigned: note.signed === null,
        teeth: [...note.teeth],
      });
    });
  }

  rows.sort((a, b) => b.date.localeCompare(a.date) || b.sortOrder - a.sortOrder || a.id.localeCompare(b.id));

  const selectedSet = new Set(input.selectedTeeth.map(String));
  return rows.filter((row) => {
    switch (input.filter) {
      case 'all':
        return true;
      case 'notes':
        return row.kind === 'note';
      case 'planned':
        return row.state === 'planned';
      case 'completed':
        return row.state === 'completed';
      case 'tooth':
        return selectedSet.size > 0 && row.teeth.some((tooth) => selectedSet.has(tooth));
    }
  });
}
