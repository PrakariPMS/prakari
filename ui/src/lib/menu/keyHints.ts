import type { CardName } from '../keyOwner.ts';
import { SHIPPED_SHORTCUTS, normalizeChord, type ShortcutPlatform, type ShortcutScope } from './shortcuts.ts';

export type KeyHintItem = {
  id: string;
  chord: string;
  label: string;
  route?: string;
};

export type KeyHintSection = {
  heading: string;
  items: KeyHintItem[];
};

export type ViewKeyHints = {
  title: string;
  sections: KeyHintSection[];
};

export type MenuHintRow = {
  id: string;
  key: string;
  label: string;
  dimmed?: boolean;
  disabled?: boolean;
};

export type ViewKeyHintsInput = {
  card: CardName | null;
  screen: 'schedule' | 'chart' | 'home';
  perioTab: boolean;
  menuOpen: boolean;
  menuTitle: string;
  menuRows: readonly MenuHintRow[];
  rootRows: readonly MenuHintRow[];
  platform: ShortcutPlatform;
};

const CARD_TITLES: Readonly<Record<CardName, string>> = {
  patient: 'Patient card',
  ledger: 'Ledger',
  daySheet: 'Day sheet',
  claims: 'Claims',
  reviews: 'Break-glass reviews',
  reports: 'Reports',
  estimate: 'Treatment estimate',
  goodFaith: 'Good faith estimate',
  waitlist: 'Waitlist',
  export: 'Practice export',
  recordBundle: 'Record bundle',
  intakeRequests: 'Intake requests',
  apiClients: 'API clients',
  integrations: 'Integrations',
  perioHistory: 'Perio history',
  patientMerge: 'Merge patient',
  tasks: 'Staff tasks',
};

const KEY_GLYPHS: Readonly<Record<string, string>> = {
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
  Escape: 'Esc',
  Space: 'Space',
  Enter: 'Enter',
  Backspace: '⌫',
  Tab: 'Tab',
};

export function isKeyHintsChord(event: {
  key: string;
  code?: string;
  metaKey?: boolean;
  ctrlKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
  isComposing?: boolean;
}): boolean {
  if (event.isComposing === true || event.altKey === true) return false;
  const meta = event.metaKey === true;
  const ctrl = event.ctrlKey === true;
  if (!(meta || ctrl) || (meta && ctrl)) return false;
  return event.key === '?' || (event.code === 'Slash' && event.shiftKey === true);
}

export function formatShortcutChord(chord: string, platform: ShortcutPlatform): string {
  const normalized = normalizeChord(chord, platform);
  const parts = normalized.split('+');
  const mac = platform === 'mac';
  const rendered = parts.map((part) => {
    if (part === 'Cmd') return mac ? '⌘' : 'Cmd';
    if (part === 'Ctrl') return mac ? '⌃' : 'Ctrl';
    if (part === 'Alt') return mac ? '⌥' : 'Alt';
    if (part === 'Shift') return mac ? '⇧' : 'Shift';
    return KEY_GLYPHS[part] ?? part;
  });
  return mac ? rendered.join('') : rendered.join('+');
}

function shortcutsForScope(scope: ShortcutScope, platform: ShortcutPlatform): KeyHintItem[] {
  const seen = new Set<string>();
  const items: KeyHintItem[] = [];
  for (const entry of SHIPPED_SHORTCUTS) {
    if (entry.scope !== scope) continue;
    if (entry.plane === 'alt-variant') continue;
    const chord = formatShortcutChord(entry.chord, platform);
    const dedupeKey = `${chord}::${entry.description}`;
    if (seen.has(dedupeKey)) continue;
    seen.add(dedupeKey);
    items.push({
      id: entry.id,
      chord,
      label: entry.description,
      route: entry.route,
    });
  }
  return items;
}

function enabledMenuItems(rows: readonly MenuHintRow[]): KeyHintItem[] {
  return rows
    .filter((row) => row.dimmed !== true && row.disabled !== true)
    .map((row) => ({
      id: `menu:${row.id}`,
      chord: row.key,
      label: row.label,
      route: row.id,
    }));
}

export function buildViewKeyHints(input: ViewKeyHintsInput): ViewKeyHints {
  const sections: KeyHintSection[] = [];
  const leader = input.platform === 'mac' ? '⌘K / ⌃Space' : 'Ctrl+K / Ctrl+Space';

  if (input.menuOpen) {
    const items = enabledMenuItems(input.menuRows);
    sections.push({
      heading: input.menuTitle === '' ? 'Available keys' : `${input.menuTitle} keys`,
      items,
    });
    return {
      title: input.menuTitle === '' ? 'Next keys' : `Next keys · ${input.menuTitle}`,
      sections,
    };
  }

  if (input.card !== null) {
    const title = CARD_TITLES[input.card];
    const cardItems = shortcutsForScope(`card:${input.card}`, input.platform);
    if (cardItems.length > 0) {
      sections.push({ heading: `${title} keys`, items: cardItems });
    }
    sections.push({
      heading: 'General',
      items: [
        { id: 'hint.esc', chord: 'Esc', label: `Close ${title.toLowerCase()}` },
        { id: 'hint.leader', chord: leader, label: 'Open command menu' },
      ],
    });
    return { title: `Next keys · ${title}`, sections };
  }

  if (input.screen === 'chart') {
    const title = input.perioTab ? 'Perio chart' : 'Dental chart';
    const scope: ShortcutScope = input.perioTab ? 'perio' : 'chart';
    const screenItems = shortcutsForScope(scope, input.platform);
    if (screenItems.length > 0) {
      sections.push({ heading: `${title} keys`, items: screenItems });
    }
    const menuItems = enabledMenuItems(input.rootRows);
    if (menuItems.length > 0) {
      sections.push({ heading: `Command menu (${leader}, then…)`, items: menuItems });
    }
    return { title: `Next keys · ${title}`, sections };
  }

  if (input.screen === 'schedule') {
    const scheduleItems = shortcutsForScope('schedule', input.platform);
    if (scheduleItems.length > 0) {
      sections.push({ heading: 'Schedule keys', items: scheduleItems });
    }
    const menuItems = enabledMenuItems(input.rootRows);
    if (menuItems.length > 0) {
      sections.push({ heading: `Command menu (${leader}, then…)`, items: menuItems });
    }
    return { title: 'Next keys · Schedule', sections };
  }

  const menuItems = enabledMenuItems(input.rootRows);
  sections.push({
    heading: `Command menu (${leader}, then…)`,
    items: menuItems,
  });
  return { title: 'Next keys · Home', sections };
}
