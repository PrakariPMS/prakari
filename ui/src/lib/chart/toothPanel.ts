import type { ChartEntryPayload, ChartNotePayload, HistoryDatePayload, MaterialPayload, OpenPlannedItemPayload, ProcedureCodePayload } from '../api/types.ts';
import { localDateOf } from '../menu/notes.ts';
import { findingLabel, findingName } from './findingLabels.ts';
import { notesAsStood } from './notesCard.ts';
import type { FindingType } from './quickLine.ts';
import { sortTeeth } from './selection.ts';

export type PanelState = 'existing' | 'completed' | 'planned' | 'condition' | 'note';

export type PanelRow = {
  key: string;
  entryId: string | null;
  state: PanelState;
  date: string | null;
  lead: string;
  what: string;
  by: string | null;
  text: string;
};

export type PanelColumn = { key: string; title: string; rows: PanelRow[] };

export const SELECT_A_TOOTH = 'Select a tooth (arrows, or a digit) to see what is behind each symbol.';
export const MOUTH_TITLE = 'Mouth';
export const PLANNED_LABEL = 'PLANNED';
export const NOTHING_RECORDED = 'None';

const COLUMN_TITLES: readonly [PanelState, string][] = [
  ['existing', 'Existing'],
  ['completed', 'Completed'],
  ['planned', 'Planned'],
  ['condition', 'Conditions'],
  ['note', 'Notes'],
];

const EXISTING_PREFIX = 'existing_';
const RESTORATION_FINDING = 'existing_restoration';
const UNKNOWN_MATERIAL = 'unknown';

export function panelTitle(selected: readonly string[]): string {
  const teeth = sortTeeth(selected);
  if (teeth.length === 0) return '';
  if (teeth.length === 1) return `Tooth ${teeth[0]}`;
  const numbers = teeth.map(Number);
  const contiguous = numbers.every((value, index) => Number.isInteger(value) && (index === 0 || value === numbers[index - 1] + 1));
  if (contiguous) return `Selected ${teeth[0]}–${teeth.at(-1)}`;
  return `Selected ${teeth.join(', ')}`;
}

export function entryState(entry: Pick<ChartEntryPayload, 'stream' | 'kind'>): PanelState {
  if (entry.stream === 'procedure') return 'completed';
  return entry.kind.startsWith(EXISTING_PREFIX) ? 'existing' : 'condition';
}

function codeText(code: ProcedureCodePayload | undefined, fallback: string): string {
  if (code === undefined) return fallback;
  return code.label === '' || code.label === code.code ? code.code : `${code.code} ${code.label}`;
}

function withSurfaces(text: string, surfaces: string | null): string {
  return surfaces ? `${text} · ${surfaces}` : text;
}

export function materialName(material: MaterialPayload | null): string | null {
  if (material === null || material === UNKNOWN_MATERIAL) return null;
  const words = material.replaceAll('_', ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function placed(tooth: string, many: boolean, what: string): string {
  return many ? `#${tooth} · ${what}` : what;
}

function panelRow(row: Omit<PanelRow, 'text'>): PanelRow {
  return { ...row, text: [row.lead, row.what, row.by ?? ''].filter((part) => part !== '').join(' · ') };
}

function findingText(kind: string): string {
  return findingLabel(kind as FindingType) === undefined ? kind : findingName(kind as FindingType);
}

function entryBase(entry: ChartEntryPayload, codes: readonly ProcedureCodePayload[]): string {
  if (entry.stream === 'finding') return findingText(entry.kind);
  return codeText(codes.find((code) => code.code === entry.label), entry.label || entry.kind);
}

function entryWhat(entry: ChartEntryPayload, codes: readonly ProcedureCodePayload[]): string {
  const material = materialName(entry.material);
  const namedByMaterial = entry.kind === RESTORATION_FINDING && material !== null;
  const parts = namedByMaterial ? [material ?? ''] : [entryBase(entry, codes), material ?? ''];
  return withSurfaces(parts.filter((part) => part !== '').join(' · '), entry.surfaces);
}

function newestFirst(left: PanelRow, right: PanelRow): number {
  const leftDate = left.date ?? '';
  const rightDate = right.date ?? '';
  return leftDate < rightDate ? 1 : leftDate > rightDate ? -1 : 0;
}

function firstLine(body: string): string {
  return body.split('\n').find((line) => line.trim() !== '')?.trim() ?? '';
}

export function toothPanelColumns(input: {
  teeth: readonly string[];
  entries: readonly ChartEntryPayload[];
  plannedItems: readonly OpenPlannedItemPayload[];
  notes: readonly ChartNotePayload[];
  codes: readonly ProcedureCodePayload[];
  timeZone: string;
  viewedDay: string | null;
}): PanelColumn[] {
  const teeth = new Set(input.teeth);
  const many = teeth.size > 1;
  const rows: PanelRow[] = [];
  const viewedDay = input.viewedDay;
  const entries = viewedDay === null ? input.entries : input.entries.filter((entry) => entry.date <= viewedDay);
  const plannedItems = viewedDay === null ? input.plannedItems : [];
  for (const tooth of sortTeeth([...teeth])) {
    for (const entry of [...entries].reverse()) {
      if (entry.tooth !== tooth) continue;
      rows.push(
        panelRow({
          key: `${entry.stream}-${entry.id}`,
          entryId: entry.id,
          state: entryState(entry),
          date: entry.date,
          lead: entry.date,
          what: placed(tooth, many, entryWhat(entry, input.codes)),
          by: entry.provider,
        }),
      );
    }
    for (const item of plannedItems) {
      if (item.target.tooth !== tooth) continue;
      const what = withSurfaces(codeText(input.codes.find((code) => code.id === item.procedure_code_id), item.label), item.target.surfaces);
      rows.push(
        panelRow({
          key: `plan-${item.plan_item_id}`,
          entryId: null,
          state: 'planned',
          date: null,
          lead: PLANNED_LABEL,
          what: placed(tooth, many, what),
          by: null,
        }),
      );
    }
  }
  for (const note of [...notesAsStood(input.notes, viewedDay, input.timeZone)].reverse()) {
    if (!note.teeth.some((tooth) => teeth.has(tooth))) continue;
    const date = localDateOf(input.timeZone, note.recorded_at);
    rows.push(panelRow({ key: `note-${note.id}`, entryId: null, state: 'note', date, lead: date, what: firstLine(note.body), by: null }));
  }
  return COLUMN_TITLES.map(([key, title]) => ({
    key,
    title,
    rows: rows.filter((row) => row.state === key).sort(newestFirst),
  }));
}

export const HISTORY_LABELS: Readonly<Record<string, string>> = {
  prophy: 'Prophy',
  srp: 'SRP',
  exam: 'Exam',
  bitewings: 'BWX',
  full_mouth: 'FMX',
  panoramic: 'Pano',
  periapical: 'PA',
};

export function mouthColumns(dates: readonly HistoryDatePayload[]): PanelColumn[] {
  return dates.map((item) => ({
    key: item.kind,
    title: HISTORY_LABELS[item.kind] ?? item.kind,
    rows: [
      panelRow({
        key: `history-${item.kind}`,
        entryId: null,
        state: 'completed',
        date: item.service_date,
        lead: item.service_date,
        what: `${item.code} ${item.description}`,
        by: null,
      }),
    ],
  }));
}

export function mouthPanelDecision(dates: readonly HistoryDatePayload[]): 'Mouth panel' | 'no Mouth panel' {
  return mouthColumns(dates).length > 0 ? 'Mouth panel' : 'no Mouth panel';
}
