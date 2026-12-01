import { LOWER_ROW, UPPER_ROW } from './geometry.ts';

export type ArrowKey = 'ArrowLeft' | 'ArrowRight' | 'ArrowUp' | 'ArrowDown';

export type SelectionState = {
  selected: string[];
  anchor: string | null;
  focus: string | null;
};

const ROWS: readonly (readonly string[])[] = [UPPER_ROW, LOWER_ROW];

const CHART_ORDER: readonly string[] = [
  '1', '2', '3', '4', '5', '6', '7', '8', '9', '10', '11', '12', '13', '14', '15', '16',
  '17', '18', '19', '20', '21', '22', '23', '24', '25', '26', '27', '28', '29', '30', '31', '32',
];

const ORDER = new Map(CHART_ORDER.map((tooth, index) => [tooth, index]));

export function emptySelection(): SelectionState {
  return { selected: [], anchor: null, focus: null };
}

export function sortTeeth(ids: readonly string[]): string[] {
  return [...ids].sort((left, right) => {
    const leftOrder = ORDER.get(left);
    const rightOrder = ORDER.get(right);
    if (leftOrder !== undefined && rightOrder !== undefined) return leftOrder - rightOrder;
    if (leftOrder !== undefined) return -1;
    if (rightOrder !== undefined) return 1;
    if (left < right) return -1;
    if (left > right) return 1;
    return 0;
  });
}

function permanentIndex(tooth: string): number | null {
  const order = ORDER.get(tooth);
  return order === undefined ? null : order;
}

function rangeBetween(from: string, to: string): string[] | null {
  const start = permanentIndex(from);
  const end = permanentIndex(to);
  if (start === null || end === null) return null;
  const lo = Math.min(start, end);
  const hi = Math.max(start, end);
  return CHART_ORDER.slice(lo, hi + 1);
}

export function clickTooth(
  state: SelectionState,
  tooth: string,
  modifiers: { shift: boolean; toggle: boolean },
): SelectionState {
  if (modifiers.toggle) {
    const selected = state.selected.includes(tooth)
      ? state.selected.filter((item) => item !== tooth)
      : sortTeeth([...state.selected, tooth]);
    return { selected, anchor: tooth, focus: tooth };
  }
  if (modifiers.shift && state.anchor) {
    const span = rangeBetween(state.anchor, tooth);
    if (span) return { selected: span, anchor: state.anchor, focus: tooth };
  }
  return { selected: [tooth], anchor: tooth, focus: tooth };
}

function locate(tooth: string): { row: number; col: number } | null {
  for (let row = 0; row < ROWS.length; row += 1) {
    const col = ROWS[row].indexOf(tooth);
    if (col >= 0) return { row, col };
  }
  return null;
}

function neighbor(tooth: string, arrow: ArrowKey): string | null {
  const place = locate(tooth);
  if (!place) return null;
  let { row, col } = place;
  if (arrow === 'ArrowLeft') col -= 1;
  if (arrow === 'ArrowRight') col += 1;
  if (arrow === 'ArrowUp') row -= 1;
  if (arrow === 'ArrowDown') row += 1;
  const line = ROWS[row];
  if (!line) return null;
  return line[col] ?? null;
}

export function moveSelection(state: SelectionState, arrow: ArrowKey, extend: boolean): SelectionState {
  const origin = state.focus;
  if (!origin || !locate(origin)) {
    return { selected: ['1'], anchor: '1', focus: '1' };
  }
  const next = neighbor(origin, arrow);
  if (!next) return state;
  if (!extend) return { selected: [next], anchor: next, focus: next };
  const selected = state.selected.includes(next) ? state.selected : sortTeeth([...state.selected, next]);
  return { selected, anchor: state.anchor ?? origin, focus: next };
}

export function pressEscape(state: SelectionState): { state: SelectionState; leave: boolean } {
  if (state.selected.length === 0) return { state: emptySelection(), leave: true };
  return { state: emptySelection(), leave: false };
}
