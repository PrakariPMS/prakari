import { chartHandlers, chartQuickLine, chartRegistry, FLOW_ROWS, PERIO_EXAM_ERROR, PERIO_REVISE, RECORD } from '../menu/chart.ts';
import { rows, type MenuContext, type Row } from '../menu/model.ts';
import { allowsEnteredInError } from './deleteDecision.ts';

export type ContextRow = {
  id: string;
  label: string;
  dimmed?: boolean;
  permission?: string;
  disabled?: boolean;
  reason?: string;
} & (
  | { kind: 'line'; line: string }
  | { kind: 'menu'; route: string }
  | { kind: 'undo'; commandId: string }
  | { kind: 'perio_undo'; commandIds: string[] }
  | { kind: 'enter_in_error' }
);

type RowAccess = { dimmed?: true; permission?: string; disabled?: true; reason?: string };

function access(row: Row): RowAccess {
  const out: RowAccess = {};
  if (row.dimmed) {
    out.dimmed = true;
    if (row.permission !== undefined) out.permission = row.permission;
  }
  if (row.disabled) {
    out.disabled = true;
    if (row.reason !== undefined) out.reason = row.reason;
  }
  return out;
}

export function toothContextRows(
  tooth: string,
  permissions: readonly string[],
  allowed: (line: string) => boolean,
): ContextRow[] {
  const toothNumber = Number(tooth);
  const teeth = Number.isInteger(toothNumber) ? [toothNumber] : [];
  const ctx: MenuContext = { permissions, screen: 'chart', teeth };
  const listed = rows(chartRegistry, RECORD, ctx, chartHandlers());
  const out: ContextRow[] = [];
  for (const row of listed) {
    if (FLOW_ROWS.has(row.id)) continue;
    const entry = chartRegistry[row.id];
    const marked = access(row);
    if (entry?.run === 'record_chart') {
      const built = chartQuickLine(row.id, teeth, '');
      if (!('line' in built) || !allowed(built.line)) continue;
      out.push({ id: row.id, label: row.label, kind: 'line', line: built.line, ...marked });
      continue;
    }
    out.push({ id: row.id, label: row.label, kind: 'menu', route: row.id, ...marked });
  }
  return out;
}

export function entryContextRows(entry: {
  undoable_by_reader: boolean;
  undo_command_id: string | null;
  allowed_actions: readonly string[];
}): ContextRow[] {
  const rows: ContextRow[] = [];
  if (entry.undoable_by_reader && entry.undo_command_id !== null) {
    rows.push({ id: 'undo', label: 'Undo', kind: 'undo', commandId: entry.undo_command_id });
  }
  if (allowsEnteredInError(entry.allowed_actions)) {
    rows.push({ id: 'enter_in_error', label: 'Entered in error', kind: 'enter_in_error' });
  }
  return rows;
}

export type PerioUndoable = { undoable_by_reader: boolean; undo_command_id: string | null };

export function perioUndoCommands(readings: readonly PerioUndoable[]): string[] | null {
  if (readings.length === 0) return null;
  const ids: string[] = [];
  for (const reading of readings) {
    if (!reading.undoable_by_reader || reading.undo_command_id === null) return null;
    if (!ids.includes(reading.undo_command_id)) ids.push(reading.undo_command_id);
  }
  return ids;
}

export function perioContextRows(readings: readonly PerioUndoable[], ctx: MenuContext): ContextRow[] {
  const out: ContextRow[] = [];
  const commandIds = perioUndoCommands(readings);
  if (commandIds !== null) {
    out.push({ id: 'undo', label: 'Undo', kind: 'perio_undo', commandIds });
  }
  const listed = rows(chartRegistry, RECORD, ctx, chartHandlers());
  for (const id of [PERIO_REVISE, PERIO_EXAM_ERROR]) {
    const row = listed.find((item) => item.id === id);
    if (row === undefined) continue;
    out.push({ id: row.id, label: row.label, kind: 'menu', route: row.id, ...access(row) });
  }
  return out;
}
