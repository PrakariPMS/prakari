import type { QuickButton } from './chart/quickButtons.ts';

export type FloorKey = {
  keys: string;
  title: string;
  detail: string;
};

export type QuickLineExample = {
  command: string;
  meaning: string;
};

export type QuickButtonKeyItem = {
  id: string;
  slot: string;
  label: string;
  snippet: string;
  button: QuickButton;
};

export const FOUR_KEY_FLOOR: readonly FloorKey[] = [
  {
    keys: 'Space',
    title: 'Command menu',
    detail: 'Do anything in Prakari from one searchable menu.',
  },
  {
    keys: '? / ⌘?',
    title: 'Live help & hints',
    detail: 'Search active shortcuts or see valid next keys right here.',
  },
  {
    keys: '\\1–\\9',
    title: 'Quick macros',
    detail: 'Trigger your custom buttons on Schedule, Chart, or Perio without Shift.',
  },
  {
    keys: 'Esc',
    title: 'Go back / cancel',
    detail: 'Always backs out safely and returns to your exact prior day or screen.',
  },
];

export const QUICKLINE_EXAMPLES: readonly QuickLineExample[] = [
  { command: '14 p crown', meaning: 'Plan a crown on tooth #14' },
  { command: '14 mod d r', meaning: 'Record a completed MOD composite resin on #14' },
  { command: '14 caries', meaning: 'Chart caries finding on #14' },
  { command: '14 e crown', meaning: 'Chart an existing crown on #14' },
  { command: 'd prophy', meaning: 'Record completed prophylaxis (whole mouth)' },
  { command: '14 \\1', meaning: 'Expand your #1 quick macro inline for tooth #14' },
  { command: '.', meaning: 'Repeat your last Quick Line entry on the selected tooth' },
];

export function filterQuickButtonKeyItems(
  buttons: readonly QuickButton[],
  filter: string,
): QuickButtonKeyItem[] {
  const needle = filter.trim().toLowerCase();
  return buttons
    .slice(0, 9)
    .map((button, index) => ({
      id: `quickbutton:${button.id}`,
      slot: `\\${index + 1}`,
      label: button.label,
      snippet: button.snippet,
      button,
    }))
    .filter((item) => {
      if (needle === '') return true;
      return (
        item.slot.includes(needle) ||
        item.label.toLowerCase().includes(needle) ||
        item.snippet.toLowerCase().includes(needle) ||
        'quick button macro'.includes(needle)
      );
    });
}
