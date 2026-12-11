import { MenuCancel, createMenuController } from './controller.ts';
import type { ReviewCounts } from './breakglass.ts';
import { chipLabel } from './currentPatient.ts';
import type { MenuController, MenuSurface } from './controller.ts';
import {
  BREAK_GLASS_RUN,
  acceptConfirm,
  activateRow,
  filterKeybindings,
  followSummon,
  keybindings,
  offered as routeOffered,
  offeredRows as collectOfferedRows,
  openRoot,
  pressKeys,
  pressMenu,
} from './model.ts';
import type {
  CurrentPatient,
  Handlers,
  KeyBinding,
  MenuAction,
  MenuContext,
  MenuOverlay,
  Overlay,
  Registry,
  RunHandler,
} from './model.ts';
import type { TypedSpec } from './parsers.ts';
import type { PeopleSearch } from './people.ts';
import { chartRun, type ChartActions } from './chart.ts';
import { handlersFor, registry as baseRegistry, rootTitleFor, scheduleHotkeys, scheduleRun, type ScheduleActions } from './registry.ts';

export type SpaceAction = 'handled' | 'pass';

export type MenuContribution = {
  run: Readonly<Record<string, RunHandler>>;
  ctx: () => MenuContext;
  space?: (target: EventTarget | null) => SpaceAction;
  loading?: () => boolean;
};

export const SHELL_ACTION_IDS = [
  'sign_out',
  'toggle_privacy',
  'register_patient',
  'add_insurance',
  'verify_coverage',
  'record_predetermination',
  'request_predetermination',
  'emergency_visit',
  'show_patient_card',
  'update_person_details',
  'set_provider_of_record',
  'set_treatment_follow_up_owner',
  'set_recall_plan',
  'set_patient_referral',
  'set_outreach_stop',
  'manage_communication',
  'record_follow_up_call',
  'manage_forms',
  'merge_patient',
  'show_ledger',
  'manage_membership',
  'ledger_charge',
  'ledger_payment',
  'ledger_payment_plan',
  'ledger_end_payment_plan',
  'ledger_refund',
  'ledger_unapply',
  'ledger_apply_credit',
  'ledger_waive_fee',
  'ledger_reverse',
  'ledger_statement',
  'ledger_family_statement',
  'show_day_sheet',
  'show_morning_huddle',
  'show_practice_scorecard',
  'print_day_sheet',
  'choose_day_sheet_day',
  'show_reports',
  'show_worklists',
  'choose_report_period',
  'choose_report_filter',
  'drill_report_row',
  'report_back',
  'open_report_patient',
  'print_report',
  'report_export',
  'deposit_funds',
  'close_books',
  'reopen_books',
  'show_close_history',
  'show_month_close',
  'import_remittance',
  'show_claims',
  'claims_new',
  'claims_attach',
  'claims_submit',
  'claims_eob',
  'claims_recoup',
  'claims_unpost',
  'claims_close',
  'claims_refuse',
  'claims_discard',
  'claims_replace',
  'claims_fix',
  'show_break_glass_reviews',
  'reviews_review',
  'reviews_flag',
  'reviews_undo',
  'show_users',
  'show_sessions',
  'set_up_second_factor',
  'set_fee',
  'create_dhmo_plan',
  'set_provider_network',
  'set_idle_lock',
  'set_office_billing',
  'set_analytics_goals',
  'show_referral_sources',
  'show_labs',
  'show_referral_providers',
  'set_practice_policies',
  'export_practice',
  'set_online_booking_rule',
  'show_api_clients',
  'show_integrations',
  'show_workflows',
  'show_quick_buttons',
  'show_learn',
  'show_waitlist',
  'show_record_bundle',
  'show_intake_requests',
  'show_estimate',
  'print_estimate',
  'correct_annual_max',
  'give_good_faith_estimate',
  'print_good_faith_estimate',
  'open_tasks',
  'new_task',
  'complete_task',
  'reassign_task',
  'snooze_task',
  'reopen_task',
  'cancel_task',
  'open_daily_exceptions',
  'open_exception_thresholds',
] as const;

export type ShellActionId = (typeof SHELL_ACTION_IDS)[number];

export type ShellActionMap = Readonly<Record<ShellActionId, () => void>>;

const POSTING_SHELL_ACTIONS: ReadonlySet<ShellActionId> = new Set([
  'ledger_charge',
  'claims_discard',
  'claims_replace',
  'export_practice',
]);

export type ShellDeps = {
  read(): Overlay;
  write(overlay: Overlay): void;
  onAltChange?: (held: boolean) => void;
  registry?: () => Registry;
  contribution(): MenuContribution | null;
  people: PeopleSearch;
  officeId(): string | null;
  current(): CurrentPatient | null;
  setCurrent(next: CurrentPatient | null): void;
  privacy(): boolean;
  emergencyTypes(): number | null;
  ledgerOpen(): boolean;
  ledgerRowActions(): readonly string[];
  ledgerPlanActions(): readonly string[] | null;
  ledgerApplicableCredit(): number | null;
  daySheetOpen(): boolean;
  reportOpen(): boolean;
  reportRowActions(): readonly string[];
  reportDrilled(): boolean;
  reportFilterable(): boolean;
  claimsOpen(): boolean;
  claimActions(): readonly string[];
  claimFixable(): boolean;
  claimRecoupable(): boolean;
  reviewsOpen(): boolean;
  reviewActions(): readonly string[];
  reviewUndoable(): boolean;
  reviewCounts(): ReviewCounts;
  estimateOpen(): boolean;
  goodFaithOpen(): boolean;
  goodFaithActions(): readonly string[];
  goodFaithGiven(): boolean;
  tasksOpen?: () => boolean;
  taskActions?: () => readonly string[];
  actions: ShellActionMap;
};

export type MenuShell = MenuSurface & {
  controller: MenuController;
  ctx(): MenuContext;
  handlers(): Handlers;
  rootTitle(): string;
  keyItems(filter: string): KeyBinding[];
  space(target: EventTarget | null): SpaceAction;
  altHeld(): boolean;
  setAltHeld(held: boolean): void;
  press(key: string, alt?: boolean): MenuAction | null;
  pressKeys(key: string): boolean;
  choose(id: string, alt?: boolean): void;
  confirm(): void;
  type(value: string): void;
  cancelPrompt(): void;
  open(menuId?: string): void;
  openPatient(person: CurrentPatient): void;
  hold(key: string): void;
};

export type ShellBuiltInActions = {
  write(overlay: Overlay): void;
  clearPatient(): void;
};

export function shellRun(
  actions: ShellActionMap,
  builtIn: ShellBuiltInActions = { write: noop, clearPatient: noop },
): Record<string, RunHandler> {
  const run: Record<string, RunHandler> = {
    show_keybindings: { fn: () => builtIn.write({ type: 'keys', filter: '' }) },
    clear_patient: { fn: builtIn.clearPatient },
  };
  for (const id of SHELL_ACTION_IDS) {
    run[id] = POSTING_SHELL_ACTIONS.has(id) ? { fn: actions[id], posts: true } : { fn: actions[id] };
  }
  return run;
}

const CLOSED: Overlay = { type: 'closed' };
const WORKING: Overlay = { type: 'working' };
export const HELD_KEY_CAP = 8;
const UNHELD_KEYS: readonly string[] = ['Shift', 'Alt'];
const CANCEL: MenuAction = { overlay: CLOSED, run: null, settle: { type: 'cancel' } };

export function confirming(overlay: Overlay): boolean {
  if (overlay.type !== 'menu') return false;
  return overlay.confirmId !== null || overlay.stack[overlay.stack.length - 1]?.confirms === true;
}

const noop = () => {};

const NOOP_SHELL_ACTIONS = Object.fromEntries(
  SHELL_ACTION_IDS.map((id) => [id, noop]),
) as ShellActionMap;

export function lintHandlers(): Handlers {
  const noSchedule = new Proxy({}, { get: () => noop }) as ScheduleActions;
  const noChart = new Proxy({}, { get: () => noop }) as ChartActions;
  return handlersFor(
    { ...shellRun(NOOP_SHELL_ACTIONS), ...scheduleRun(noSchedule), ...chartRun(noChart) },
    { people: () => [] },
  );
}

export function createMenuShell(deps: ShellDeps): MenuShell {
  const activeRegistry = (): Registry => deps.registry?.() ?? baseRegistry;
  const pendingReads = new Set<(reason: unknown) => void>();
  let held: string[] = [];
  let altState = false;
  let dropTimer: ReturnType<typeof setTimeout> | null = null;

  function setAltHeld(nextHeld: boolean): void {
    const next = nextHeld && deps.read().type === 'menu';
    if (altState === next) return;
    altState = next;
    deps.onAltChange?.(altState);
  }

  function altHeld(): boolean {
    return altState;
  }

  function writeOverlay(next: Overlay): void {
    if (next.type !== 'menu') setAltHeld(false);
    deps.write(next);
  }

  const controller = createMenuController({ read: deps.read, write: writeOverlay });
  const shellHandlers = shellRun(deps.actions, {
    write: writeOverlay,
    clearPatient: () => deps.setCurrent(null),
  });

  function ctx(): MenuContext {
    const screen = deps.contribution();
    const base: MenuContext = screen === null ? { permissions: [] } : screen.ctx();
    const current = deps.current();
    return { ...base, officeId: deps.officeId(), current, patientId: current?.patientId ?? null, privacy: deps.privacy(), ledgerOpen: deps.ledgerOpen(), ledgerRowActions: deps.ledgerRowActions(), ledgerPlanActions: deps.ledgerPlanActions(), ledgerApplicableCredit: deps.ledgerApplicableCredit(), daySheetOpen: deps.daySheetOpen(), reportOpen: deps.reportOpen(), reportRowActions: deps.reportRowActions(), reportDrilled: deps.reportDrilled(), reportFilterable: deps.reportFilterable(), estimateOpen: deps.estimateOpen(), goodFaithOpen: deps.goodFaithOpen(), goodFaithActions: deps.goodFaithActions(), goodFaithGiven: deps.goodFaithGiven(), claimsOpen: deps.claimsOpen(), claimActions: deps.claimActions(), claimFixable: deps.claimFixable(), claimRecoupable: deps.claimRecoupable(), reviewsOpen: deps.reviewsOpen(), reviewActions: deps.reviewActions(), reviewUndoable: deps.reviewUndoable(), reviewCounts: deps.reviewCounts(), tasksOpen: deps.tasksOpen?.() ?? false, taskActions: deps.taskActions?.() ?? [], emergencyTypes: deps.emergencyTypes() };
  }

  function handlers(): Handlers {
    const screen = deps.contribution();
    return handlersFor({ ...shellHandlers, ...screen?.run }, { people: deps.people.provider });
  }

  function rootTitle(): string {
    return rootTitleFor(ctx().screen);
  }

  function keyItems(filter: string): KeyBinding[] {
    return filterKeybindings(keybindings(activeRegistry(), scheduleHotkeys, ctx(), handlers(), rootTitle()), filter);
  }

  function space(target: EventTarget | null): SpaceAction {
    const screen = deps.contribution();
    return screen?.space?.(target) ?? 'pass';
  }

  function runNamed(name: string, route?: string): void {
    handlers().run[name]?.fn({ ...ctx(), route });
  }

  function patientFrame(current: MenuOverlay, person: CurrentPatient): MenuOverlay {
    return {
      type: 'menu',
      stack: [
        ...current.stack,
        {
          menuId: 'patient',
          filter: '',
          index: 0,
          prompt: chipLabel(person, deps.privacy()),
        },
      ],
      confirmId: null,
      denied: null,
    };
  }

  function apply(action: MenuAction): void {
    if (action.run === BREAK_GLASS_RUN) {
      writeOverlay(action.overlay);
      runNamed(BREAK_GLASS_RUN);
      return;
    }
    const current = deps.read();
    if (action.pick !== undefined && current.type === 'menu') {
      const person = deps.people.found(action.pick);
      if (person !== null) {
        deps.setCurrent(person);
        writeOverlay(patientFrame(current, person));
        return;
      }
    }
    writeOverlay(action.overlay);
    if (action.run !== null) runNamed(action.run, action.route);
  }

  function open(menuId = ''): void {
    if (deps.read().type === 'menu') controller.observe(CANCEL);
    setAltHeld(false);
    writeOverlay(openRoot(menuId));
  }

  function close(): void {
    if (deps.read().type === 'menu') controller.observe(CANCEL);
    if (deps.read().type === 'working') cancelReads();
    setAltHeld(false);
    writeOverlay(CLOSED);
  }

  function hold(key: string): void {
    if (UNHELD_KEYS.includes(key) || held.length >= HELD_KEY_CAP) return;
    held.push(key);
  }

  function dropHeld(): void {
    held = [];
  }

  function dropHeldAfterTask(): void {
    if (dropTimer !== null) clearTimeout(dropTimer);
    dropTimer = setTimeout(() => {
      dropTimer = null;
      if (pendingReads.size === 0) dropHeld();
    }, 0);
  }

  function replayHeld(): void {
    while (held.length > 0) {
      if (confirming(deps.read())) return dropHeld();
      const given = deps.read();
      const key = held.shift() ?? '';
      const action = press(key);
      if (action === null || action.overlay === given) return dropHeld();
      if (action.settle?.type === 'resolve') return dropHeldAfterTask();
    }
  }

  function pushed<T>(step: Promise<T>): Promise<T> {
    replayHeld();
    return step;
  }

  function cancelReads(): void {
    dropHeld();
    const cancelled = [...pendingReads];
    pendingReads.clear();
    for (const reject of cancelled) reject(new MenuCancel());
  }

  function wait<T>(read: Promise<T>): Promise<T> {
    if (deps.read().type === 'closed') writeOverlay(WORKING);
    return new Promise<T>((resolve, reject) => {
      pendingReads.add(reject);
      const settled = (): boolean => {
        if (!pendingReads.delete(reject)) return false;
        if (pendingReads.size === 0 && deps.read().type === 'working') writeOverlay(CLOSED);
        if (pendingReads.size === 0) dropHeldAfterTask();
        return true;
      };
      read.then(
        (value) => {
          if (settled()) resolve(value);
        },
        (error: unknown) => {
          if (!settled()) return;
          dropHeld();
          reject(error);
        },
      );
    });
  }

  function toggle(menuId?: string): void {
    if (deps.read().type === 'menu') close();
    else open(menuId);
  }

  function isOpen(): boolean {
    return deps.read().type !== 'closed';
  }

  function summon(route: string, entry = ''): void {
    apply(followSummon(activeRegistry(), route, ctx(), handlers(), CLOSED, entry));
  }

  function offered(route: string): boolean {
    return routeOffered(activeRegistry(), route, ctx(), handlers());
  }

  function offeredRows(): KeyBinding[] {
    const current = ctx();
    return collectOfferedRows(activeRegistry(), scheduleHotkeys, current, handlers(), current.screen === 'home' ? '' : rootTitle());
  }

  function press(key: string, alt?: boolean): MenuAction | null {
    const current = deps.read();
    if (current.type !== 'menu') return null;
    const action = pressMenu(current, key, activeRegistry(), ctx(), handlers(), alt ?? altState);
    if (action === null) return null;
    controller.observe(action);
    apply(action);
    return action;
  }

  function pressKeyList(key: string): boolean {
    const current = deps.read();
    if (current.type !== 'keys') return false;
    const items = keyItems(current.filter);
    if (key === 'Enter') {
      const item = items[Math.min(current.index ?? 0, items.length - 1)];
      if (item !== undefined) choose(item.id);
      return true;
    }
    const next = pressKeys(current, key, items.length);
    if (next === null) return false;
    writeOverlay(next);
    return true;
  }

  function choose(id: string, alt?: boolean): void {
    const read = deps.read();
    const current = read.type === 'menu' ? read : CLOSED;
    const action = activateRow(current, id, activeRegistry(), ctx(), handlers(), alt ?? altState);
    controller.observe(action);
    apply(action);
  }

  function confirm(): void {
    const current = deps.read();
    if (current.type !== 'menu') return;
    const frame = current.stack[current.stack.length - 1];
    if (frame?.step === 'input' || frame?.step === 'select') {
      press('Enter');
      return;
    }
    if (current.confirmId === null) return;
    apply(acceptConfirm(activeRegistry(), current.confirmId, ctx(), handlers(), current.confirmAlt === true));
  }

  function type(value: string): void {
    const current = deps.read();
    if (current.type !== 'menu') return;
    const frame = current.stack[current.stack.length - 1];
    if (frame?.step !== 'input') return;
    writeOverlay({
      type: 'menu',
      stack: [...current.stack.slice(0, -1), { ...frame, filter: value, index: 0 }],
      confirmId: current.confirmId,
      denied: current.denied,
    });
  }

  function cancelPrompt(): void {
    const current = deps.read();
    if (current.type !== 'menu') return;
    const frame = current.stack[current.stack.length - 1];
    if (frame?.step === 'input' && frame.filter !== '') press('Escape');
    press('Escape');
  }

  function openPatient(person: CurrentPatient): void {
    deps.setCurrent(person);
    setAltHeld(false);
    writeOverlay(patientFrame(openRoot(), person));
  }

  return {
    controller,
    select: (options, opts) => pushed(controller.select(options, opts)),
    input: (prompt, opts) => pushed(controller.input(prompt, opts)),
    typed: ((prompt: string, spec: TypedSpec) => pushed(controller.typed(prompt, spec))) as MenuShell['typed'],
    ctx,
    handlers,
    rootTitle,
    keyItems,
    space,
    altHeld,
    setAltHeld,
    press,
    pressKeys: pressKeyList,
    choose,
    confirm,
    type,
    cancelPrompt,
    open,
    openPatient,
    close,
    toggle,
    summon,
    offered,
    offeredRows,
    isOpen,
    wait,
    hold,
  };
}
