import type { CardName } from '../keyOwner.ts';

export type ModifierPlane = 'global' | 'shell' | 'screen' | 'alt-variant';

export type ShortcutPlatform = 'mac' | 'other';

export type ShortcutScope =
  | 'all'
  | 'schedule'
  | 'schedule:toast'
  | 'schedule:account'
  | 'schedule:gapFill'
  | 'chart'
  | 'chart:toothCard'
  | 'chart:quickLine'
  | 'chart:contextMenu'
  | 'perio'
  | 'perio:probe'
  | 'perio:conflict'
  | 'signIn'
  | 'lockScreen'
  | `card:${CardName}`;

export type ShortcutException = {
  overrides: readonly string[];
  reason: string;
};

export type ShortcutDeclaration = {
  id: string;
  chord: string;
  plane: ModifierPlane;
  scope: ShortcutScope;
  description: string;
  route?: string;
  baseId?: string;
  exception?: ShortcutException;
};

export type ShortcutConflict = {
  chord: string;
  platforms: readonly ShortcutPlatform[];
  first: ShortcutDeclaration;
  second: ShortcutDeclaration;
  reason: string;
};

export type ShortcutPlaneError = {
  id: string;
  code:
    | 'duplicate-id'
    | 'invalid-chord'
    | 'invalid-scope'
    | 'alt-on-non-alt-plane'
    | 'alt-variant-missing-alt'
    | 'alt-variant-missing-base'
    | 'alt-variant-base-mismatch'
    | 'invalid-exception';
  message: string;
};

export const MODIFIER_PLANES: readonly ModifierPlane[] = ['global', 'shell', 'screen', 'alt-variant'];

const PLATFORMS: readonly ShortcutPlatform[] = ['mac', 'other'];

const MODIFIER_ORDER = ['Ctrl', 'Cmd', 'Alt', 'Shift'] as const;
type CanonicalModifier = (typeof MODIFIER_ORDER)[number];

const MODIFIER_ALIASES: Readonly<Record<string, CanonicalModifier | 'Mod'>> = {
  ctrl: 'Ctrl',
  control: 'Ctrl',
  ctl: 'Ctrl',
  '^': 'Ctrl',
  cmd: 'Cmd',
  command: 'Cmd',
  meta: 'Cmd',
  super: 'Cmd',
  win: 'Cmd',
  '⌘': 'Cmd',
  alt: 'Alt',
  option: 'Alt',
  opt: 'Alt',
  '⌥': 'Alt',
  shift: 'Shift',
  '⇧': 'Shift',
  mod: 'Mod',
  cmdorctrl: 'Mod',
  commandorcontrol: 'Mod',
  primary: 'Mod',
};

const KEY_ALIASES: Readonly<Record<string, string>> = {
  space: 'Space',
  spacebar: 'Space',
  esc: 'Escape',
  escape: 'Escape',
  enter: 'Enter',
  return: 'Enter',
  cr: 'Enter',
  '↵': 'Enter',
  tab: 'Tab',
  backspace: 'Backspace',
  bs: 'Backspace',
  del: 'Delete',
  delete: 'Delete',
  arrowup: 'ArrowUp',
  up: 'ArrowUp',
  '↑': 'ArrowUp',
  arrowdown: 'ArrowDown',
  down: 'ArrowDown',
  '↓': 'ArrowDown',
  arrowleft: 'ArrowLeft',
  left: 'ArrowLeft',
  '←': 'ArrowLeft',
  arrowright: 'ArrowRight',
  right: 'ArrowRight',
  '→': 'ArrowRight',
  home: 'Home',
  end: 'End',
  pageup: 'PageUp',
  pgup: 'PageUp',
  pagedown: 'PageDown',
  pgdn: 'PageDown',
  plus: 'Plus',
  '+': 'Plus',
  minus: '-',
};

const SINGLE_ASCII_LETTER = /^[a-zA-Z]$/;
const FUNCTION_KEY = /^f(?:[1-9]|1[0-2])$/i;
const ASCII_SPACE_ONLY = /^ +$/;
const DISALLOWED_WHITESPACE = /[\t\n\r\v\f]/;

function splitChordTokens(raw: string): string[] {
  if (raw === '') throw new Error('Invalid shortcut chord: empty chord');
  if (DISALLOWED_WHITESPACE.test(raw)) {
    throw new Error('Invalid shortcut chord: control or tab whitespace is not allowed');
  }
  if (ASCII_SPACE_ONLY.test(raw)) return ['Space'];
  if (raw.trim() === '+') return ['+'];
  const tokens: string[] = [];
  let start = 0;
  for (let i = 0; i < raw.length; i += 1) {
    if (raw[i] !== '+') continue;
    if (i === raw.length - 1) {
      const prefix = raw.slice(start, i);
      if (prefix.trim() === '') {
        tokens.push('+');
        return tokens;
      }
      throw new Error(`Invalid shortcut chord "${raw}": trailing "+"`);
    }
    const segment = raw.slice(start, i);
    if (segment.trim() === '') throw new Error(`Invalid shortcut chord "${raw}": empty modifier`);
    tokens.push(segment);
    start = i + 1;
  }
  const tail = raw.slice(start);
  if (tail !== '') tokens.push(tail);
  return tokens;
}

function canonicalKey(token: string): string {
  if (ASCII_SPACE_ONLY.test(token)) return 'Space';
  const trimmed = token.trim();
  if (trimmed === '') throw new Error('Invalid shortcut chord: empty key');
  const lowered = trimmed.toLowerCase();
  if (Object.hasOwn(KEY_ALIASES, lowered)) return KEY_ALIASES[lowered];
  if (SINGLE_ASCII_LETTER.test(trimmed)) return trimmed.toUpperCase();
  if (FUNCTION_KEY.test(trimmed)) return trimmed.toUpperCase();
  if (trimmed.length === 1) return trimmed;
  throw new Error(`Invalid shortcut chord: unknown key "${trimmed}"`);
}

function resolveModifier(token: string, platform: ShortcutPlatform): CanonicalModifier | null {
  const lowered = token.trim().toLowerCase();
  if (!Object.hasOwn(MODIFIER_ALIASES, lowered)) return null;
  const mapped = MODIFIER_ALIASES[lowered];
  if (mapped === 'Mod') return platform === 'mac' ? 'Cmd' : 'Ctrl';
  return mapped;
}

export function normalizeChord(raw: string, platform: ShortcutPlatform = 'other'): string {
  const tokens = splitChordTokens(raw);
  const modifiers = new Set<CanonicalModifier>();
  let key: string | null = null;
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    const isLast = i === tokens.length - 1;
    if (!isLast) {
      const modifier = resolveModifier(token, platform);
      if (modifier === null) throw new Error(`Invalid shortcut chord "${raw}": unknown modifier "${token.trim()}"`);
      if (modifiers.has(modifier)) {
        throw new Error(`Invalid shortcut chord "${raw}": duplicate modifier "${modifier}"`);
      }
      modifiers.add(modifier);
      continue;
    }
    if (resolveModifier(token, platform) !== null) {
      throw new Error(`Invalid shortcut chord "${raw}": missing key after modifier "${token.trim()}"`);
    }
    key = canonicalKey(token);
  }
  if (key === null) throw new Error(`Invalid shortcut chord "${raw}": missing key`);
  const ordered = MODIFIER_ORDER.filter((modifier) => modifiers.has(modifier));
  return ordered.length === 0 ? key : `${ordered.join('+')}+${key}`;
}

function hasAltModifier(normalized: string): boolean {
  const parts = normalized.split('+');
  return parts.slice(0, -1).includes('Alt');
}

function stripAltModifier(normalized: string): string {
  const parts = normalized.split('+');
  const modifiers = parts.slice(0, -1).filter((part) => part !== 'Alt');
  const key = parts[parts.length - 1];
  return modifiers.length === 0 ? key : `${modifiers.join('+')}+${key}`;
}

export function scopesOverlap(first: ShortcutDeclaration, second: ShortcutDeclaration): boolean {
  if (first.plane === 'global' || second.plane === 'global') return true;
  if (first.plane === 'shell' || second.plane === 'shell') return true;
  if (first.scope === 'all' || second.scope === 'all') return true;
  if (first.scope === second.scope) return true;
  return first.scope.startsWith(`${second.scope}:`) || second.scope.startsWith(`${first.scope}:`);
}

function namesOverride(source: ShortcutDeclaration, targetId: string): boolean {
  const exception = source.exception;
  if (exception === undefined) return false;
  return exception.reason.trim() !== '' && exception.overrides.includes(targetId);
}

function isIntentionalException(first: ShortcutDeclaration, second: ShortcutDeclaration): boolean {
  if (first.plane === 'global' || second.plane === 'global') return false;
  if (first.scope === second.scope) return false;
  return namesOverride(first, second.id) || namesOverride(second, first.id);
}

function collisionReason(first: ShortcutDeclaration, second: ShortcutDeclaration, chord: string): string {
  if (first.plane === 'global' || second.plane === 'global') {
    return `${chord} collides with global plane (${first.id} vs ${second.id})`;
  }
  if (first.plane === 'shell' || second.plane === 'shell') {
    return `${chord} collides with shell plane (${first.id} vs ${second.id})`;
  }
  if (first.scope === second.scope) {
    return `duplicate chord ${chord} in scope ${first.scope} (${first.id} vs ${second.id})`;
  }
  return `unannotated cross-mode collision on ${chord} between ${first.scope} (${first.id}) and ${second.scope} (${second.id})`;
}

export function detectShortcutConflicts(
  bindings: readonly ShortcutDeclaration[],
  platforms: readonly ShortcutPlatform[] = PLATFORMS,
): ShortcutConflict[] {
  const normalizedByPlatform = new Map<ShortcutPlatform, string[]>();
  for (const platform of platforms) {
    normalizedByPlatform.set(
      platform,
      bindings.map((binding) => normalizeChord(binding.chord, platform)),
    );
  }
  const conflicts: ShortcutConflict[] = [];
  for (let i = 0; i < bindings.length; i += 1) {
    for (let j = i + 1; j < bindings.length; j += 1) {
      const first = bindings[i];
      const second = bindings[j];
      if (!scopesOverlap(first, second)) continue;
      if (isIntentionalException(first, second)) continue;
      const hitPlatforms: ShortcutPlatform[] = [];
      let hitChord = '';
      for (const platform of platforms) {
        const list = normalizedByPlatform.get(platform);
        const firstChord = list?.[i];
        const secondChord = list?.[j];
        if (firstChord !== undefined && firstChord === secondChord) {
          if (hitChord === '') hitChord = firstChord;
          hitPlatforms.push(platform);
        }
      }
      if (hitPlatforms.length > 0) {
        conflicts.push({
          chord: hitChord,
          platforms: hitPlatforms,
          first,
          second,
          reason: collisionReason(first, second, hitChord),
        });
      }
    }
  }
  return conflicts;
}

export function validateShortcutPlanes(bindings: readonly ShortcutDeclaration[]): ShortcutPlaneError[] {
  const errors: ShortcutPlaneError[] = [];
  const byId = new Map<string, ShortcutDeclaration>();
  const normalizedByBinding = new Map<ShortcutDeclaration, { mac: string; other: string }>();
  const normalizedById = new Map<string, { mac: string; other: string }>();
  for (const binding of bindings) {
    const firstForId = !byId.has(binding.id);
    if (!firstForId) {
      errors.push({ id: binding.id, code: 'duplicate-id', message: `duplicate shortcut id ${binding.id}` });
    } else {
      byId.set(binding.id, binding);
    }
    try {
      const normalized = {
        mac: normalizeChord(binding.chord, 'mac'),
        other: normalizeChord(binding.chord, 'other'),
      };
      normalizedByBinding.set(binding, normalized);
      if (firstForId) normalizedById.set(binding.id, normalized);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      errors.push({ id: binding.id, code: 'invalid-chord', message });
    }
  }
  for (const binding of bindings) {
    const normalized = normalizedByBinding.get(binding);
    if (normalized === undefined) continue;
    const { mac: macChord, other: otherChord } = normalized;
    if ((binding.plane === 'global' || binding.plane === 'shell') && binding.scope !== 'all') {
      errors.push({
        id: binding.id,
        code: 'invalid-scope',
        message: `${binding.plane} shortcut ${binding.id} must use scope "all"`,
      });
    }
    if (binding.plane === 'screen' && binding.scope === 'all') {
      errors.push({
        id: binding.id,
        code: 'invalid-scope',
        message: `screen shortcut ${binding.id} cannot use scope "all"`,
      });
    }
    if (binding.plane !== 'alt-variant' && (hasAltModifier(macChord) || hasAltModifier(otherChord))) {
      errors.push({
        id: binding.id,
        code: 'alt-on-non-alt-plane',
        message: `shortcut ${binding.id} uses Alt outside the alt-variant plane`,
      });
    }
    if (binding.plane === 'alt-variant') {
      if (!hasAltModifier(macChord) || !hasAltModifier(otherChord)) {
        errors.push({
          id: binding.id,
          code: 'alt-variant-missing-alt',
          message: `alt-variant shortcut ${binding.id} must include the Alt modifier`,
        });
      }
      const base = binding.baseId === undefined ? undefined : byId.get(binding.baseId);
      if (base === undefined || base.plane === 'alt-variant') {
        errors.push({
          id: binding.id,
          code: 'alt-variant-missing-base',
          message: `alt-variant shortcut ${binding.id} must reference a non-Alt base shortcut via baseId`,
        });
      } else {
        if (binding.scope !== base.scope) {
          errors.push({
            id: binding.id,
            code: 'invalid-scope',
            message: `alt-variant shortcut ${binding.id} scope "${binding.scope}" must match base ${base.id} scope "${base.scope}"`,
          });
        }
        const baseNormalized = normalizedById.get(base.id);
        if (
          baseNormalized !== undefined &&
          (stripAltModifier(macChord) !== baseNormalized.mac || stripAltModifier(otherChord) !== baseNormalized.other)
        ) {
          errors.push({
            id: binding.id,
            code: 'alt-variant-base-mismatch',
            message: `alt-variant shortcut ${binding.id} (${binding.chord}) does not match base ${base.id} (${base.chord})`,
          });
        }
      }
    }
    if (binding.exception !== undefined) {
      if (binding.plane === 'global') {
        errors.push({
          id: binding.id,
          code: 'invalid-exception',
          message: `global shortcut ${binding.id} cannot declare an exception`,
        });
      } else if (binding.exception.reason.trim() === '' || binding.exception.overrides.length === 0) {
        errors.push({
          id: binding.id,
          code: 'invalid-exception',
          message: `exception on ${binding.id} requires a non-empty reason and at least one override id`,
        });
      } else {
        for (const targetId of binding.exception.overrides) {
          const target = byId.get(targetId);
          if (target === undefined || target.scope === binding.scope || target.plane === 'global') {
            errors.push({
              id: binding.id,
              code: 'invalid-exception',
              message: `exception on ${binding.id} references unknown, global, or same-scope target ${targetId}`,
            });
          }
        }
      }
    }
  }
  return errors;
}

function digitShortcuts(
  prefix: string,
  scope: ShortcutScope,
  digits: readonly string[],
  descriptionFor: (digit: string) => string,
  overridePrefix?: string,
  overrideReason?: string,
): ShortcutDeclaration[] {
  return digits.map((digit) => ({
    id: `${prefix}_${digit}`,
    chord: digit,
    plane: 'screen',
    scope,
    description: descriptionFor(digit),
    ...(overridePrefix !== undefined && overrideReason !== undefined
      ? { exception: { overrides: [`${overridePrefix}_${digit}`], reason: overrideReason } }
      : {}),
  }));
}

const DIGITS_0_TO_9 = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'] as const;
const DIGITS_1_TO_9 = ['1', '2', '3', '4', '5', '6', '7', '8', '9'] as const;

export const SHIPPED_SHORTCUTS: readonly ShortcutDeclaration[] = [
  {
    id: 'shell.menu',
    chord: 'Ctrl+Space',
    plane: 'shell',
    scope: 'all',
    description: 'Open command menu at root on every platform, including inside text fields',
  },
  {
    id: 'shell.menu_alias',
    chord: 'Mod+K',
    plane: 'shell',
    scope: 'all',
    description: 'Alias of Ctrl+Space for systems whose OS reserves Ctrl+Space',
  },
  {
    id: 'shell.undo',
    chord: 'Mod+Z',
    plane: 'shell',
    scope: 'all',
    description: 'Undo the last undoable action outside text fields',
    route: 'undo',
  },
  {
    id: 'shell.find',
    chord: '/',
    plane: 'shell',
    scope: 'all',
    description: 'Find patient outside text fields',
    route: 'find',
  },
  {
    id: 'shell.help',
    chord: '?',
    plane: 'shell',
    scope: 'all',
    description: 'Open keybinding list outside text fields and inside cards',
    route: 'help',
  },
  {
    id: 'shell.key_hints',
    chord: 'Mod+?',
    plane: 'shell',
    scope: 'all',
    description: 'Show next-level keys for the current view or quick-line options',
  },

  {
    id: 'schedule.scroll_down_hour',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'schedule',
    description: 'Scroll schedule down one hour',
  },
  {
    id: 'schedule.scroll_up_hour',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'schedule',
    description: 'Scroll schedule up one hour',
  },
  {
    id: 'schedule.prev_day_arrow',
    chord: 'ArrowLeft',
    plane: 'screen',
    scope: 'schedule',
    description: 'Step back one day on schedule',
  },
  {
    id: 'schedule.next_day_arrow',
    chord: 'ArrowRight',
    plane: 'screen',
    scope: 'schedule',
    description: 'Step forward one day on schedule',
  },
  {
    id: 'schedule.prev_month_arrow',
    chord: 'Shift+ArrowLeft',
    plane: 'screen',
    scope: 'schedule',
    description: 'Step back one month on schedule',
  },
  {
    id: 'schedule.next_month_arrow',
    chord: 'Shift+ArrowRight',
    plane: 'screen',
    scope: 'schedule',
    description: 'Step forward one month on schedule',
  },
  {
    id: 'schedule.prev_day',
    chord: '[',
    plane: 'screen',
    scope: 'schedule',
    description: 'Step to previous day on schedule',
    route: 'goto.previous',
  },
  {
    id: 'schedule.next_day',
    chord: ']',
    plane: 'screen',
    scope: 'schedule',
    description: 'Step to next day on schedule',
    route: 'goto.next',
  },
  {
    id: 'schedule.open_chart',
    chord: 'Enter',
    plane: 'screen',
    scope: 'schedule',
    description: 'Open chart for selected visit',
    route: 'goto.chart',
  },
  ...digitShortcuts('schedule.column_jump', 'schedule', DIGITS_1_TO_9, (digit) => `Highlight column ${digit}, then press 1–9 for visible visit`),
  {
    id: 'schedule.close_recall',
    chord: 'Escape',
    plane: 'screen',
    scope: 'schedule',
    description: 'Close open recall panel on schedule',
  },
  {
    id: 'schedule.space',
    chord: 'Space',
    plane: 'screen',
    scope: 'schedule',
    description: 'Ordinary native button and control activation key (schedule has no quick line)',
  },

  {
    id: 'schedule_toast.dismiss',
    chord: 'Escape',
    plane: 'screen',
    scope: 'schedule:toast',
    description: 'Dismiss visible appointment toast',
    exception: {
      overrides: ['schedule.close_recall'],
      reason: 'Visible appointment toast consumes Escape before closing the recall panel.',
    },
  },
  {
    id: 'schedule_toast.show_conflict',
    chord: 's',
    plane: 'screen',
    scope: 'schedule:toast',
    description: 'Jump to conflicting visit card named in toast',
  },
  {
    id: 'schedule_toast.open_ledger',
    chord: 'l',
    plane: 'screen',
    scope: 'schedule:toast',
    description: 'Open patient ledger from check-out toast',
  },

  {
    id: 'schedule_account.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'schedule:account',
    description: 'Close open account menu popover',
    exception: {
      overrides: ['schedule.close_recall'],
      reason: 'Open account popover consumes Escape before schedule recall panel.',
    },
  },
  {
    id: 'schedule_account.sign_out',
    chord: 'q',
    plane: 'screen',
    scope: 'schedule:account',
    description: 'Sign out from open account menu popover',
    route: 'signout',
  },

  {
    id: 'schedule_gap_fill.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'schedule:gapFill',
    description: 'Close open gap-fill popover',
    exception: {
      overrides: ['schedule.close_recall'],
      reason: 'Open gap-fill popover consumes Escape before schedule recall panel.',
    },
  },

  {
    id: 'chart.quick_line_focus',
    chord: 'Space',
    plane: 'screen',
    scope: 'chart',
    description: 'Focus chart quick line outside text fields and popovers',
  },
  {
    id: 'chart.prev_stop',
    chord: '[',
    plane: 'screen',
    scope: 'chart',
    description: 'Step to previous dated chart stop',
  },
  {
    id: 'chart.next_stop',
    chord: ']',
    plane: 'screen',
    scope: 'chart',
    description: 'Step to next dated chart stop',
  },
  {
    id: 'chart.toggle_perio',
    chord: 'p',
    plane: 'screen',
    scope: 'chart',
    description: 'Switch between chart and perio tabs',
  },
  {
    id: 'chart.tooth_card',
    chord: 'h',
    plane: 'screen',
    scope: 'chart',
    description: 'Open tooth card for single selected tooth',
  },
  {
    id: 'chart.book',
    chord: 'b',
    plane: 'screen',
    scope: 'chart',
    description: 'Start booking visit from chart At-a-glance when offered',
  },
  {
    id: 'chart.repeat',
    chord: '.',
    plane: 'screen',
    scope: 'chart',
    description: 'Repeat last quick-line entry on current tooth selection',
  },
  ...digitShortcuts('chart.seed', 'chart', DIGITS_0_TO_9, (digit) => `Seed chart quick line with digit ${digit}`),
  {
    id: 'chart.select_left',
    chord: 'ArrowLeft',
    plane: 'screen',
    scope: 'chart',
    description: 'Move tooth selection left',
  },
  {
    id: 'chart.select_right',
    chord: 'ArrowRight',
    plane: 'screen',
    scope: 'chart',
    description: 'Move tooth selection right',
  },
  {
    id: 'chart.select_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'chart',
    description: 'Move tooth selection to upper arch',
  },
  {
    id: 'chart.select_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'chart',
    description: 'Move tooth selection to lower arch',
  },
  {
    id: 'chart.extend_left',
    chord: 'Shift+ArrowLeft',
    plane: 'screen',
    scope: 'chart',
    description: 'Extend tooth selection left',
  },
  {
    id: 'chart.extend_right',
    chord: 'Shift+ArrowRight',
    plane: 'screen',
    scope: 'chart',
    description: 'Extend tooth selection right',
  },
  {
    id: 'chart.extend_up',
    chord: 'Shift+ArrowUp',
    plane: 'screen',
    scope: 'chart',
    description: 'Extend tooth selection to upper arch',
  },
  {
    id: 'chart.extend_down',
    chord: 'Shift+ArrowDown',
    plane: 'screen',
    scope: 'chart',
    description: 'Extend tooth selection to lower arch',
  },
  {
    id: 'chart.delete_entry',
    chord: 'Delete',
    plane: 'screen',
    scope: 'chart',
    description: 'Undo or mark entered-in-error selected chart entry',
  },
  {
    id: 'chart.backspace_entry',
    chord: 'Backspace',
    plane: 'screen',
    scope: 'chart',
    description: 'Undo or mark entered-in-error selected chart entry',
  },
  {
    id: 'chart.escape',
    chord: 'Escape',
    plane: 'screen',
    scope: 'chart',
    description: 'Dismiss toast, clear tooth selection, or return to schedule',
  },

  {
    id: 'tooth_card.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'chart:toothCard',
    description: 'Close image viewer or tooth card popover',
    exception: {
      overrides: ['chart.escape'],
      reason: 'Open tooth card captures Escape before chart selection clearing or leaving.',
    },
  },
  {
    id: 'tooth_card.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'chart:toothCard',
    description: 'Move highlight down in tooth card',
    exception: {
      overrides: ['chart.select_down'],
      reason: 'Open tooth card owns arrow navigation for its rows.',
    },
  },
  {
    id: 'tooth_card.next_right',
    chord: 'ArrowRight',
    plane: 'screen',
    scope: 'chart:toothCard',
    description: 'Move highlight forward in tooth card',
    exception: {
      overrides: ['chart.select_right'],
      reason: 'Open tooth card owns arrow navigation for its rows.',
    },
  },
  {
    id: 'tooth_card.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'chart:toothCard',
    description: 'Move highlight up in tooth card',
    exception: {
      overrides: ['chart.select_up'],
      reason: 'Open tooth card owns arrow navigation for its rows.',
    },
  },
  {
    id: 'tooth_card.prev_left',
    chord: 'ArrowLeft',
    plane: 'screen',
    scope: 'chart:toothCard',
    description: 'Move highlight backward in tooth card',
    exception: {
      overrides: ['chart.select_left'],
      reason: 'Open tooth card owns arrow navigation for its rows.',
    },
  },
  {
    id: 'tooth_card.activate',
    chord: 'Enter',
    plane: 'screen',
    scope: 'chart:toothCard',
    description: 'Activate highlighted entry or open highlighted image in tooth card',
  },
  ...digitShortcuts(
    'tooth_card.pick',
    'chart:toothCard',
    DIGITS_1_TO_9,
    (digit) => `Highlight positional row ${digit} inside tooth card`,
    'chart.seed',
    'Open tooth card owns positional digits 1-9 instead of seeding the quick line.',
  ),

  {
    id: 'quick_line.complete',
    chord: 'Tab',
    plane: 'screen',
    scope: 'chart:quickLine',
    description: 'Complete token under cursor in quick line',
  },
  {
    id: 'quick_line.submit',
    chord: 'Enter',
    plane: 'screen',
    scope: 'chart:quickLine',
    description: 'Submit or confirm parsed quick-line entry',
  },
  {
    id: 'quick_line.escape',
    chord: 'Escape',
    plane: 'screen',
    scope: 'chart:quickLine',
    description: 'Cancel armed confirm, clear text, dismiss toast, or blur quick line',
    exception: {
      overrides: ['chart.escape'],
      reason: 'Focused quick line handles Escape in stages before returning focus to chart.',
    },
  },

  {
    id: 'context_menu.next',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'chart:contextMenu',
    description: 'Move highlight down in chart context menu',
    exception: {
      overrides: ['chart.select_down'],
      reason: 'Open chart context menu owns vertical arrow navigation.',
    },
  },
  {
    id: 'context_menu.prev',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'chart:contextMenu',
    description: 'Move highlight up in chart context menu',
    exception: {
      overrides: ['chart.select_up'],
      reason: 'Open chart context menu owns vertical arrow navigation.',
    },
  },
  {
    id: 'context_menu.choose',
    chord: 'Enter',
    plane: 'screen',
    scope: 'chart:contextMenu',
    description: 'Choose highlighted context menu item',
  },
  {
    id: 'context_menu.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'chart:contextMenu',
    description: 'Close open chart context menu',
    exception: {
      overrides: ['chart.escape'],
      reason: 'Open chart context menu consumes Escape before chart selection clearing.',
    },
  },

  {
    id: 'perio.quick_line_focus',
    chord: 'Space',
    plane: 'screen',
    scope: 'perio',
    description: 'Focus perio quick line outside focused probe cells',
  },
  {
    id: 'perio.prev_stop',
    chord: '[',
    plane: 'screen',
    scope: 'perio',
    description: 'Step to previous dated chart stop from perio tab',
  },
  {
    id: 'perio.next_stop',
    chord: ']',
    plane: 'screen',
    scope: 'perio',
    description: 'Step to next dated chart stop from perio tab',
  },
  {
    id: 'perio.toggle_chart',
    chord: 'p',
    plane: 'screen',
    scope: 'perio',
    description: 'Switch between perio and chart tabs',
  },
  {
    id: 'perio.focus_grid',
    chord: 'Enter',
    plane: 'screen',
    scope: 'perio',
    description: 'Focus active perio grid cell to begin keyboard probing',
  },
  {
    id: 'perio.repeat',
    chord: '.',
    plane: 'screen',
    scope: 'perio',
    description: 'Repeat last quick-line entry on perio tab',
  },
  ...digitShortcuts('perio.seed', 'perio', DIGITS_0_TO_9, (digit) => `Seed perio quick line with digit ${digit}`),
  {
    id: 'perio.delete_entry',
    chord: 'Delete',
    plane: 'screen',
    scope: 'perio',
    description: 'Undo or delete selected perio sites entries',
  },
  {
    id: 'perio.backspace_entry',
    chord: 'Backspace',
    plane: 'screen',
    scope: 'perio',
    description: 'Undo or delete selected perio sites entries',
  },
  {
    id: 'perio.escape',
    chord: 'Escape',
    plane: 'screen',
    scope: 'perio',
    description: 'Dismiss toast, close compare graph, clear perio selection, or return to schedule',
  },

  {
    id: 'perio_probe.skip',
    chord: 'Space',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Skip current probe site and advance',
    exception: {
      overrides: ['perio.quick_line_focus'],
      reason: 'Focused perio grid cell uses Space as the probe skip key instead of focusing the quick line.',
    },
  },
  ...digitShortcuts(
    'perio_probe.depth',
    'perio:probe',
    DIGITS_0_TO_9,
    (digit) => `Record probe depth or recession ${digit} mm and advance`,
    'perio.seed',
    'Focused perio grid cell takes digits as probe depths instead of seeding the quick line.',
  ),
  {
    id: 'perio_probe.under',
    chord: 'u',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Record under-threshold probe depth and advance',
  },
  {
    id: 'perio_probe.negative',
    chord: '-',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Set negative sign for next recession digit',
  },
  {
    id: 'perio_probe.bleeding',
    chord: 'b',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Toggle bleeding on last probed site or selected sites',
  },
  {
    id: 'perio_probe.suppuration',
    chord: 's',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Toggle suppuration on last probed site or selected sites',
  },
  {
    id: 'perio_probe.mgd',
    chord: 'm',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Toggle mucogingival defect on last probed site or selected sites',
  },
  {
    id: 'perio_probe.reverse',
    chord: 'r',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Reverse keyboard probe path direction',
  },
  {
    id: 'perio_probe.step_back',
    chord: 'Backspace',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Step back one site along probe path when no sites are multi-selected',
    exception: {
      overrides: ['perio.backspace_entry'],
      reason: 'Probe cell steps back along path on Backspace when no cells are multi-selected.',
    },
  },
  {
    id: 'perio_probe.move_left',
    chord: 'ArrowLeft',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Move focus left in perio grid',
  },
  {
    id: 'perio_probe.move_right',
    chord: 'ArrowRight',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Move focus right in perio grid',
  },
  {
    id: 'perio_probe.move_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Move focus up in perio grid',
  },
  {
    id: 'perio_probe.move_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Move focus down in perio grid',
  },
  {
    id: 'perio_probe.leave',
    chord: 'Escape',
    plane: 'screen',
    scope: 'perio:probe',
    description: 'Exit keyboard probe mode when no sites are multi-selected',
    exception: {
      overrides: ['perio.escape'],
      reason: 'Focused perio grid cell consumes Escape to end probe mode before leaving the chart.',
    },
  },

  {
    id: 'perio_conflict.keep',
    chord: 'k',
    plane: 'screen',
    scope: 'perio:conflict',
    description: 'Keep committed perio readings on conflict',
  },
  {
    id: 'perio_conflict.overwrite',
    chord: 'o',
    plane: 'screen',
    scope: 'perio:conflict',
    description: 'Overwrite conflicting perio sites with local readings',
  },
  {
    id: 'perio_conflict.escape',
    chord: 'Escape',
    plane: 'screen',
    scope: 'perio:conflict',
    description: 'Dismiss perio conflict prompt keeping committed readings',
    exception: {
      overrides: ['perio.escape'],
      reason: 'Perio conflict prompt captures Escape before perio screen actions.',
    },
  },

  {
    id: 'card_patient.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:patient',
    description: 'Close patient details card',
  },
  {
    id: 'card_patient.open_merged_target',
    chord: 'g',
    plane: 'screen',
    scope: 'card:patient',
    description: 'Open surviving patient record from merged-patient banner',
  },
  {
    id: 'card_patient.open_merged_target_enter',
    chord: 'Enter',
    plane: 'screen',
    scope: 'card:patient',
    description: 'Open surviving patient record from merged-patient banner',
  },

  {
    id: 'card_ledger.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Close ledger card',
  },
  {
    id: 'card_ledger.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Highlight next ledger row',
  },
  {
    id: 'card_ledger.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Highlight next ledger row',
  },
  {
    id: 'card_ledger.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Highlight previous ledger row',
  },
  {
    id: 'card_ledger.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Highlight previous ledger row',
  },
  {
    id: 'card_ledger.charge',
    chord: 'c',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Post charges from ledger card',
    route: 'ledger.charge',
  },
  {
    id: 'card_ledger.payment',
    chord: 'p',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Take payment from ledger card',
    route: 'ledger.payment',
  },
  {
    id: 'card_ledger.payment_plan',
    chord: 'n',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Set up payment plan from ledger card',
    route: 'ledger.payment_plan',
  },
  {
    id: 'card_ledger.end_payment_plan',
    chord: 'e',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'End payment plan from ledger card',
    route: 'ledger.end_payment_plan',
  },
  {
    id: 'card_ledger.refund',
    chord: 'r',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Refund payment credit from ledger card',
    route: 'ledger.refund',
  },
  {
    id: 'card_ledger.unapply',
    chord: 'u',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Un-apply payment from ledger card',
    route: 'ledger.unapply',
  },
  {
    id: 'card_ledger.apply_credit',
    chord: 'a',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Apply credit or deposit from ledger card',
    route: 'ledger.apply_credit',
  },
  {
    id: 'card_ledger.waive_fee',
    chord: 'w',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Waive late cancellation fee from ledger card',
    route: 'ledger.waive_fee',
  },
  {
    id: 'card_ledger.reverse',
    chord: 'x',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Reverse highlighted ledger row',
    route: 'ledger.reverse',
  },
  {
    id: 'card_ledger.statement',
    chord: 's',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Print patient statement from ledger card',
    route: 'ledger.statement',
  },
  {
    id: 'card_ledger.family_statement',
    chord: 'f',
    plane: 'screen',
    scope: 'card:ledger',
    description: 'Print family guarantor statement from ledger card',
    route: 'ledger.family_statement',
  },

  {
    id: 'card_day_sheet.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:daySheet',
    description: 'Close day sheet card',
  },
  {
    id: 'card_day_sheet.day',
    chord: 't',
    plane: 'screen',
    scope: 'card:daySheet',
    description: 'Choose another day on day sheet card',
    route: 'dayend.day',
  },
  {
    id: 'card_day_sheet.print',
    chord: 'p',
    plane: 'screen',
    scope: 'card:daySheet',
    description: 'Print day sheet card',
    route: 'dayend.print',
  },

  {
    id: 'card_claims.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Close claims card',
  },
  {
    id: 'card_claims.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Highlight next claim',
  },
  {
    id: 'card_claims.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Highlight next claim',
  },
  {
    id: 'card_claims.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Highlight previous claim',
  },
  {
    id: 'card_claims.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Highlight previous claim',
  },
  {
    id: 'card_claims.new',
    chord: 'n',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Create new claim',
    route: 'claims.new',
  },
  {
    id: 'card_claims.attach',
    chord: 't',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Attach document to draft claim',
    route: 'claims.attach',
  },
  {
    id: 'card_claims.submit',
    chord: 's',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Submit claim',
    route: 'claims.submit',
  },
  {
    id: 'card_claims.eob',
    chord: 'e',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Record EOB on claim',
    route: 'claims.eob',
  },
  {
    id: 'card_claims.recoup',
    chord: 'b',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Record insurance recoupment on paid claim',
    route: 'claims.recoup',
  },
  {
    id: 'card_claims.unpost',
    chord: 'x',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Un-post payer payment on claim',
    route: 'claims.unpost',
  },
  {
    id: 'card_claims.close_claim',
    chord: 'c',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Close adjudicated claim',
    route: 'claims.close',
  },
  {
    id: 'card_claims.refuse',
    chord: 'r',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Record payer rejection or denial',
    route: 'claims.refuse',
  },
  {
    id: 'card_claims.discard',
    chord: 'd',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Discard draft claim',
    route: 'claims.discard',
  },
  {
    id: 'card_claims.amend',
    chord: 'a',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Replace rejected or denied claim with corrected draft',
    route: 'claims.amend',
  },
  {
    id: 'card_claims.fix',
    chord: 'f',
    plane: 'screen',
    scope: 'card:claims',
    description: 'Fix scrub problem or draft claim line',
    route: 'claims.fix',
  },

  {
    id: 'card_reviews.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Close break-glass reviews card',
  },
  {
    id: 'card_reviews.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Highlight next break-glass review',
  },
  {
    id: 'card_reviews.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Highlight next break-glass review',
  },
  {
    id: 'card_reviews.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Highlight previous break-glass review',
  },
  {
    id: 'card_reviews.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Highlight previous break-glass review',
  },
  {
    id: 'card_reviews.review',
    chord: 'r',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Mark highlighted break-glass use reviewed',
    route: 'reviews.review',
  },
  {
    id: 'card_reviews.flag',
    chord: 'f',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Flag highlighted break-glass use',
    route: 'reviews.flag',
  },
  {
    id: 'card_reviews.undo',
    chord: 'u',
    plane: 'screen',
    scope: 'card:reviews',
    description: 'Undo newest review recorded on card',
    route: 'reviews.undo',
  },

  {
    id: 'card_reports.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Close report card',
  },
  {
    id: 'card_reports.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Highlight next report row',
  },
  {
    id: 'card_reports.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Highlight next report row',
  },
  {
    id: 'card_reports.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Highlight previous report row',
  },
  {
    id: 'card_reports.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Highlight previous report row',
  },
  {
    id: 'card_reports.period',
    chord: 't',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Choose report date period',
    route: 'report.period',
  },
  {
    id: 'card_reports.filter',
    chord: 'f',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Filter or group report rows',
    route: 'report.filter',
  },
  {
    id: 'card_reports.drill',
    chord: 'Enter',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Drill into highlighted report row',
    route: 'report.drill',
  },
  {
    id: 'card_reports.back',
    chord: 'Backspace',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Return from report drill view',
    route: 'report.back',
  },
  {
    id: 'card_reports.open_patient',
    chord: 'o',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Open patient for highlighted report row',
    route: 'report.open',
  },
  {
    id: 'card_reports.print',
    chord: 'p',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Print report card',
    route: 'report.print',
  },
  {
    id: 'card_reports.export',
    chord: 'x',
    plane: 'screen',
    scope: 'card:reports',
    description: 'Export report as CSV',
    route: 'report.export',
  },

  {
    id: 'card_estimate.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:estimate',
    description: 'Close treatment estimate card',
  },
  {
    id: 'card_estimate.print',
    chord: 'p',
    plane: 'screen',
    scope: 'card:estimate',
    description: 'Print treatment estimate card',
    route: 'estimate.print',
  },
  {
    id: 'card_estimate.correct_max',
    chord: 'c',
    plane: 'screen',
    scope: 'card:estimate',
    description: 'Correct patient or family annual maximum accumulator',
    route: 'estimate.correct_max',
  },

  {
    id: 'card_good_faith.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:goodFaith',
    description: 'Close good faith estimate card',
  },
  {
    id: 'card_good_faith.give',
    chord: 'n',
    plane: 'screen',
    scope: 'card:goodFaith',
    description: 'Give good faith estimate',
    route: 'gfe.give',
  },
  {
    id: 'card_good_faith.print',
    chord: 'p',
    plane: 'screen',
    scope: 'card:goodFaith',
    description: 'Print good faith estimate',
    route: 'gfe.print',
  },

  {
    id: 'card_waitlist.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Close waitlist card',
  },
  {
    id: 'card_waitlist.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Highlight next waitlist offer or entry',
  },
  {
    id: 'card_waitlist.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Highlight next waitlist offer or entry',
  },
  {
    id: 'card_waitlist.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Highlight previous waitlist offer or entry',
  },
  {
    id: 'card_waitlist.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Highlight previous waitlist offer or entry',
  },
  {
    id: 'card_waitlist.add',
    chord: 'a',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Add patient to waitlist',
  },
  {
    id: 'card_waitlist.accept',
    chord: 'y',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Accept highlighted waitlist offer',
  },
  {
    id: 'card_waitlist.decline',
    chord: 'd',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Decline highlighted waitlist offer',
  },
  {
    id: 'card_waitlist.remove',
    chord: 'r',
    plane: 'screen',
    scope: 'card:waitlist',
    description: 'Remove highlighted waitlist entry',
  },

  {
    id: 'card_export.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:export',
    description: 'Close practice export card',
  },
  {
    id: 'card_export.dictionary',
    chord: 'd',
    plane: 'screen',
    scope: 'card:export',
    description: 'Download practice export dictionary',
  },

  {
    id: 'card_record_bundle.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Close record bundle card',
  },
  {
    id: 'card_record_bundle.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Highlight next procedure in record bundle',
  },
  {
    id: 'card_record_bundle.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Highlight next procedure in record bundle',
  },
  {
    id: 'card_record_bundle.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Highlight previous procedure in record bundle',
  },
  {
    id: 'card_record_bundle.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Highlight previous procedure in record bundle',
  },
  {
    id: 'card_record_bundle.focus_procedure',
    chord: 'Enter',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Filter record bundle to highlighted procedure',
  },
  {
    id: 'card_record_bundle.all_procedures',
    chord: 'a',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Show all procedures in record bundle',
  },
  {
    id: 'card_record_bundle.print',
    chord: 'p',
    plane: 'screen',
    scope: 'card:recordBundle',
    description: 'Print record bundle card',
  },

  {
    id: 'card_intake_requests.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Close online intake requests card',
  },
  {
    id: 'card_intake_requests.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Highlight next intake request',
  },
  {
    id: 'card_intake_requests.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Highlight next intake request',
  },
  {
    id: 'card_intake_requests.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Highlight previous intake request',
  },
  {
    id: 'card_intake_requests.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Highlight previous intake request',
  },
  {
    id: 'card_intake_requests.accept',
    chord: 'a',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Accept and book highlighted intake request',
  },
  {
    id: 'card_intake_requests.decline',
    chord: 'd',
    plane: 'screen',
    scope: 'card:intakeRequests',
    description: 'Decline highlighted intake request',
  },

  {
    id: 'card_api_clients.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Close API clients card',
  },
  {
    id: 'card_api_clients.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Highlight next API client',
  },
  {
    id: 'card_api_clients.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Highlight next API client',
  },
  {
    id: 'card_api_clients.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Highlight previous API client',
  },
  {
    id: 'card_api_clients.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Highlight previous API client',
  },
  {
    id: 'card_api_clients.new',
    chord: 'n',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Create new API client credential',
  },
  {
    id: 'card_api_clients.new_ai',
    chord: 'a',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Connect AI assistant (read-only MCP preset)',
  },
  {
    id: 'card_api_clients.revoke',
    chord: 'x',
    plane: 'screen',
    scope: 'card:apiClients',
    description: 'Revoke highlighted API client credential',
  },

  {
    id: 'card_integrations.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Close integrations card',
  },
  {
    id: 'card_integrations.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Highlight next integration',
  },
  {
    id: 'card_integrations.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Highlight next integration',
  },
  {
    id: 'card_integrations.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Highlight previous integration',
  },
  {
    id: 'card_integrations.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Highlight previous integration',
  },
  {
    id: 'card_integrations.rerun',
    chord: 'r',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Re-run highlighted integration sync',
  },
  {
    id: 'card_integrations.toggle_pause',
    chord: 'p',
    plane: 'screen',
    scope: 'card:integrations',
    description: 'Pause or resume highlighted integration',
  },

  {
    id: 'card_perio_history.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:perioHistory',
    description: 'Close periodontal exam version history card',
  },

  {
    id: 'card_patient_merge.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:patientMerge',
    description: 'Close patient merge preview card',
  },
  {
    id: 'card_patient_merge.swap',
    chord: 's',
    plane: 'screen',
    scope: 'card:patientMerge',
    description: 'Swap source and target patient direction',
  },
  {
    id: 'card_patient_merge.reason',
    chord: 'r',
    plane: 'screen',
    scope: 'card:patientMerge',
    description: 'Focus required merge reason input',
  },

  {
    id: 'card_tasks.close',
    chord: 'Escape',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Close staff tasks card',
  },
  {
    id: 'card_tasks.tab_mine',
    chord: '1',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Switch to My Tasks tab',
  },
  {
    id: 'card_tasks.tab_unassigned',
    chord: '2',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Switch to Unassigned tasks tab',
  },
  {
    id: 'card_tasks.tab_overdue',
    chord: '3',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Switch to Overdue tasks tab',
  },
  {
    id: 'card_tasks.tab_all',
    chord: '4',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Switch to All Office Tasks tab',
  },
  {
    id: 'card_tasks.tab_snoozed',
    chord: '5',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Switch to Snoozed tasks tab',
  },
  {
    id: 'card_tasks.tab_completed',
    chord: '6',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Switch to Completed tasks tab',
  },
  {
    id: 'card_tasks.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Highlight next task row',
  },
  {
    id: 'card_tasks.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Highlight next task row',
  },
  {
    id: 'card_tasks.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Highlight previous task row',
  },
  {
    id: 'card_tasks.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Highlight previous task row',
  },
  {
    id: 'card_tasks.new',
    chord: 'n',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Create a new staff task',
  },
  {
    id: 'card_tasks.complete',
    chord: 'c',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Complete highlighted task',
  },
  {
    id: 'card_tasks.reassign',
    chord: 'r',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Reassign highlighted task',
  },
  {
    id: 'card_tasks.snooze',
    chord: 's',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Snooze highlighted task',
  },
  {
    id: 'card_tasks.reopen',
    chord: 'p',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Reopen highlighted task',
  },
  {
    id: 'card_tasks.cancel',
    chord: 'x',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Cancel highlighted task',
  },
  {
    id: 'card_tasks.open_patient',
    chord: 'o',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Open linked patient from highlighted task',
  },
  {
    id: 'card_tasks.open_patient_enter',
    chord: 'Enter',
    plane: 'screen',
    scope: 'card:tasks',
    description: 'Open linked patient from highlighted task',
  },

  ...digitShortcuts('sign_in.role', 'signIn', DIGITS_1_TO_9, (digit) => `Sign in as positional demo role ${digit}`),
  {
    id: 'sign_in.next_j',
    chord: 'j',
    plane: 'screen',
    scope: 'signIn',
    description: 'Move focus to next demo role',
  },
  {
    id: 'sign_in.next_down',
    chord: 'ArrowDown',
    plane: 'screen',
    scope: 'signIn',
    description: 'Move focus to next demo role',
  },
  {
    id: 'sign_in.prev_k',
    chord: 'k',
    plane: 'screen',
    scope: 'signIn',
    description: 'Move focus to previous demo role',
  },
  {
    id: 'sign_in.prev_up',
    chord: 'ArrowUp',
    plane: 'screen',
    scope: 'signIn',
    description: 'Move focus to previous demo role',
  },

  {
    id: 'lock_screen.escape',
    chord: 'Escape',
    plane: 'screen',
    scope: 'lockScreen',
    description: 'Leave password field or cancel switch-user discard confirmation',
  },
  {
    id: 'lock_screen.switch_user',
    chord: 's',
    plane: 'screen',
    scope: 'lockScreen',
    description: 'Sign in as someone else from lock screen',
  },
  {
    id: 'lock_screen.confirm_enter',
    chord: 'Enter',
    plane: 'screen',
    scope: 'lockScreen',
    description: 'Confirm discarding unsaved work and signing out',
  },
  {
    id: 'lock_screen.confirm_y',
    chord: 'y',
    plane: 'screen',
    scope: 'lockScreen',
    description: 'Confirm discarding unsaved work and signing out',
  },
];
