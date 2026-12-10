import { needsPermission } from '../labels.ts';
import { fillVisitPrompt } from './appointment.ts';
import { COUNTS_PLACEHOLDER, NO_REVIEWS, reviewsSuffix } from './breakglass.ts';
import type { ReviewCounts } from './breakglass.ts';
import { parseTyped } from './parsers.ts';
import type { TypedSpec } from './parsers.ts';

export type AltAction = {
  label: string;
  run: string;
  description?: string;
  permission?: string;
  alsoNeeds?: readonly string[];
  needsAtOffice?: readonly string[];
  confirm?: boolean | string;
};

export type ResolvedAlt = {
  label: string;
  run: string;
  description?: string;
  confirm?: boolean | string;
  dimmed: boolean;
  permission?: string;
  denied?: string;
  canBreakGlass: boolean;
};

export type Entry = {
  key: string;
  glyph: string;
  label: string;
  title?: string;
  description?: string;
  aliases?: readonly string[];
  run?: string;
  alt?: AltAction;
  target?: string;
  provider?: string;
  when?: string;
  checked?: string;
  disabled?: string;
  reason?: string;
  alsoDisabled?: string;
  alsoReason?: string;
  permission?: string;
  alsoNeeds?: readonly string[];
  needsAtOffice?: readonly string[];
  confirm?: boolean | string;
  hidden?: boolean;
  favorite?: boolean;
};

export type PracticeOverlayEntry = {
  label?: string;
  title?: string;
  description?: string;
  aliases?: readonly string[];
  key?: string;
  glyph?: string;
  target?: string;
  hidden?: boolean;
  favorite?: boolean;
};

export type PracticeOverlay = Readonly<Record<string, PracticeOverlayEntry>>;

export type OverlayRejectionCode =
  | 'invalid-overlay'
  | 'invalid-entry'
  | 'disallowed-field'
  | 'invalid-field'
  | 'new-entry-must-be-link'
  | 'cannot-convert-to-link'
  | LintCode;

export type OverlayError = {
  code: OverlayRejectionCode;
  message: string;
  id?: string;
  ids?: string[];
  field?: string;
  route?: string;
};

export type MergeOverlayResult = {
  registry: Registry;
  applied: boolean;
  errors: OverlayError[];
};

export type Registry = Readonly<Record<string, Entry>>;

export type VisitRef = {
  id: string;
  starts: string;
};

export type FoundVisit = {
  appointmentId: string;
  officeId: string;
  date: string;
};

export type CurrentPatient = {
  patientId: string;
  chartId: string | null;
  name: string | null;
  birthDate?: string | null;
  chartNumber: string | null;
  nextVisit: FoundVisit | null;
};

export type MenuContext = {
  officeId?: string | null;
  permissions: readonly string[];
  officePermissions?: readonly string[];
  breakGlassGrants?: readonly string[];
  canBreakGlass?: boolean;
  patientId?: string | null;
  holders?: { readonly [permission: string]: readonly string[] };
  screen?: string;
  selection?: string | null;
  density?: 'comfortable' | 'compact';
  privacy?: boolean;
  view?: 'operatory' | 'provider';
  span?: 'day' | 'week';
  date?: string;
  today?: string;
  visits?: readonly VisitRef[];
  current?: CurrentPatient | null;
  allowedActions?: readonly string[];
  labActions?: readonly string[];
  visitTyped?: boolean;
  visitDepositPending?: boolean;
  patientName?: string;
  visitTime?: string;
  openingMinutes?: number | null;
  attention?: string | null;
  tasksOpen?: boolean;
  taskActions?: readonly string[];
  teeth?: readonly number[];
  route?: string;
  recallOpen?: boolean;
  ledgerOpen?: boolean;
  ledgerRowActions?: readonly string[];
  ledgerPlanActions?: readonly string[] | null;
  ledgerApplicableCredit?: number | null;
  daySheetOpen?: boolean;
  reportOpen?: boolean;
  reportRowActions?: readonly string[];
  reportDrilled?: boolean;
  reportFilterable?: boolean;
  estimateOpen?: boolean;
  goodFaithOpen?: boolean;
  goodFaithActions?: readonly string[];
  goodFaithGiven?: boolean;
  claimsOpen?: boolean;
  claimActions?: readonly string[];
  claimFixable?: boolean;
  claimRecoupable?: boolean;
  reviewsOpen?: boolean;
  reviewActions?: readonly string[];
  reviewUndoable?: boolean;
  reviewCounts?: ReviewCounts;
  recallView?: 'due' | 'unbooked';
  recallBookable?: boolean | null;
  primaryOffered?: boolean;
  primaryShown?: boolean;
  undoAvailable?: boolean;
  emergencyTypes?: number | null;
  hasPerioExam?: boolean;
  perioNewExam?: boolean;
  perioCarryable?: boolean;
  perioComparing?: boolean;
  perioCompareGraph?: boolean;
  perioSkipImplants?: boolean;
  perioAlternateRecession?: boolean;
  probeActions?: readonly string[];
  planItemActions?: readonly (readonly string[])[];
};

const DISABLED_REASON = 'Not available now';

export const CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE = 'chart rows confirm completions on the quick line';

export type RunHandler = {
  fn: (ctx: MenuContext) => void;
  posts?: boolean;
  confirmExemption?: string;
};

export type Guard = (ctx: MenuContext) => boolean;

export type ProviderItem = {
  value: string;
  label?: string;
  glyph?: string;
  description?: string;
  key?: string;
  matchLabel?: string;
};

export interface Provider {
  (ctx: MenuContext, query: string): readonly ProviderItem[] | Promise<readonly ProviderItem[]>;
  volatile?: boolean;
  keystroke?: boolean;
}

export type SelectOption = {
  id: string;
  label: string;
  glyph?: string;
  key?: string;
  description?: string;
  disabled?: string;
};

export type Handlers = {
  run: Readonly<Record<string, RunHandler>>;
  when: Readonly<Record<string, Guard>>;
  checked: Readonly<Record<string, Guard>>;
  provider: Readonly<Record<string, Provider>>;
};

export type Kind = 'action' | 'link' | 'submenu';

export type Row = {
  id: string;
  key: string;
  glyph: string;
  label: string;
  title: string;
  description?: string;
  matchLabel?: string;
  kind: Kind;
  checked: boolean;
  dimmed: boolean;
  failed?: true;
  disabled?: boolean;
  reason?: string;
  checkable?: boolean;
  permission?: string;
  favorite?: boolean;
  alt?: ResolvedAlt;
};

export type MatchField = 'label' | 'segment' | 'alias' | 'description';

export type MatchRange = {
  field: MatchField;
  start: number;
  end: number;
};

export type FilterHit = Row & {
  matches: MatchRange[];
  path: string[];
};

export type SummonResult =
  | { type: 'open'; menuId: string }
  | { type: 'open'; target: string }
  | { type: 'confirm'; id: string; alt?: true }
  | { type: 'denied'; permission: string }
  | { type: 'run'; name: string; alt?: true }
  | { type: 'unavailable' }
  | { type: 'unknown' };

export type LintCode =
  | 'duplicate-key'
  | 'verb-letter'
  | 'unregistered'
  | 'posts-without-confirm'
  | 'chart-row-not-posting'
  | 'unresolved-hotkey'
  | 'missing-parent'
  | 'missing-target'
  | 'multiple-kind'
  | 'provider-children'
  | 'invalid-alt';

export type HandlerField = 'run' | 'alt.run' | 'when' | 'checked' | 'provider' | 'disabled';

export type ScreenLintTarget = {
  name: string;
  ctx: MenuContext;
  handlers: Handlers;
  base?: string;
};

export type LintError = {
  code: LintCode;
  message: string;
  id?: string;
  ids?: string[];
  field?: HandlerField;
  route?: string;
};

export type MenuFrame = {
  menuId: string;
  filter: string;
  index: number;
  step?: 'input' | 'select';
  typed?: TypedSpec;
  prompt?: string;
  note?: string;
  promptHost?: boolean;
  multiple?: boolean;
  confirms?: boolean;
  paste?: boolean;
  options?: readonly SelectOption[];
  picked?: readonly string[];
  provided?: readonly Row[];
};

export type MenuOverlay = {
  type: 'menu';
  stack: MenuFrame[];
  confirmId: string | null;
  confirmAlt?: boolean;
  denied: string | null;
};

export type KeysOverlay = {
  type: 'keys';
  filter: string;
  index?: number;
};

export type Overlay = { type: 'closed' } | { type: 'working' } | MenuOverlay | KeysOverlay;

export type MenuSettlement =
  | { type: 'resolve'; value: string | readonly string[] }
  | { type: 'cancel' };

export type MenuAction = {
  overlay: Overlay;
  run: string | null;
  route?: string;
  settle?: MenuSettlement;
  pick?: string;
};

export type TextPiece = {
  text: string;
  match: boolean;
};

export type MenuRowView = {
  id: string;
  key: string;
  glyph: string;
  label: string;
  detail?: string;
  pieces: TextPiece[];
  checked: boolean;
  checkable: boolean;
  dimmed: boolean;
  disabled?: boolean;
  reason?: string;
  permission?: string;
  favorite?: boolean;
  altActive?: boolean;
  path: string[];
  highlighted: boolean;
};

export type ConfirmView = {
  id: string;
  label: string;
  prompt: string;
};

export type Crumb = {
  id: string;
  label: string;
  current: boolean;
};

export type MenuMode = 'browse' | 'input' | 'select';

export type StepEcho = {
  text: string;
  refused: boolean;
};

export type MenuScreen = {
  title: string;
  note?: string;
  crumbs: Crumb[];
  filter: string;
  rows: MenuRowView[];
  confirm: ConfirmView | null;
  denied: string | null;
  mode: MenuMode;
  altHeld?: boolean;
  echo?: StepEcho;
};

export type KeyBinding = {
  id: string;
  group: string;
  label: string;
  path: string[];
  hotkeys: string[];
};

export type KeyGroup = {
  group: string;
  items: KeyBinding[];
};

const VERB_KEY: Readonly<Record<string, string>> = {
  find: 'f',
  goto: 'g',
  view: 'v',
  help: '?',
  record: 'r',
  patient: 'p',
};

export function kindOf(entry: Entry): Kind {
  if (entry.run !== undefined) return 'action';
  if (entry.target !== undefined) return 'link';
  return 'submenu';
}

export function slugOf(value: string): string {
  const slug = value
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  if (slug === '') return 'item';
  return slug;
}

export function providerRowIds(menuId: string, values: readonly string[]): string[] {
  const used = new Set<string>();
  const ids: string[] = [];
  for (const value of values) {
    const slug = slugOf(value);
    const stem = menuId === '' ? slug : menuId + '.' + slug;
    let id = stem;
    if (used.has(id)) {
      let suffix = 2;
      while (used.has(stem + '-' + String(suffix))) suffix += 1;
      id = stem + '-' + String(suffix);
    }
    used.add(id);
    ids.push(id);
  }
  return ids;
}

export function providerRows(menuId: string, items: readonly ProviderItem[]): Row[] {
  const ids = providerRowIds(
    menuId,
    items.map((item) => item.value),
  );
  const listed: Row[] = [];
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index];
    const id = ids[index];
    if (item === undefined || id === undefined) continue;
    const label = item.label ?? item.value;
    const row: Row = {
      id,
      key: item.key ?? '',
      glyph: item.glyph ?? 'circle',
      label,
      title: label,
      kind: 'action',
      checked: false,
      dimmed: false,
    };
    if (item.description !== undefined) row.description = item.description;
    if (item.matchLabel !== undefined) row.matchLabel = item.matchLabel;
    listed.push(row);
  }
  return listed;
}

export function rows(registry: Registry, menuId: string, ctx: MenuContext, handlers: Handlers): Row[] {
  const memo = new Map<string, boolean>();
  const listed: Row[] = [];
  for (const id of childIds(registry, menuId)) {
    if (!isShown(registry, id, ctx, handlers, memo)) continue;
    const entry = readEntry(registry, id);
    if (entry === undefined) continue;
    listed.push(toRow(id, entry, ctx, handlers));
  }
  return listed;
}

export function filter(
  registry: Registry,
  menuId: string,
  text: string,
  ctx: MenuContext,
  handlers: Handlers,
): FilterHit[] {
  const tokens = queryTokens(text);
  if (tokens.length === 0) return [];
  const fullQuery = tokens.join(' ');
  const registryOrder = new Map<string, number>();
  const keys = Object.keys(registry);
  for (let index = 0; index < keys.length; index += 1) {
    const key = keys[index];
    if (key !== undefined) registryOrder.set(key, index);
  }
  const memo = new Map<string, boolean>();
  const ranked: Array<{
    hit: FilterHit;
    scope: number;
    tier: number;
    depth: number;
    kind: number;
    order: number;
  }> = [];
  const visit = (parent: string, path: string[]): void => {
    for (const id of childIds(registry, parent)) {
      const entry = readEntry(registry, id);
      if (entry === undefined) continue;
      if (!isShown(registry, id, ctx, handlers, memo)) continue;
      const row = toRow(id, entry, ctx, handlers);
      if (row.disabled === true) continue;
      const matched = matchEntry(id, { ...entry, label: row.label }, tokens, fullQuery);
      if (matched !== null) {
        ranked.push({
          hit: { ...row, matches: matched.matches, path },
          scope: path.length === 0 ? 0 : 1,
          tier: matched.tier,
          depth: path.length,
          kind: kindRank(row.kind),
          order: registryOrder.get(id) ?? Number.MAX_SAFE_INTEGER,
        });
      }
      visit(id, [...path, entry.label]);
    }
  };
  visit(menuId, []);
  ranked.sort(
    (left, right) =>
      left.scope - right.scope ||
      left.tier - right.tier ||
      left.depth - right.depth ||
      left.kind - right.kind ||
      left.order - right.order,
  );
  return ranked.map((item) => item.hit);
}

function missingPermission(
  entry: Pick<Entry, 'permission' | 'alsoNeeds' | 'needsAtOffice'>,
  ctx: MenuContext,
): string | undefined {
  const needed = entry.permission === undefined ? [] : [entry.permission];
  const anywhere = [...needed, ...(entry.alsoNeeds ?? [])].find((permission) => !ctx.permissions.includes(permission));
  if (anywhere !== undefined) return anywhere;
  const atOffice = ctx.officePermissions ?? ctx.permissions;
  return (entry.needsAtOffice ?? []).find((permission) => !atOffice.includes(permission));
}

export function summon(
  registry: Registry,
  route: string,
  ctx: MenuContext,
  handlers: Handlers,
  useAlt = false,
): SummonResult {
  const entry = readEntry(registry, route);
  if (entry === undefined) {
    console.warn('unknown menu route: ' + route);
    return { type: 'unknown' };
  }
  if (entry.hidden === true) return { type: 'unavailable' };
  if (!ancestorsPass(registry, route, ctx, handlers)) return { type: 'unavailable' };
  if (!passesWhen(entry, ctx, handlers) || isDisabled(entry, ctx, handlers)) return { type: 'unavailable' };
  if (useAlt && entry.alt !== undefined && entry.run !== undefined) {
    const missing = missingPermission(entry.alt, ctx);
    if (missing !== undefined) return { type: 'denied', permission: missing };
    if (asksConfirmValue(entry.alt.confirm)) return { type: 'confirm', id: route, alt: true };
    return { type: 'run', name: entry.alt.run, alt: true };
  }
  const missing = missingPermission(entry, ctx);
  if (missing !== undefined) return { type: 'denied', permission: missing };
  if (entry.run !== undefined) {
    if (asksConfirm(entry)) return { type: 'confirm', id: route };
    return { type: 'run', name: entry.run };
  }
  if (entry.target !== undefined) return { type: 'open', target: entry.target };
  if (!isShown(registry, route, ctx, handlers, new Map())) return { type: 'unavailable' };
  return { type: 'open', menuId: route };
}

export function offered(registry: Registry, route: string, ctx: MenuContext, handlers: Handlers): boolean {
  const result = summon(registry, route, ctx, handlers);
  return result.type !== 'denied' && result.type !== 'unavailable' && result.type !== 'unknown';
}

export function deniedMessage(permission: string, holders: readonly string[]): string {
  const need = `${needsPermission(permission)}. `;
  if (holders.length === 0) return need + 'No role grants it.';
  return need + holderClause(holders) + ' can do this.';
}

export const BREAK_GLASS_ROW_ID = 'break-glass';
export const BREAK_GLASS_RUN = 'break_glass';
const BREAK_GLASS_KEY = 'b';

export function breakGlassOffered(
  missing: string,
  grants: readonly string[],
  canBreakGlass: boolean,
  patientId: string | null | undefined,
): boolean {
  if (patientId == null || patientId === '') return false;
  if (!grants.includes(missing)) return false;
  return canBreakGlass;
}

export function permissionsForPatient(
  held: readonly string[],
  grants: readonly string[],
  openPatients: readonly string[],
  patientId: string | null | undefined,
): string[] {
  if (patientId == null || patientId === '' || !openPatients.includes(patientId)) return [...held];
  const seen = new Set(held);
  const merged = [...held];
  for (const grant of grants) {
    if (seen.has(grant)) continue;
    seen.add(grant);
    merged.push(grant);
  }
  return merged;
}

export function reasonChoices(codes: readonly string[]): SelectOption[] {
  const used = new Set<string>();
  const options: SelectOption[] = [];
  for (const code of codes) {
    const words = code.split('_').filter((word) => word !== '');
    const label = words.length === 0 ? code : words.map(titleWord).join(' ');
    let key = words[0]?.charAt(0).toLowerCase() ?? '';
    if (key !== '' && used.has(key)) key = '';
    else if (key !== '') used.add(key);
    const option: SelectOption = { id: code, label, glyph: 'lock' };
    if (key !== '') option.key = key;
    options.push(option);
  }
  return options;
}

function titleWord(word: string): string {
  return word.charAt(0).toUpperCase() + word.slice(1);
}

export function lint(
  registry: Registry,
  handlers: Handlers,
  hotkeys: readonly string[],
  screens: readonly ScreenLintTarget[] = [],
): LintError[] {
  return [
    ...duplicateKeyErrors(registry),
    ...verbLetterErrors(registry),
    ...altErrors(registry),
    ...unregisteredErrors(registry, handlers),
    ...screenHandlerErrors(registry, screens),
    ...postsErrors(registry, handlers),
    ...hotkeyErrors(registry, hotkeys),
    ...missingParentErrors(registry),
    ...missingTargetErrors(registry),
    ...multipleKindErrors(registry),
    ...providerChildErrors(registry),
  ];
}

const ALLOWED_OVERLAY_FIELDS: ReadonlySet<string> = new Set([
  'label',
  'title',
  'description',
  'aliases',
  'key',
  'glyph',
  'target',
  'hidden',
  'favorite',
]);

const FORBIDDEN_ID_SEGMENTS: ReadonlySet<string> = new Set([
  '__proto__',
  'constructor',
  'prototype',
]);

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function isValidEntryId(id: string): boolean {
  if (id === '' || id.trim() !== id || id.startsWith('.') || id.endsWith('.') || id.includes('..')) {
    return false;
  }
  return !id.split('.').some((segment) => FORBIDDEN_ID_SEGMENTS.has(segment));
}

function defineEntry(target: Record<string, Entry>, id: string, entry: Entry): void {
  Object.defineProperty(target, id, {
    value: entry,
    enumerable: true,
    configurable: true,
    writable: true,
  });
}

function parseOverlayAliases(value: unknown): string[] | null {
  if (!Array.isArray(value)) return null;
  const cleaned: string[] = [];
  for (let index = 0; index < value.length; index += 1) {
    const item = value[index];
    if (typeof item !== 'string') return null;
    const trimmed = item.trim();
    if (trimmed === '') return null;
    cleaned.push(trimmed);
  }
  return cleaned;
}

function parseOverlayPatch(id: string, raw: Record<string, unknown>, errors: OverlayError[]): PracticeOverlayEntry {
  const patch: PracticeOverlayEntry = {};
  for (const field of Object.keys(raw)) {
    if (!ALLOWED_OVERLAY_FIELDS.has(field)) {
      errors.push({ code: 'disallowed-field', message: `${id} cannot set ${field}`, id, field });
      continue;
    }
    const value = raw[field];
    if (field === 'label' || field === 'title' || field === 'glyph' || field === 'target') {
      if (typeof value !== 'string' || value.trim() === '' || (field === 'target' && value === id)) {
        errors.push({ code: 'invalid-field', message: `${id}.${field} must be a non-empty string`, id, field });
      } else {
        patch[field] = value;
      }
      continue;
    }
    if (field === 'description') {
      if (typeof value !== 'string') {
        errors.push({ code: 'invalid-field', message: `${id}.description must be a string`, id, field });
      } else {
        patch.description = value;
      }
      continue;
    }
    if (field === 'aliases') {
      const cleaned = parseOverlayAliases(value);
      if (cleaned === null) {
        errors.push({ code: 'invalid-field', message: `${id}.aliases must be an array of non-empty strings`, id, field });
      } else {
        patch.aliases = cleaned;
      }
      continue;
    }
    if (field === 'key') {
      if (typeof value !== 'string' || value.length !== 1) {
        errors.push({ code: 'invalid-field', message: `${id}.key must be a single character`, id, field });
      } else {
        patch.key = value;
      }
      continue;
    }
    if (field === 'hidden' || field === 'favorite') {
      if (typeof value !== 'boolean') {
        errors.push({ code: 'invalid-field', message: `${id}.${field} must be a boolean`, id, field });
      } else {
        patch[field] = value;
      }
    }
  }
  return patch;
}

export function mergePracticeOverlay(
  base: Registry,
  overlay: unknown,
  handlers: Handlers,
  hotkeys?: Readonly<Record<string, string>>,
): MergeOverlayResult {
  if (overlay === null || overlay === undefined) {
    return { registry: base, applied: false, errors: [] };
  }
  if (!isPlainObject(overlay)) {
    return {
      registry: base,
      applied: false,
      errors: [{ code: 'invalid-overlay', message: 'practice menu overlay must be a JSON object' }],
    };
  }
  const errors: OverlayError[] = [];
  const existingPatches = new Map<string, Entry>();
  const appended: Array<[string, Entry]> = [];
  for (const id of Object.keys(overlay)) {
    if (!isValidEntryId(id)) {
      errors.push({ code: 'invalid-entry', message: `invalid menu entry id ${id}`, id });
      continue;
    }
    const raw = overlay[id];
    if (!isPlainObject(raw)) {
      errors.push({ code: 'invalid-entry', message: `${id} must be an object`, id });
      continue;
    }
    const patch = parseOverlayPatch(id, raw, errors);
    const baseEntry = readEntry(base, id);
    if (baseEntry !== undefined) {
      if (patch.target !== undefined && kindOf(baseEntry) !== 'link') {
        errors.push({ code: 'cannot-convert-to-link', message: `${id} cannot be converted to a link`, id, field: 'target' });
        continue;
      }
      existingPatches.set(id, { ...baseEntry, ...patch });
      continue;
    }
    if (patch.target === undefined) {
      errors.push({ code: 'new-entry-must-be-link', message: `${id} must set target to add a new link`, id, field: 'target' });
      continue;
    }
    if (patch.key === undefined) {
      errors.push({ code: 'invalid-field', message: `${id} must set key`, id, field: 'key' });
      continue;
    }
    if (patch.label === undefined) {
      errors.push({ code: 'invalid-field', message: `${id} must set label`, id, field: 'label' });
      continue;
    }
    const added: Entry = {
      key: patch.key,
      glyph: patch.glyph ?? 'go',
      label: patch.label,
      target: patch.target,
    };
    if (patch.title !== undefined) added.title = patch.title;
    if (patch.description !== undefined) added.description = patch.description;
    if (patch.aliases !== undefined) added.aliases = patch.aliases;
    if (patch.hidden !== undefined) added.hidden = patch.hidden;
    if (patch.favorite !== undefined) added.favorite = patch.favorite;
    appended.push([id, added]);
  }
  if (errors.length > 0) {
    return { registry: base, applied: false, errors };
  }
  const merged: Record<string, Entry> = {};
  for (const id of Object.keys(base)) {
    const baseEntry = readEntry(base, id);
    if (baseEntry === undefined) continue;
    defineEntry(merged, id, existingPatches.get(id) ?? baseEntry);
  }
  for (const [id, entry] of appended) {
    defineEntry(merged, id, entry);
  }
  const lintErrors = lint(merged, handlers, Object.values(hotkeys ?? {}));
  if (lintErrors.length > 0) {
    return { registry: base, applied: false, errors: lintErrors };
  }
  return { registry: merged, applied: true, errors: [] };
}

export function openRoot(menuId = ''): MenuOverlay {
  return { type: 'menu', stack: [blankFrame(menuId)], confirmId: null, denied: null };
}

export function pushInput(
  current: Overlay,
  prompt: string,
  initial = '',
  confirms = false,
  paste = false,
  note?: string,
): MenuOverlay {
  return pushStep(current, {
    menuId: '',
    filter: initial,
    index: 0,
    step: 'input',
    prompt,
    ...(note !== undefined && note !== '' ? { note } : {}),
    ...(confirms ? { confirms } : {}),
    ...(paste ? { paste } : {}),
  });
}

export function pushTyped(current: Overlay, prompt: string, typed: TypedSpec): MenuOverlay {
  return pushStep(current, { menuId: '', filter: '', index: 0, step: 'input', prompt, typed, ...(typed.confirms === true ? { confirms: true } : {}) });
}

export function pushSelect(
  current: Overlay,
  options: readonly SelectOption[],
  multiple: boolean,
  prompt = 'Select',
  initial?: string,
  confirms = false,
  note?: string,
): MenuOverlay {
  return pushStep(current, {
    menuId: '',
    filter: '',
    index: Math.max(options.findIndex((option) => option.id === initial), 0),
    step: 'select',
    prompt,
    ...(note !== undefined && note !== '' ? { note } : {}),
    multiple,
    ...(confirms ? { confirms } : {}),
    options,
    picked: [],
  });
}

export function supplyProviderRows(overlay: MenuOverlay, listed: readonly Row[]): MenuOverlay {
  const frame = overlay.stack[overlay.stack.length - 1];
  if (frame === undefined) return overlay;
  const same = sameIds(frame.provided, listed);
  const next: MenuFrame = { ...frame, provided: [...listed], index: same ? frame.index : 0 };
  return {
    type: 'menu',
    stack: [...overlay.stack.slice(0, -1), next],
    confirmId: overlay.confirmId,
    denied: overlay.denied,
  };
}

export function menuKeyForEvent(event: {
  key: string;
  code?: string;
  altKey?: boolean;
  shiftKey?: boolean;
}): string {
  if (event.altKey !== true) return event.key;
  if (
    event.key === 'Enter' ||
    event.key === 'Escape' ||
    event.key === 'Backspace' ||
    event.key === 'ArrowDown' ||
    event.key === 'ArrowUp' ||
    event.key === 'Alt'
  ) {
    return event.key;
  }
  if (event.key.length === 1 && /^[a-zA-Z0-9?]$/.test(event.key)) return event.key;
  const code = event.code ?? '';
  const letter = /^Key([A-Z])$/.exec(code);
  if (letter !== null) return letter[1].toLowerCase();
  const digit = /^Digit([0-9])$/.exec(code);
  if (digit !== null) return digit[1];
  if (code === 'Slash' && event.shiftKey === true) return '?';
  return event.key;
}

export function followSummon(
  registry: Registry,
  route: string,
  ctx: MenuContext,
  handlers: Handlers,
  current: Overlay = { type: 'closed' },
  entry = '',
  useAlt = false,
): MenuAction {
  const from = current.type === 'menu' ? (current.stack[0]?.menuId ?? entry) : entry;
  return applySummon(current, summon(registry, route, ctx, handlers, useAlt), registry, route, ctx, handlers, from, useAlt);
}

export function acceptConfirm(
  registry: Registry,
  id: string,
  ctx: MenuContext,
  handlers: Handlers,
  useAlt = false,
): MenuAction {
  const result = summon(registry, id, ctx, handlers, useAlt);
  if (result.type !== 'confirm') return applySummon({ type: 'closed' }, result, registry, id, ctx, handlers, '', useAlt);
  const entry = readEntry(registry, id);
  const run = useAlt && entry?.alt !== undefined ? entry.alt.run : (entry?.run ?? null);
  return { overlay: { type: 'closed' }, run, route: id };
}

function enterRow(listed: ReadonlyArray<Row | FilterHit>, frame: MenuFrame): Row | FilterHit | undefined {
  return listed[highlightIndex(listed, frame.index)];
}

export function enterHasRow(
  overlay: MenuOverlay,
  registry: Registry,
  ctx: MenuContext,
  handlers: Handlers,
): boolean {
  const frame = overlay.stack[overlay.stack.length - 1];
  if (frame === undefined) return false;
  return enterRow(rowsForFrame(registry, overlay, frame, ctx, handlers), frame) !== undefined;
}

export function pressMenu(
  overlay: MenuOverlay,
  key: string,
  registry: Registry,
  ctx: MenuContext,
  handlers: Handlers,
  useAlt = false,
): MenuAction | null {
  if (overlay.confirmId !== null) {
    if (key === 'Enter') return acceptConfirm(registry, overlay.confirmId, ctx, handlers, overlay.confirmAlt === true);
    if (key === 'Escape' || key === 'Backspace') {
      const { confirmAlt: _alt, ...rest } = overlay;
      return { overlay: { ...rest, confirmId: null }, run: null };
    }
    if (key.length === 1 || key === 'ArrowDown' || key === 'ArrowUp') return { overlay, run: null };
    return null;
  }
  const frame = overlay.stack[overlay.stack.length - 1];
  if (frame === undefined) return null;
  if (frame.step === 'input') return pressInput(overlay, frame, key);
  if (frame.step === 'select') return pressSelect(overlay, frame, key);
  const entry = readEntry(registry, frame.menuId);
  const listed = rowsForFrame(registry, overlay, frame, ctx, handlers);
  if (key === 'ArrowDown' || key === 'ArrowUp') {
    if (listed.length === 0) return { overlay, run: null };
    const index = stepEnabled(listed, highlightIndex(listed, frame.index), key === 'ArrowDown' ? 1 : -1);
    return { overlay: replaceTop(overlay, { ...frame, index }), run: null };
  }
  if (key === 'Enter') {
    const row = enterRow(listed, frame);
    if (row === undefined) return { overlay, run: null };
    if (row.id === BREAK_GLASS_ROW_ID) return { overlay, run: BREAK_GLASS_RUN };
    if (entry?.provider !== undefined) return { overlay: { type: 'closed' }, run: null, pick: row.id };
    return followSummon(registry, row.id, ctx, handlers, overlay, '', useAlt);
  }
  if (key === 'Escape') {
    if (frame.filter !== '') return { overlay: replaceTop(overlay, { ...frame, filter: '', index: 0 }), run: null };
    return goBack(overlay);
  }
  if (key === 'Backspace') {
    if (frame.filter !== '') {
      return { overlay: replaceTop(overlay, { ...frame, filter: frame.filter.slice(0, -1), index: 0 }), run: null };
    }
    return goBack(overlay);
  }
  if (key.length !== 1) return null;
  if (entry?.provider === undefined && frame.filter === '') {
    const hit =
      listed.find((row) => row.key !== '' && row.key === key) ??
      listed.find((row) => row.key !== '' && row.key.toLowerCase() === key.toLowerCase());
    if (hit?.id === BREAK_GLASS_ROW_ID) return { overlay, run: BREAK_GLASS_RUN };
    if (hit !== undefined) return followSummon(registry, hit.id, ctx, handlers, overlay, '', useAlt);
  }
  if (useAlt) return { overlay, run: null };
  return { overlay: replaceTop(overlay, { ...frame, filter: frame.filter + key, index: 0 }), run: null };
}

export function activateRow(
  current: Overlay,
  id: string,
  registry: Registry,
  ctx: MenuContext,
  handlers: Handlers,
  useAlt = false,
): MenuAction {
  if (id === BREAK_GLASS_ROW_ID) {
    if (current.type !== 'menu') return { overlay: current, run: null };
    return { overlay: current, run: BREAK_GLASS_RUN };
  }
  if (current.type !== 'menu') return followSummon(registry, id, ctx, handlers, current, '', useAlt);
  const frame = current.stack[current.stack.length - 1];
  if (frame?.step === 'input') return { overlay: current, run: null };
  if (frame?.step === 'select') {
    if (isDisabledPick(frame, id)) return { overlay: current, run: null };
    if (frame.multiple === true) return toggled(current, frame, id);
    return { overlay: popStep(current), run: null, settle: { type: 'resolve', value: id } };
  }
  const entry = frame === undefined ? undefined : readEntry(registry, frame.menuId);
  if (entry?.provider !== undefined) return { overlay: { type: 'closed' }, run: null, pick: id };
  return followSummon(registry, id, ctx, handlers, current, '', useAlt);
}

export function pressKeys(overlay: KeysOverlay, key: string, count = 0): Overlay | null {
  if (key === 'Escape') return { type: 'closed' };
  if ((key === 'ArrowDown' || key === 'ArrowUp') && count > 0) {
    const current = Math.min(overlay.index ?? 0, count - 1);
    const index = (current + (key === 'ArrowDown' ? 1 : -1) + count) % count;
    return { type: 'keys', filter: overlay.filter, index };
  }
  if (key === 'Backspace') return { type: 'keys', filter: overlay.filter.slice(0, -1) };
  if (key.length !== 1) return null;
  return { type: 'keys', filter: overlay.filter + key };
}

export function menuScreen(
  registry: Registry,
  overlay: MenuOverlay,
  ctx: MenuContext,
  handlers: Handlers,
  rootTitle: string,
  altHeld = false,
): MenuScreen {
  const frame = overlay.stack[overlay.stack.length - 1] ?? blankFrame('');
  const listed = rowsForFrame(registry, overlay, frame, ctx, handlers);
  const highlighted = highlightIndex(listed, frame.index);
  const crumbs: Crumb[] = overlay.stack.map((level) => ({
    id: crumbId(level),
    label: level.prompt ?? levelLabel(registry, level.menuId, rootTitle),
    current: false,
  }));
  let confirm: ConfirmView | null = null;
  if (overlay.confirmId !== null) {
    const entry = readEntry(registry, overlay.confirmId);
    const target = overlay.confirmAlt === true && entry?.alt !== undefined ? entry.alt : entry;
    const label = target !== undefined ? formatLabel(target.label, ctx) : overlay.confirmId;
    const prompt =
      target !== undefined && typeof target.confirm === 'string'
        ? fillVisitPrompt(target.confirm, ctx.patientName ?? '', ctx.visitTime ?? '')
        : 'Confirm ' + label + '?';
    confirm = { id: overlay.confirmId, label, prompt };
    crumbs.push({ id: overlay.confirmId + '.confirm', label: 'Confirm', current: true });
  }
  if (confirm === null && crumbs.length > 0) crumbs[crumbs.length - 1].current = true;
  const mode: MenuMode = frame.step === 'input' ? 'input' : frame.step === 'select' ? 'select' : 'browse';
  const altActive = altHeld && confirm === null && mode === 'browse';
  const rows =
    confirm === null
      ? listed.map((row, rowIndex) =>
          rowView(registry, row, frame.filter !== '', rowIndex === highlighted, frame.filter, altActive),
        )
      : [];
  const title = confirm === null ? (crumbs[crumbs.length - 1]?.label ?? rootTitle) : 'Confirm';
  const denied = overlay.denied === null ? null : deniedMessage(overlay.denied, holderNames(ctx, overlay.denied));
  const view: MenuScreen = { title, crumbs, filter: frame.filter, rows, confirm, denied, mode };
  if (altActive) view.altHeld = true;
  if (confirm === null && frame.note !== undefined && frame.note !== '') view.note = frame.note;
  if (frame.typed !== undefined) view.echo = stepEcho(frame.typed, frame.filter);
  return view;
}

export function pieces(text: string, ranges: readonly { start: number; end: number }[]): TextPiece[] {
  const ordered = [...ranges]
    .filter((range) => range.end > range.start)
    .sort((left, right) => left.start - right.start || left.end - right.end);
  const out: TextPiece[] = [];
  let cursor = 0;
  for (const range of ordered) {
    const start = Math.max(range.start, cursor);
    const end = Math.min(range.end, text.length);
    if (start > cursor) out.push({ text: text.slice(cursor, start), match: false });
    if (end > start) out.push({ text: text.slice(start, end), match: true });
    cursor = Math.max(cursor, end);
  }
  if (cursor < text.length) out.push({ text: text.slice(cursor), match: false });
  if (out.length === 0) out.push({ text, match: false });
  return out;
}

export function stepVisit(
  visits: readonly VisitRef[],
  selectedId: string | null,
  direction: 1 | -1,
): string | null {
  const ordered = [...visits].sort((left, right) => {
    if (left.starts < right.starts) return -1;
    if (left.starts > right.starts) return 1;
    if (left.id < right.id) return -1;
    if (left.id > right.id) return 1;
    return 0;
  });
  if (ordered.length === 0) return null;
  const index = ordered.findIndex((visit) => visit.id === selectedId);
  if (index < 0) return direction > 0 ? ordered[0].id : ordered[ordered.length - 1].id;
  const next = index + direction;
  if (next < 0 || next >= ordered.length) return ordered[index].id;
  return ordered[next].id;
}

const HOTKEY_LABEL: Readonly<Record<string, string>> = {
  ArrowDown: '↓',
  ArrowUp: '↑',
  ArrowLeft: '←',
  ArrowRight: '→',
};

export function hotkeyLabel(key: string): string {
  return HOTKEY_LABEL[key] ?? key;
}

function collectKeybindings(
  registry: Registry,
  hotkeys: Readonly<Record<string, string>>,
  ctx: MenuContext,
  handlers: Handlers,
  rootTitle: string,
  skip: (row: Row) => boolean,
): KeyBinding[] {
  const byRoute = new Map<string, string[]>();
  for (const [key, route] of Object.entries(hotkeys)) {
    const label = hotkeyLabel(key);
    const list = byRoute.get(route);
    if (list === undefined) byRoute.set(route, [label]);
    else list.push(label);
  }
  const items: KeyBinding[] = [];
  const visit = (menuId: string, group: string, path: string[]): void => {
    for (const row of rows(registry, menuId, ctx, handlers)) {
      if (skip(row)) continue;
      const entry = readEntry(registry, row.id);
      if (row.kind === 'submenu' && entry?.provider === undefined) {
        visit(row.id, row.label, [...path, row.key]);
        continue;
      }
      items.push({
        id: row.id,
        group,
        label: row.label,
        path: [...path, row.key],
        hotkeys: byRoute.get(row.id) ?? [],
      });
    }
  };
  visit('', rootTitle, []);
  return items;
}

export function keybindings(
  registry: Registry,
  hotkeys: Readonly<Record<string, string>>,
  ctx: MenuContext,
  handlers: Handlers,
  rootTitle: string,
): KeyBinding[] {
  return collectKeybindings(registry, hotkeys, ctx, handlers, rootTitle, (row) => row.disabled === true);
}

export function offeredRows(
  registry: Registry,
  hotkeys: Readonly<Record<string, string>>,
  ctx: MenuContext,
  handlers: Handlers,
  rootTitle = '',
): KeyBinding[] {
  return collectKeybindings(registry, hotkeys, ctx, handlers, rootTitle, isUnavailable);
}

export function filterKeybindings(items: readonly KeyBinding[], text: string): KeyBinding[] {
  const needle = text.trim().toLowerCase();
  if (needle === '') return [...items];
  return items.filter((item) => {
    const haystack = [item.group, item.label, item.path.join(' '), item.hotkeys.join(' '), item.id]
      .join(' ')
      .toLowerCase();
    return haystack.includes(needle);
  });
}

export function groupKeybindings(items: readonly KeyBinding[]): KeyGroup[] {
  const groups: KeyGroup[] = [];
  for (const item of items) {
    const last = groups[groups.length - 1];
    if (last === undefined || last.group !== item.group) groups.push({ group: item.group, items: [item] });
    else last.items.push(item);
  }
  return groups;
}

function holderClause(holders: readonly string[]): string {
  if (holders.length === 1) return holders[0] ?? '';
  const last = holders[holders.length - 1] ?? '';
  const leading = holders.slice(0, -1);
  if (leading.length === 1) return (leading[0] ?? '') + ' or ' + last;
  return leading.join(', ') + ' or ' + last;
}

function holderNames(ctx: MenuContext, permission: string): readonly string[] {
  return ctx.holders?.[permission] ?? [];
}

function blankFrame(menuId: string): MenuFrame {
  return { menuId, filter: '', index: 0 };
}

function pushStep(current: Overlay, frame: MenuFrame): MenuOverlay {
  if (current.type !== 'menu') {
    const host: MenuFrame = { menuId: '', filter: '', index: 0, promptHost: true };
    return { type: 'menu', stack: [host, frame], confirmId: null, denied: null };
  }
  return { type: 'menu', stack: [...current.stack, frame], confirmId: null, denied: null };
}

function sameIds(left: readonly Row[] | undefined, right: readonly Row[]): boolean {
  if (left === undefined || left.length !== right.length) return false;
  for (let index = 0; index < left.length; index += 1) {
    if (left[index]?.id !== right[index]?.id) return false;
  }
  return true;
}

function popStep(overlay: MenuOverlay): Overlay {
  const next = overlay.stack.slice(0, -1);
  const top = next[next.length - 1];
  if (top === undefined || top.promptHost === true) return { type: 'closed' };
  return { type: 'menu', stack: next, confirmId: null, denied: null };
}

const SKIP_HINT = 'Press Enter to skip.';

function stepEcho(typed: TypedSpec, text: string): StepEcho {
  if (typed.optional === true && text.trim() === '') return { text: typed.blankHint ?? SKIP_HINT, refused: false };
  const parsed = parseTyped(typed, text);
  return parsed.ok ? { text: parsed.display, refused: false } : { text: parsed.message, refused: true };
}

function pressInput(overlay: MenuOverlay, frame: MenuFrame, key: string): MenuAction | null {
  if (key === 'Enter') {
    if (frame.typed === undefined) {
      return { overlay: popStep(overlay), run: null, settle: { type: 'resolve', value: frame.filter } };
    }
    if (frame.typed.optional === true && frame.filter.trim() === '') {
      return { overlay: popStep(overlay), run: null, settle: { type: 'resolve', value: '' } };
    }
    const parsed = parseTyped(frame.typed, frame.filter);
    if (!parsed.ok) return { overlay, run: null };
    return { overlay: popStep(overlay), run: null, settle: { type: 'resolve', value: parsed.value } };
  }
  if (key === 'Escape') {
    if (frame.filter !== '') return { overlay: replaceTop(overlay, { ...frame, filter: '', index: 0 }), run: null };
    return { overlay: popStep(overlay), run: null, settle: { type: 'cancel' } };
  }
  if (key === 'Backspace') {
    if (frame.filter !== '') {
      return { overlay: replaceTop(overlay, { ...frame, filter: frame.filter.slice(0, -1), index: 0 }), run: null };
    }
    return { overlay: popStep(overlay), run: null, settle: { type: 'cancel' } };
  }
  if (key === 'ArrowDown' || key === 'ArrowUp') return { overlay, run: null };
  if (key.length !== 1) return null;
  return { overlay: replaceTop(overlay, { ...frame, filter: frame.filter + key, index: 0 }), run: null };
}

function pressSelect(overlay: MenuOverlay, frame: MenuFrame, key: string): MenuAction | null {
  const listed = selectHits(frame);
  if (key === 'ArrowDown' || key === 'ArrowUp') {
    if (listed.length === 0) return { overlay, run: null };
    const index = stepEnabled(listed, highlightIndex(listed, frame.index), key === 'ArrowDown' ? 1 : -1);
    return { overlay: replaceTop(overlay, { ...frame, index }), run: null };
  }
  if (key === 'Enter') {
    const value = chosenSelect(frame, listed);
    if (value === null || isDisabledPick(frame, value)) return { overlay, run: null };
    return { overlay: popStep(overlay), run: null, settle: { type: 'resolve', value } };
  }
  if (key === 'Escape') {
    if (frame.filter !== '') return { overlay: replaceTop(overlay, { ...frame, filter: '', index: 0 }), run: null };
    return { overlay: popStep(overlay), run: null, settle: { type: 'cancel' } };
  }
  if (key === 'Backspace') {
    if (frame.filter !== '') {
      return { overlay: replaceTop(overlay, { ...frame, filter: frame.filter.slice(0, -1), index: 0 }), run: null };
    }
    return { overlay: popStep(overlay), run: null, settle: { type: 'cancel' } };
  }
  if (key === ' ' && frame.multiple === true && frame.filter === '') {
    const highlighted = highlightedRow(listed, frame.index);
    if (highlighted === undefined) return { overlay, run: null };
    return toggled(overlay, frame, highlighted.id);
  }
  if (key.length !== 1) return null;
  if (frame.filter === '') {
    const hit =
      listed.find((row) => row.key !== '' && row.key === key) ??
      listed.find((row) => row.key !== '' && row.key.toLowerCase() === key.toLowerCase());
    if (hit?.disabled === true) return { overlay, run: null };
    if (hit !== undefined) {
      if (frame.multiple === true) return toggled(overlay, frame, hit.id);
      return { overlay: popStep(overlay), run: null, settle: { type: 'resolve', value: hit.id } };
    }
  }
  return { overlay: replaceTop(overlay, { ...frame, filter: frame.filter + key, index: 0 }), run: null };
}

function isDisabledPick(frame: MenuFrame, value: string | readonly string[]): boolean {
  const ids = typeof value === 'string' ? [value] : value;
  return (frame.options ?? []).some((option) => option.disabled !== undefined && ids.includes(option.id));
}

function chosenSelect(frame: MenuFrame, listed: readonly Row[]): string | readonly string[] | null {
  if (frame.multiple === true) {
    const picked = orderedPicked(frame);
    if (picked.length > 0) return picked;
    const highlighted = highlightedRow(listed, frame.index);
    if (highlighted === undefined) return null;
    return [highlighted.id];
  }
  const highlighted = highlightedRow(listed, frame.index);
  if (highlighted === undefined) return null;
  return highlighted.id;
}

function highlightedRow(listed: readonly Row[], index: number): Row | undefined {
  if (listed.length === 0) return undefined;
  return listed[highlightIndex(listed, index)];
}

function orderedPicked(frame: MenuFrame): string[] {
  const picked = new Set(frame.picked ?? []);
  const ids: string[] = [];
  for (const option of frame.options ?? []) {
    if (picked.has(option.id)) ids.push(option.id);
  }
  return ids;
}

function togglePicked(frame: MenuFrame, id: string): string[] {
  const picked = frame.picked ?? [];
  if (picked.includes(id)) return picked.filter((item) => item !== id);
  return [...picked, id];
}

function toggled(overlay: MenuOverlay, frame: MenuFrame, id: string): MenuAction {
  return { overlay: replaceTop(overlay, { ...frame, picked: togglePicked(frame, id) }), run: null };
}

function crumbId(level: MenuFrame): string {
  if (level.step === 'input') return 'input:' + (level.prompt ?? '');
  if (level.step === 'select') return 'select:' + (level.prompt ?? '');
  if (level.menuId === '') return 'root';
  return level.menuId;
}

function stackTo(menuId: string, entry = ''): MenuFrame[] {
  const base = entry === menuId || entry === '' || menuId.startsWith(`${entry}.`) ? entry : '';
  const stack = [blankFrame(base)];
  if (menuId === base) return stack;
  const below = base === '' ? menuId : menuId.slice(base.length + 1);
  let id = base;
  for (const part of below.split('.')) {
    id = id === '' ? part : id + '.' + part;
    stack.push(blankFrame(id));
  }
  return stack;
}

function applySummon(
  current: Overlay,
  result: SummonResult,
  registry: Registry,
  route: string,
  ctx: MenuContext,
  handlers: Handlers,
  entry: string,
  useAlt = false,
): MenuAction {
  if (result.type === 'unknown' || result.type === 'unavailable') return { overlay: current, run: null };
  if (result.type === 'denied') {
    if (current.type !== 'menu') {
      return {
        overlay: { type: 'menu', stack: stackTo(parentOf(route), entry), confirmId: null, denied: result.permission },
        run: null,
      };
    }
    const { confirmAlt: _alt, ...rest } = current;
    return { overlay: { ...rest, confirmId: null, denied: result.permission }, run: null };
  }
  if (result.type === 'run') return { overlay: { type: 'closed' }, run: result.name, route };
  if (result.type === 'confirm') {
    const base: MenuOverlay =
      current.type === 'menu' ? current : { type: 'menu', stack: stackTo(parentOf(route), entry), confirmId: null, denied: null };
    const { confirmAlt: _alt, ...rest } = base;
    const next: MenuOverlay = { ...rest, confirmId: route, denied: null };
    if (result.alt === true) next.confirmAlt = true;
    return { overlay: next, run: null };
  }
  if ('menuId' in result) {
    return { overlay: { type: 'menu', stack: stackTo(result.menuId, entry), confirmId: null, denied: null }, run: null };
  }
  const followed = summon(registry, result.target, ctx, handlers, useAlt);
  if (followed.type === 'open' && 'menuId' in followed) {
    return { overlay: { type: 'menu', stack: stackTo(followed.menuId, entry), confirmId: null, denied: null }, run: null };
  }
  if (followed.type === 'open') {
    return { overlay: { type: 'menu', stack: stackTo(result.target, entry), confirmId: null, denied: null }, run: null };
  }
  return applySummon(current, followed, registry, result.target, ctx, handlers, entry, useAlt);
}

function replaceTop(overlay: MenuOverlay, frame: MenuFrame): MenuOverlay {
  return { type: 'menu', stack: [...overlay.stack.slice(0, -1), frame], confirmId: null, denied: null };
}

type HighlightableRow = {
  disabled?: boolean;
  dimmed?: boolean;
  failed?: true;
};

function isUnavailable(row: HighlightableRow | undefined): boolean {
  return row?.disabled === true || (row?.dimmed === true && row?.failed !== true);
}

function highlightIndex(listed: readonly HighlightableRow[], index: number): number {
  if (listed.length === 0) return -1;
  const start = Math.max(0, Math.min(index, listed.length - 1));
  for (let offset = 0; offset < listed.length; offset += 1) {
    const at = (start + offset) % listed.length;
    if (!isUnavailable(listed[at])) return at;
  }
  return -1;
}

function stepEnabled(listed: readonly HighlightableRow[], from: number, delta: 1 | -1): number {
  for (let offset = 1; offset <= listed.length; offset += 1) {
    const at = (from + delta * offset + listed.length * offset) % listed.length;
    if (!isUnavailable(listed[at])) return at;
  }
  return -1;
}

function goBack(overlay: MenuOverlay): MenuAction {
  if (overlay.stack.length <= 1) return { overlay: { type: 'closed' }, run: null };
  return {
    overlay: { type: 'menu', stack: overlay.stack.slice(0, -1), confirmId: null, denied: null },
    run: null,
  };
}

function rowsForFrame(
  registry: Registry,
  overlay: MenuOverlay,
  frame: MenuFrame,
  ctx: MenuContext,
  handlers: Handlers,
): Array<Row | FilterHit> {
  const listed = listedRows(registry, frame, ctx, handlers);
  if (frame.filter !== '' || frame.step !== undefined || overlay.denied === null) return listed;
  if (!breakGlassOffered(overlay.denied, ctx.breakGlassGrants ?? [], ctx.canBreakGlass === true, ctx.patientId)) {
    return listed;
  }
  return [...listed, breakGlassRow(listed)];
}

function breakGlassRow(listed: readonly { key: string }[]): Row {
  return {
    id: BREAK_GLASS_ROW_ID,
    key: unusedKey(listed, BREAK_GLASS_KEY),
    glyph: 'lock',
    label: 'Break glass',
    title: 'Break glass',
    kind: 'action',
    checked: false,
    dimmed: false,
  };
}

function unusedKey(listed: readonly { key: string }[], preferred: string): string {
  const used = new Set(listed.map((row) => row.key.toLowerCase()));
  if (!used.has(preferred)) return preferred;
  for (const letter of 'abcdefghijklmnopqrstuvwxyz1234567890') {
    if (!used.has(letter)) return letter;
  }
  return '';
}

function listedRows(registry: Registry, frame: MenuFrame, ctx: MenuContext, handlers: Handlers): Array<Row | FilterHit> {
  if (frame.step === 'input') return [];
  if (frame.step === 'select') return selectHits(frame);
  const entry = readEntry(registry, frame.menuId);
  if (entry?.provider !== undefined) {
    const provided = frame.provided ?? [];
    if (frame.filter === '') return [...provided];
    return filterHits(provided, frame.filter);
  }
  if (frame.filter === '') return rows(registry, frame.menuId, ctx, handlers);
  return filter(registry, frame.menuId, frame.filter, ctx, handlers);
}

function selectHits(frame: MenuFrame): Array<Row | FilterHit> {
  const picked = new Set(frame.picked ?? []);
  const listed: Row[] = [];
  for (const option of frame.options ?? []) {
    listed.push({
      id: option.id,
      key: option.key ?? '',
      glyph: option.glyph ?? 'circle',
      label: option.label,
      title: option.label,
      kind: 'action',
      ...(option.description === undefined ? {} : { description: option.description }),
      checked: picked.has(option.id),
      checkable: frame.multiple === true,
      dimmed: option.disabled !== undefined,
      ...(option.disabled === undefined ? {} : { disabled: true, reason: option.disabled }),
    });
  }
  if (frame.filter === '') return listed;
  return filterHits(listed, frame.filter).filter((hit) => hit.disabled !== true);
}

function filterHits(listed: readonly Row[], text: string): FilterHit[] {
  const hits: FilterHit[] = [];
  for (const row of listed) {
    const entry: Entry = { key: row.key, glyph: row.glyph, label: row.label };
    if (row.description !== undefined) entry.description = row.description;
    const matches = matchFields(row.id, entry, text);
    if (row.matchLabel !== undefined) collectMatches(matches, 'segment', row.matchLabel, text);
    if (matches.length === 0) continue;
    hits.push({ ...row, matches, path: [] });
  }
  return hits;
}

function levelLabel(registry: Registry, menuId: string, rootTitle: string): string {
  if (menuId === '') return rootTitle;
  const entry = readEntry(registry, menuId);
  if (entry === undefined) return menuId;
  return entry.title ?? entry.label;
}

function matchTextRanges(value: string, text: string): MatchRange[] {
  const matches: MatchRange[] = [];
  for (const token of Array.from(new Set(queryTokens(text)))) {
    collectSubstringMatches(matches, 'label', value, token);
  }
  return matches;
}

function rowView(
  registry: Registry,
  row: Row | FilterHit,
  filtered: boolean,
  highlighted: boolean,
  filterText: string,
  altHeld: boolean,
): MenuRowView {
  const entry = readEntry(registry, row.id);
  const useAlt = altHeld && row.alt !== undefined && row.disabled !== true;
  const alt = useAlt ? row.alt : undefined;
  const label = alt !== undefined ? alt.label : row.label;
  const matches =
    alt !== undefined
      ? filtered
        ? matchTextRanges(alt.label, filterText)
        : []
      : filtered && 'matches' in row
        ? row.matches.filter((match) => match.field === 'label')
        : [];
  const view: MenuRowView = {
    id: row.id,
    key: row.key,
    glyph: row.glyph,
    label,
    pieces: pieces(label, matches),
    checked: alt !== undefined ? false : row.checked,
    checkable: alt !== undefined ? false : entry?.checked !== undefined || row.checkable === true,
    dimmed: alt !== undefined ? alt.dimmed : row.dimmed,
    path: filtered && 'path' in row ? row.path : [],
    highlighted,
  };
  if (alt !== undefined) {
    view.altActive = true;
    if (alt.permission !== undefined) view.permission = alt.permission;
    if (alt.description !== undefined) view.detail = alt.description;
  } else {
    if (row.permission !== undefined) view.permission = row.permission;
    if (row.description !== undefined) view.detail = row.description;
  }
  if (row.favorite === true) view.favorite = true;
  if (row.disabled === true) {
    view.disabled = true;
    view.dimmed = true;
    view.reason = row.reason;
  }
  return view;
}

function readEntry(registry: Registry, id: string): Entry | undefined {
  if (!Object.hasOwn(registry, id)) return undefined;
  return registry[id];
}

function parentOf(id: string): string {
  const dot = id.lastIndexOf('.');
  if (dot === -1) return '';
  return id.slice(0, dot);
}

function lastSegment(id: string): string {
  const dot = id.lastIndexOf('.');
  if (dot === -1) return id;
  return id.slice(dot + 1);
}

function childIds(registry: Registry, menuId: string): string[] {
  const prefix = menuId === '' ? '' : menuId + '.';
  const depth = menuId === '' ? 1 : menuId.split('.').length + 1;
  const ids: string[] = [];
  for (const id of Object.keys(registry)) {
    if (menuId === '') {
      if (!id.includes('.')) ids.push(id);
      continue;
    }
    if (!id.startsWith(prefix)) continue;
    if (id.split('.').length === depth) ids.push(id);
  }
  return ids;
}

function asksConfirmValue(confirm: boolean | string | undefined): boolean {
  return confirm === true || typeof confirm === 'string';
}

function asksConfirm(entry: Entry): boolean {
  return asksConfirmValue(entry.confirm);
}

function passesWhen(entry: Entry, ctx: MenuContext, handlers: Handlers): boolean {
  if (entry.when === undefined) return true;
  const guard = handlers.when[entry.when];
  if (guard === undefined) return false;
  return guard(ctx);
}

function guardPasses(name: string | undefined, ctx: MenuContext, handlers: Handlers): boolean {
  if (name === undefined) return false;
  const guard = handlers.when[name];
  if (guard === undefined) return false;
  return guard(ctx);
}

function disabledReason(entry: Entry, ctx: MenuContext, handlers: Handlers): string | undefined {
  if (guardPasses(entry.disabled, ctx, handlers)) return entry.reason ?? DISABLED_REASON;
  if (guardPasses(entry.alsoDisabled, ctx, handlers)) return entry.alsoReason ?? DISABLED_REASON;
  return undefined;
}

function isDisabled(entry: Entry, ctx: MenuContext, handlers: Handlers): boolean {
  return disabledReason(entry, ctx, handlers) !== undefined;
}

function ancestorsPass(registry: Registry, route: string, ctx: MenuContext, handlers: Handlers): boolean {
  let parent = parentOf(route);
  while (parent !== '') {
    const entry = readEntry(registry, parent);
    if (entry !== undefined && (entry.hidden === true || !passesWhen(entry, ctx, handlers))) return false;
    parent = parentOf(parent);
  }
  return true;
}

function isChecked(entry: Entry, ctx: MenuContext, handlers: Handlers): boolean {
  if (entry.checked === undefined) return false;
  const guard = handlers.checked[entry.checked];
  if (guard === undefined) return false;
  return guard(ctx);
}

function isShown(
  registry: Registry,
  id: string,
  ctx: MenuContext,
  handlers: Handlers,
  memo: Map<string, boolean>,
): boolean {
  const cached = memo.get(id);
  if (cached !== undefined) return cached;
  const entry = readEntry(registry, id);
  if (entry === undefined || entry.hidden === true) {
    memo.set(id, false);
    return false;
  }
  if (!passesWhen(entry, ctx, handlers)) {
    memo.set(id, false);
    return false;
  }
  if (kindOf(entry) === 'submenu' && entry.provider === undefined) {
    const shown = childIds(registry, id).some((child) => isShown(registry, child, ctx, handlers, memo));
    memo.set(id, shown);
    return shown;
  }
  memo.set(id, true);
  return true;
}

export function spanLabel(template: string, span: MenuContext['span']): string {
  return template.replace('{span}', span ?? 'day');
}

function formatLabel(template: string, ctx: MenuContext): string {
  return spanLabel(template, ctx.span).replace(COUNTS_PLACEHOLDER, reviewsSuffix(ctx.reviewCounts ?? NO_REVIEWS));
}

function resolveAlt(alt: AltAction, ctx: MenuContext): ResolvedAlt {
  const missing = missingPermission(alt, ctx);
  const resolved: ResolvedAlt = {
    label: formatLabel(alt.label, ctx),
    run: alt.run,
    dimmed: missing !== undefined,
    canBreakGlass:
      missing !== undefined &&
      breakGlassOffered(missing, ctx.breakGlassGrants ?? [], ctx.canBreakGlass === true, ctx.patientId),
  };
  if (alt.description !== undefined) resolved.description = alt.description;
  if (alt.confirm !== undefined) resolved.confirm = alt.confirm;
  if (missing !== undefined) {
    resolved.permission = missing;
    resolved.denied = deniedMessage(missing, holderNames(ctx, missing));
  }
  return resolved;
}

function toRow(id: string, entry: Entry, ctx: MenuContext, handlers: Handlers): Row {
  const label = formatLabel(entry.label, ctx);
  const row: Row = {
    id,
    key: entry.key,
    glyph: entry.glyph,
    label,
    title: entry.title ?? label,
    kind: kindOf(entry),
    checked: isChecked(entry, ctx, handlers),
    dimmed: false,
  };
  if (entry.description !== undefined) row.description = entry.description;
  if (entry.favorite === true) row.favorite = true;
  if (entry.alt !== undefined) row.alt = resolveAlt(entry.alt, ctx);
  const missing = missingPermission(entry, ctx);
  if (missing !== undefined) {
    row.dimmed = true;
    row.permission = missing;
  }
  const reason = disabledReason(entry, ctx, handlers);
  if (reason !== undefined) {
    row.disabled = true;
    row.reason = reason;
  }
  return row;
}

const WORD_CHAR = /[\p{L}\p{N}]/u;

type EntryMatch = {
  matches: MatchRange[];
  tier: number;
};

function queryTokens(text: string): string[] {
  const trimmed = text.trim().toLowerCase();
  if (trimmed === '') return [];
  return trimmed.split(/\s+/);
}

function kindRank(kind: Kind): number {
  if (kind === 'action') return 0;
  if (kind === 'link') return 1;
  return 2;
}

function isWordChar(ch: string | undefined): boolean {
  return ch !== undefined && WORD_CHAR.test(ch);
}

function charBefore(text: string, index: number): string | undefined {
  if (index <= 0) return undefined;
  if (index >= 2) {
    const lead = text.charCodeAt(index - 2);
    const trail = text.charCodeAt(index - 1);
    if (lead >= 0xd800 && lead <= 0xdbff && trail >= 0xdc00 && trail <= 0xdfff) {
      return text.slice(index - 2, index);
    }
  }
  return text.charAt(index - 1);
}

function charAt(text: string, index: number): string | undefined {
  if (index < 0 || index >= text.length) return undefined;
  const code = text.codePointAt(index);
  if (code === undefined) return undefined;
  return String.fromCodePoint(code);
}

function collectSubstringMatches(
  matches: MatchRange[],
  field: MatchField,
  value: string,
  needle: string,
): boolean {
  const haystack = value.toLowerCase();
  if (needle.length === 0) return false;
  let matched = false;
  let from = 0;
  while (from <= haystack.length - needle.length) {
    const start = haystack.indexOf(needle, from);
    if (start < 0) break;
    matches.push({ field, start, end: start + needle.length });
    matched = true;
    from = start + needle.length;
  }
  return matched;
}

function collectWholeWordMatches(
  matches: MatchRange[],
  field: MatchField,
  value: string,
  needle: string,
): boolean {
  const haystack = value.toLowerCase();
  if (needle.length === 0) return false;
  const checkLeft = isWordChar(charAt(needle, 0));
  const checkRight = isWordChar(charBefore(needle, needle.length));
  let matched = false;
  let from = 0;
  while (from <= haystack.length - needle.length) {
    const start = haystack.indexOf(needle, from);
    if (start < 0) break;
    const end = start + needle.length;
    const leftOk = !checkLeft || !isWordChar(charBefore(haystack, start));
    const rightOk = !checkRight || !isWordChar(charAt(haystack, end));
    if (leftOk && rightOk) {
      matches.push({ field, start, end });
      matched = true;
      from = end;
    } else {
      from = start + 1;
    }
  }
  return matched;
}

function matchTier(
  label: string,
  aliases: readonly string[],
  fullQuery: string,
  nonDescriptionTokens: number,
  descriptionOnlyTokens: number,
): number {
  const labelLower = label.toLowerCase();
  if (labelLower === fullQuery) return 0;
  if (labelLower.startsWith(fullQuery)) return 1;
  const aliasesLower = aliases.map((alias) => alias.toLowerCase());
  if (aliasesLower.some((alias) => alias === fullQuery)) return 2;
  if (aliasesLower.some((alias) => alias.startsWith(fullQuery))) return 3;
  if (descriptionOnlyTokens === 0) return 4;
  if (nonDescriptionTokens > 0) return 5;
  return 6;
}

function matchEntry(id: string, entry: Entry, tokens: readonly string[], fullQuery: string): EntryMatch | null {
  const uniqueTokens = Array.from(new Set(tokens));
  const segment = lastSegment(id);
  const aliases = entry.aliases ?? [];
  const description = entry.description;
  const matches: MatchRange[] = [];
  let nonDescriptionTokens = 0;
  let descriptionOnlyTokens = 0;
  for (const token of uniqueTokens) {
    const inLabel = collectSubstringMatches(matches, 'label', entry.label, token);
    const inSegment = collectSubstringMatches(matches, 'segment', segment, token);
    let inAlias = false;
    for (const alias of aliases) {
      if (collectSubstringMatches(matches, 'alias', alias, token)) inAlias = true;
    }
    const inDescription =
      description !== undefined && collectWholeWordMatches(matches, 'description', description, token);
    const matchedPrimary = inLabel || inSegment || inAlias;
    if (!matchedPrimary && !inDescription) return null;
    if (matchedPrimary) nonDescriptionTokens += 1;
    else descriptionOnlyTokens += 1;
  }
  const tier = matchTier(entry.label, aliases, fullQuery, nonDescriptionTokens, descriptionOnlyTokens);
  return { matches, tier };
}

function matchFields(id: string, entry: Entry, text: string): MatchRange[] {
  const matches: MatchRange[] = [];
  collectMatches(matches, 'label', entry.label, text);
  collectMatches(matches, 'segment', lastSegment(id), text);
  if (entry.description !== undefined) collectMatches(matches, 'description', entry.description, text);
  return matches;
}

function collectMatches(matches: MatchRange[], field: MatchField, value: string, text: string): void {
  const haystack = value.toLowerCase();
  const needle = text.toLowerCase();
  if (needle.length === 0) return;
  let from = 0;
  while (from <= haystack.length) {
    const start = haystack.indexOf(needle, from);
    if (start < 0) return;
    matches.push({ field, start, end: start + needle.length });
    from = start + needle.length;
  }
}

function duplicateKeyErrors(registry: Registry): LintError[] {
  const groups = new Map<string, Map<string, string[]>>();
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined || entry.hidden === true) continue;
    const menuId = parentOf(id);
    let byKey = groups.get(menuId);
    if (byKey === undefined) {
      byKey = new Map();
      groups.set(menuId, byKey);
    }
    const normalized = entry.key.toLowerCase();
    const ids = byKey.get(normalized);
    if (ids === undefined) byKey.set(normalized, [id]);
    else ids.push(id);
  }
  const errors: LintError[] = [];
  for (const [menuId, byKey] of groups) {
    for (const [key, ids] of byKey) {
      if (ids.length < 2) continue;
      const where = menuId === '' ? 'root' : menuId;
      errors.push({
        code: 'duplicate-key',
        message: 'key ' + key + ' repeats in ' + where,
        ids: [...ids],
      });
    }
  }
  return errors;
}

function verbLetterErrors(registry: Registry): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined || entry.hidden === true) continue;
    const segment = lastSegment(id);
    if (!Object.hasOwn(VERB_KEY, segment)) continue;
    const expected = VERB_KEY[segment];
    if (expected === undefined) continue;
    if (entry.key === expected) continue;
    errors.push({
      code: 'verb-letter',
      message: segment + ' uses ' + entry.key + ', expected ' + expected,
      id,
    });
  }
  return errors;
}

function altErrors(registry: Registry): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined || entry.alt === undefined) continue;
    if (entry.run === undefined || entry.target !== undefined || entry.provider !== undefined) {
      errors.push({
        code: 'invalid-alt',
        message: id + ' sets alt on a non-action entry',
        id,
      });
    }
    if (typeof entry.alt.label !== 'string' || entry.alt.label.trim() === '') {
      errors.push({
        code: 'invalid-alt',
        message: id + '.alt.label must be a non-empty string',
        id,
      });
    }
    if (typeof entry.alt.run !== 'string' || entry.alt.run.trim() === '') {
      errors.push({
        code: 'invalid-alt',
        message: id + '.alt.run must be a non-empty string',
        id,
      });
    }
  }
  return errors;
}

function unregisteredErrors(registry: Registry, handlers: Handlers): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined) continue;
    for (const [field, name] of namedHandlers(entry)) {
      if (isRegistered(handlers, field, name)) continue;
      errors.push({
        code: 'unregistered',
        message: field + ' ' + name + ' on ' + id + ' is not registered',
        id,
        field,
      });
    }
  }
  return errors;
}

function screenHandlerErrors(registry: Registry, screens: readonly ScreenLintTarget[]): LintError[] {
  const errors: LintError[] = [];
  for (const screen of screens) {
    const seen = new Set<string>();
    const visit = (menuId: string): void => {
      for (const row of rows(registry, menuId, screen.ctx, screen.handlers)) {
        if (seen.has(row.id)) continue;
        seen.add(row.id);
        const entry = readEntry(registry, row.id);
        if (entry === undefined) continue;
        for (const [field, name] of namedHandlers(entry)) {
          if (isRegistered(screen.handlers, field, name)) continue;
          errors.push({
            code: 'unregistered',
            message: `${field} ${name} on ${row.id} is not registered on ${screen.name}`,
            id: row.id,
            field,
          });
        }
        visit(row.id);
      }
    };
    visit(screen.base ?? '');
  }
  return errors;
}

function namedHandlers(entry: Entry): Array<[HandlerField, string]> {
  const found: Array<[HandlerField, string]> = [];
  if (entry.run !== undefined) found.push(['run', entry.run]);
  if (entry.alt !== undefined && typeof entry.alt.run === 'string' && entry.alt.run.trim() !== '') {
    found.push(['alt.run', entry.alt.run]);
  }
  if (entry.when !== undefined) found.push(['when', entry.when]);
  if (entry.checked !== undefined) found.push(['checked', entry.checked]);
  if (entry.disabled !== undefined) found.push(['disabled', entry.disabled]);
  if (entry.alsoDisabled !== undefined) found.push(['disabled', entry.alsoDisabled]);
  if (entry.provider !== undefined) found.push(['provider', entry.provider]);
  return found;
}

function isRegistered(handlers: Handlers, field: HandlerField, name: string): boolean {
  if (field === 'run' || field === 'alt.run') return Object.hasOwn(handlers.run, name);
  if (field === 'when' || field === 'disabled') return Object.hasOwn(handlers.when, name);
  if (field === 'checked') return Object.hasOwn(handlers.checked, name);
  return Object.hasOwn(handlers.provider, name);
}

const CHART_RECORD_RUN = 'record_chart';

function checkPostingTarget(
  id: string,
  runName: string,
  confirm: boolean | string | undefined,
  handlers: Handlers,
  suffix: string,
  errors: LintError[],
): void {
  const handler = handlers.run[runName];
  if (handler === undefined) return;
  const asks = asksConfirmValue(confirm);
  if (runName === CHART_RECORD_RUN) {
    if (handler.posts !== true) {
      errors.push({
        code: 'chart-row-not-posting',
        message:
          runName +
          ' on ' +
          id +
          suffix +
          ' does not declare posts (' +
          CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE +
          ')',
        id,
      });
    } else if (
      handler.confirmExemption !== CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE &&
      !asks
    ) {
      errors.push({
        code: 'posts-without-confirm',
        message: runName + ' on ' + id + suffix + ' posts without confirm',
        id,
      });
    }
    return;
  }
  if (handler.posts !== true || asks) return;
  errors.push({
    code: 'posts-without-confirm',
    message: runName + ' on ' + id + suffix + ' posts without confirm',
    id,
  });
}

function postsErrors(registry: Registry, handlers: Handlers): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined) continue;
    if (entry.run !== undefined) {
      checkPostingTarget(id, entry.run, entry.confirm, handlers, '', errors);
    }
    if (entry.alt !== undefined && typeof entry.alt.run === 'string' && entry.alt.run.trim() !== '') {
      checkPostingTarget(id, entry.alt.run, entry.alt.confirm, handlers, ' (alt)', errors);
    }
  }
  return errors;
}

function hotkeyErrors(registry: Registry, hotkeys: readonly string[]): LintError[] {
  const errors: LintError[] = [];
  for (const route of hotkeys) {
    if (Object.hasOwn(registry, route)) continue;
    errors.push({
      code: 'unresolved-hotkey',
      message: 'hotkey route ' + route + ' does not resolve',
      route,
    });
  }
  return errors;
}

function isHiddenOrAncestorHidden(registry: Registry, id: string): boolean {
  let current = id;
  while (current !== '') {
    const entry = readEntry(registry, current);
    if (entry?.hidden === true) return true;
    current = parentOf(current);
  }
  return false;
}

function missingParentErrors(registry: Registry): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const parent = parentOf(id);
    if (parent === '') continue;
    const parentEntry = readEntry(registry, parent);
    if (parentEntry === undefined) {
      errors.push({
        code: 'missing-parent',
        message: id + ' is missing parent ' + parent,
        id,
      });
      continue;
    }
    if (kindOf(parentEntry) !== 'submenu') {
      errors.push({
        code: 'missing-parent',
        message: id + ' has non-submenu parent ' + parent,
        id,
      });
    }
  }
  return errors;
}

function missingTargetErrors(registry: Registry): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined || entry.target === undefined) continue;
    if (isHiddenOrAncestorHidden(registry, id)) continue;
    if (!Object.hasOwn(registry, entry.target)) {
      errors.push({
        code: 'missing-target',
        message: id + ' links to missing ' + entry.target,
        id,
      });
      continue;
    }
    if (isHiddenOrAncestorHidden(registry, entry.target)) {
      errors.push({
        code: 'missing-target',
        message: id + ' links to hidden ' + entry.target,
        id,
      });
    }
  }
  return errors;
}

function providerChildErrors(registry: Registry): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined || entry.provider === undefined) continue;
    const prefix = id + '.';
    const children = Object.keys(registry).filter((child) => child.startsWith(prefix));
    if (children.length === 0) continue;
    errors.push({
      code: 'provider-children',
      message: id + ' has a provider and static children',
      id,
      ids: children,
    });
  }
  return errors;
}

function multipleKindErrors(registry: Registry): LintError[] {
  const errors: LintError[] = [];
  for (const id of Object.keys(registry)) {
    const entry = readEntry(registry, id);
    if (entry === undefined) continue;
    const fields: Array<'run' | 'target' | 'provider'> = [];
    if (entry.run !== undefined) fields.push('run');
    if (entry.target !== undefined) fields.push('target');
    if (entry.provider !== undefined) fields.push('provider');
    if (fields.length < 2) continue;
    errors.push({
      code: 'multiple-kind',
      message: id + ' sets ' + fields.join(', '),
      id,
    });
  }
  return errors;
}
