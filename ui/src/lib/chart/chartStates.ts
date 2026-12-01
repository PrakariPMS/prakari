import type { LegendPayload } from '../api/types.ts';
import { dashFor, type Dash } from './paint.ts';

export const FLAG_PATH = 'M4 16V3M4 3h9l-2 3 2 3H4';

export type ChartStateEntry = {
  key: LegendPayload;
  label: string;
  rule: string;
};

export type LegendRow = {
  key: string;
  label: string;
  rule: string;
  swatch: string;
  dash: Dash;
};

export const CHART_STATES: readonly ChartStateEntry[] = [
  { key: 'existing', label: 'Existing', rule: 'already in the mouth, solid gray' },
  { key: 'completed', label: 'Completed', rule: 'solid blue' },
  { key: 'planned', label: 'Planned', rule: 'hatched, dashed outline' },
  { key: 'condition', label: 'Condition', rule: 'dotted' },
];

const EXTRA_ROWS: readonly LegendRow[] = [
  { key: 'referred', label: 'Referred', rule: 'a flag on a plan item', swatch: 'flag', dash: 'none' },
  { key: 'missing', label: 'Missing', rule: 'ghosted tooth with a cross', swatch: 'ghost', dash: 'none' },
];

export function stateClass(legend: LegendPayload): string {
  return `k-${legend}`;
}

export function legendRows(): LegendRow[] {
  const states = CHART_STATES.map((state) => ({
    key: state.key,
    label: state.label,
    rule: state.rule,
    swatch: stateClass(state.key),
    dash: dashFor(state.key),
  }));
  return [...states, ...EXTRA_ROWS];
}
