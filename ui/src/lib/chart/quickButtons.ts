import type { ChartRoleProfile } from './railOrder.ts';

export type QuickButton = {
  id: string;
  label: string;
  snippet: string;
};

export type QuickButtonArea = 'chart' | 'perio' | 'schedule';

export type QuickButtonAreaMeta = {
  id: QuickButtonArea;
  label: string;
  placeholder: string;
  help: string;
};

export const QUICK_BUTTON_AREAS: readonly QuickButtonAreaMeta[] = [
  {
    id: 'chart',
    label: 'Chart',
    placeholder: 'Quick Line text (e.g. p r, d crown, caries)',
    help: 'Expands into the Chart Quick Line when you type \\1–\\9 or click a button.',
  },
  {
    id: 'perio',
    label: 'Perio',
    placeholder: 'Perio Quick Line text (e.g. 1 db, 14 mb)',
    help: 'Expands into the Perio Quick Line when you type \\1–\\9 or click a button.',
  },
  {
    id: 'schedule',
    label: 'Schedule',
    placeholder: 'Command route (e.g. find, patient.book, appointment.arrive)',
    help: 'Runs a Schedule command immediately when you press \\1–\\9 or click a button.',
  },
];

export const SCHEDULE_ACTION_PRESETS: readonly QuickButton[] = [
  { id: 'sched-find', label: 'Find', snippet: 'find' },
  { id: 'sched-book', label: 'Book', snippet: 'patient.book' },
  { id: 'sched-arrive', label: 'Arrive', snippet: 'appointment.arrive' },
  { id: 'sched-seat', label: 'Seat', snippet: 'appointment.seat' },
  { id: 'sched-checkout', label: 'Checkout', snippet: 'appointment.check_out' },
  { id: 'sched-chart', label: 'Chart', snippet: 'patient.chart' },
  { id: 'sched-recall', label: 'Recall', snippet: 'goto.recall' },
  { id: 'sched-ledger', label: 'Ledger', snippet: 'patient.ledger' },
  { id: 'sched-opening', label: '60m Open', snippet: 'opening.60' },
  { id: 'sched-today', label: 'Today', snippet: 'goto.today' },
  { id: 'sched-waitlist', label: 'Waitlist', snippet: 'goto.waitlist' },
];

const STORAGE_PREFIX = 'prakari.quickButtons.v1';

const DENTIST_CHART_DEFAULTS: readonly QuickButton[] = [
  { id: 'plan-resin', label: 'Plan Resin', snippet: 'p r' },
  { id: 'done-resin', label: 'Done Resin', snippet: 'd r' },
  { id: 'plan-crown', label: 'Plan Crown', snippet: 'p crown' },
  { id: 'plan-endo', label: 'Plan Endo', snippet: 'p rc' },
  { id: 'plan-ext', label: 'Plan Ext', snippet: 'p x' },
  { id: 'caries', label: 'Caries', snippet: 'caries' },
  { id: 'exist-crown', label: 'Exist Crown', snippet: 'e crown' },
  { id: 'prophy', label: 'Prophy', snippet: 'd prophy' },
];

const HYGIENIST_CHART_DEFAULTS: readonly QuickButton[] = [
  { id: 'prophy', label: 'Prophy', snippet: 'd prophy' },
  { id: 'perio-maint', label: 'Perio Maint', snippet: 'd pm' },
  { id: 'plan-srp', label: 'Plan SRP', snippet: 'p srp' },
  { id: 'caries', label: 'Caries', snippet: 'caries' },
  { id: 'sealant', label: 'Sealant', snippet: 'd s' },
  { id: 'exist-resin', label: 'Exist Resin', snippet: 'e r' },
  { id: 'exist-crown', label: 'Exist Crown', snippet: 'e crown' },
  { id: 'missing', label: 'Missing', snippet: 'missing' },
];

const PERIO_DEFAULTS: readonly QuickButton[] = [
  { id: 'ur-1', label: 'UR #1', snippet: '1 db' },
  { id: 'ul-9', label: 'UL #9', snippet: '9 mb' },
  { id: 'll-17', label: 'LL #17', snippet: '17 db' },
  { id: 'lr-25', label: 'LR #25', snippet: '25 mb' },
];

const SCHEDULE_DEFAULTS: readonly QuickButton[] = SCHEDULE_ACTION_PRESETS.slice(0, 8);

const listeners = new Set<() => void>();

export function subscribeQuickButtons(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function notifyQuickButtonsChanged(): void {
  for (const listener of listeners) {
    listener();
  }
}

export function defaultQuickButtons(area: QuickButtonArea, role: ChartRoleProfile): QuickButton[] {
  if (area === 'perio') return PERIO_DEFAULTS.map((item) => ({ ...item }));
  if (area === 'schedule') return SCHEDULE_DEFAULTS.map((item) => ({ ...item }));
  const source = role === 'hygienist' ? HYGIENIST_CHART_DEFAULTS : DENTIST_CHART_DEFAULTS;
  return source.map((item) => ({ ...item }));
}

function storageKey(userId: string, area: QuickButtonArea): string {
  return `${STORAGE_PREFIX}.${userId === '' ? 'anon' : userId}.${area}`;
}

function isValidButton(value: unknown): value is QuickButton {
  if (typeof value !== 'object' || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return (
    typeof candidate.id === 'string' &&
    candidate.id.trim() !== '' &&
    typeof candidate.label === 'string' &&
    candidate.label.trim() !== '' &&
    typeof candidate.snippet === 'string' &&
    candidate.snippet.trim() !== ''
  );
}

export function loadQuickButtons(
  userId: string,
  area: QuickButtonArea,
  role: ChartRoleProfile,
  storage: Pick<Storage, 'getItem'> | null = typeof localStorage === 'undefined' ? null : localStorage,
): QuickButton[] {
  if (storage === null) return defaultQuickButtons(area, role);
  try {
    const raw = storage.getItem(storageKey(userId, area));
    if (raw === null) return defaultQuickButtons(area, role);
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return defaultQuickButtons(area, role);
    return parsed.filter(isValidButton).map((item) => ({
      id: item.id.trim(),
      label: item.label.trim(),
      snippet: item.snippet.trim(),
    }));
  } catch {
    return defaultQuickButtons(area, role);
  }
}

export function saveQuickButtons(
  userId: string,
  area: QuickButtonArea,
  buttons: readonly QuickButton[],
  storage: Pick<Storage, 'setItem'> | null = typeof localStorage === 'undefined' ? null : localStorage,
): void {
  if (storage !== null) {
    try {
      storage.setItem(storageKey(userId, area), JSON.stringify(buttons));
    } catch {
      // Ignore quota / privacy mode errors.
    }
  }
  notifyQuickButtonsChanged();
}

export function clearQuickButtons(
  userId: string,
  area: QuickButtonArea,
  storage: Pick<Storage, 'removeItem'> | null = typeof localStorage === 'undefined' ? null : localStorage,
): void {
  if (storage !== null) {
    try {
      storage.removeItem(storageKey(userId, area));
    } catch {
      // Ignore storage errors.
    }
  }
  notifyQuickButtonsChanged();
}

export function isBackslashArmed(text: string, caret: number): boolean {
  const before = text.slice(0, caret);
  return /(?:^|\s)\\$/.test(before);
}

export function expandQuickButtonTrigger(
  text: string,
  caret: number,
  buttons: readonly QuickButton[],
): { text: string; caret: number; button: QuickButton } | null {
  const before = text.slice(0, caret);
  const match = /(^|\s)\\([1-9])$/.exec(before);
  if (match === null) return null;
  const index = Number(match[2]) - 1;
  const button = buttons[index];
  if (button === undefined) return null;
  const prefix = before.slice(0, match.index + match[1].length);
  const after = text.slice(caret);
  const snippet = button.snippet.trim();
  const trailingSpace = after === '' || !after.startsWith(' ') ? ' ' : '';
  const nextText = `${prefix}${snippet}${trailingSpace}${after}`;
  const nextCaret = prefix.length + snippet.length + trailingSpace.length;
  return { text: nextText, caret: nextCaret, button };
}

export function applyQuickButtonClick(
  text: string,
  caret: number,
  button: QuickButton,
): { text: string; caret: number } {
  const clamped = Math.max(0, Math.min(caret, text.length));
  let before = text.slice(0, clamped);
  const after = text.slice(clamped);
  if (/(?:^|\s)\\$/.test(before)) {
    before = before.slice(0, -1);
  }
  const snippet = button.snippet.trim();
  const leadingSpace = before !== '' && !before.endsWith(' ') ? ' ' : '';
  const trailingSpace = after === '' || !after.startsWith(' ') ? ' ' : '';
  const nextText = `${before}${leadingSpace}${snippet}${trailingSpace}${after}`;
  const nextCaret = before.length + leadingSpace.length + snippet.length + trailingSpace.length;
  return { text: nextText, caret: nextCaret };
}
