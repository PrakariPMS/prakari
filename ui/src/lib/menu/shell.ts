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

export type ShellDeps = {
  read(): Overlay;
  write(overlay: Overlay): void;
  onAltChange?: (held: boolean) => void;
  registry?: () => Registry;
  contribution(): MenuContribution | null;
  people: PeopleSearch;
  signOut(): void;
  officeId(): string | null;
  current(): CurrentPatient | null;
  setCurrent(next: CurrentPatient | null): void;
  privacy(): boolean;
  togglePrivacy(): void;
  registerPatient(): void;
  addInsurance(): void;
  verifyCoverage(): void;
  recordPredetermination(): void;
  requestPredetermination(): void;
  bookEmergencyVisit(): void;
  emergencyTypes(): number | null;
  showPatientCard(): void;
  updatePersonDetails(): void;
  setProviderOfRecord(): void;
  setTreatmentFollowUpOwner(): void;
  setRecallPlan(): void;
  setPatientReferral(): void;
  setOutreachStop(): void;
  manageCommunication(): void;
  recordFollowUpCall(): void;
  manageForms(): void;
  mergePatient(): void;
  ledgerOpen(): boolean;
  ledgerRowActions(): readonly string[];
  ledgerPlanActions(): readonly string[] | null;
  ledgerApplicableCredit(): number | null;
  showLedger(): void;
  manageMembership(): void;
  postLedgerCharges(): void;
  takeLedgerPayment(): void;
  setUpLedgerPaymentPlan(): void;
  endLedgerPaymentPlan(): void;
  refundLedger(): void;
  unapplyLedger(): void;
  applyLedgerCredit(): void;
  waiveLedgerFee(): void;
  reverseLedgerRow(): void;
  printStatement(): void;
  printFamilyStatement(): void;
  daySheetOpen(): boolean;
  showDaySheet(): void;
  printDaySheet(): void;
  chooseDaySheetDay(): void;
  showMorningHuddle?: () => void;
  showPracticeScorecard?: () => void;
  setAnalyticsGoals?: () => void;
  reportOpen(): boolean;
  reportRowActions(): readonly string[];
  reportDrilled(): boolean;
  reportFilterable(): boolean;
  showReports(): void;
  showWorklists(): void;
  chooseReportPeriod(): void;
  chooseReportFilter(): void;
  drillReportRow(): void;
  reportBack(): void;
  openReportPatient(): void;
  printReport(): void;
  exportReport(): void;
  depositFunds(): void;
  closeBooks(): void;
  reopenBooks(): void;
  showCloseHistory(): void;
  showMonthClose(): void;
  importRemittance(): void;
  claimsOpen(): boolean;
  claimActions(): readonly string[];
  claimFixable(): boolean;
  claimRecoupable(): boolean;
  showClaims(): void;
  newClaim(): void;
  attachClaim(): void;
  submitClaim(): void;
  postClaimEob(): void;
  recoupClaim(): void;
  unpostClaim(): void;
  closeClaim(): void;
  refuseClaim(): void;
  discardClaim(): void;
  replaceClaim(): void;
  fixClaim(): void;
  reviewsOpen(): boolean;
  reviewActions(): readonly string[];
  reviewUndoable(): boolean;
  reviewCounts(): ReviewCounts;
  showReviews(): void;
  reviewUse(): void;
  flagUse(): void;
  undoReview(): void;
  showUsers(): void;
  showSessions(): void;
  setUpSecondFactor(): void;
  setFee(): void;
  createDhmoPlan(): void;
  setProviderNetwork(): void;
  setIdleLock(): void;
  setOfficeBilling?: () => void;
  showReferralSources(): void;
  showLabs(): void;
  showReferralProviders(): void;
  setPracticePolicies(): void;
  exportPractice(): void;
  setOnlineBookingRule(): void;
  showApiClients(): void;
  showIntegrations(): void;
  showWorkflows?: () => void;
  showQuickButtons?: () => void;
  showLearn?: () => void;
  showWaitlist(): void;
  showRecordBundle(): void;
  showIntakeRequests(): void;
  estimateOpen(): boolean;
  showEstimate(): void;
  printEstimate(): void;
  correctAnnualMax(): void;
  goodFaithOpen(): boolean;
  goodFaithActions(): readonly string[];
  goodFaithGiven(): boolean;
  giveGoodFaith(): void;
  printGoodFaith(): void;
  tasksOpen?: () => boolean;
  taskActions?: () => readonly string[];
  openTasks?: () => void;
  newTask?: () => void;
  completeTask?: () => void;
  reassignTask?: () => void;
  snoozeTask?: () => void;
  reopenTask?: () => void;
  cancelTask?: () => void;
  openDailyExceptions?: () => void;
  openExceptionThresholds?: () => void;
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

export type ShellActions = {
  write(overlay: Overlay): void;
  signOut(): void;
  clearPatient(): void;
  togglePrivacy(): void;
  registerPatient(): void;
  addInsurance(): void;
  verifyCoverage(): void;
  recordPredetermination(): void;
  requestPredetermination(): void;
  bookEmergencyVisit(): void;
  showPatientCard(): void;
  updatePersonDetails(): void;
  setProviderOfRecord(): void;
  setTreatmentFollowUpOwner(): void;
  setRecallPlan(): void;
  setPatientReferral(): void;
  setOutreachStop(): void;
  manageCommunication(): void;
  recordFollowUpCall(): void;
  manageForms(): void;
  mergePatient(): void;
  showLedger(): void;
  manageMembership(): void;
  postLedgerCharges(): void;
  takeLedgerPayment(): void;
  setUpLedgerPaymentPlan(): void;
  endLedgerPaymentPlan(): void;
  refundLedger(): void;
  unapplyLedger(): void;
  applyLedgerCredit(): void;
  waiveLedgerFee(): void;
  reverseLedgerRow(): void;
  printStatement(): void;
  printFamilyStatement(): void;
  showDaySheet(): void;
  showMorningHuddle?: () => void;
  showPracticeScorecard?: () => void;
  setAnalyticsGoals?: () => void;
  printDaySheet(): void;
  chooseDaySheetDay(): void;
  showReports(): void;
  showWorklists(): void;
  chooseReportPeriod(): void;
  chooseReportFilter(): void;
  drillReportRow(): void;
  reportBack(): void;
  openReportPatient(): void;
  printReport(): void;
  exportReport(): void;
  depositFunds(): void;
  closeBooks(): void;
  reopenBooks(): void;
  showCloseHistory(): void;
  showMonthClose(): void;
  importRemittance(): void;
  showClaims(): void;
  newClaim(): void;
  attachClaim(): void;
  submitClaim(): void;
  postClaimEob(): void;
  recoupClaim(): void;
  unpostClaim(): void;
  closeClaim(): void;
  refuseClaim(): void;
  discardClaim(): void;
  replaceClaim(): void;
  fixClaim(): void;
  showReviews(): void;
  reviewUse(): void;
  flagUse(): void;
  undoReview(): void;
  showUsers(): void;
  showSessions(): void;
  setUpSecondFactor(): void;
  setFee(): void;
  createDhmoPlan(): void;
  setProviderNetwork(): void;
  setIdleLock(): void;
  setOfficeBilling?: () => void;
  showReferralSources(): void;
  showLabs(): void;
  showReferralProviders(): void;
  setPracticePolicies(): void;
  exportPractice(): void;
  setOnlineBookingRule(): void;
  showApiClients(): void;
  showIntegrations(): void;
  showWorkflows?: () => void;
  showQuickButtons?: () => void;
  showLearn?: () => void;
  showWaitlist(): void;
  showRecordBundle(): void;
  showIntakeRequests(): void;
  showEstimate(): void;
  printEstimate(): void;
  correctAnnualMax(): void;
  giveGoodFaith(): void;
  printGoodFaith(): void;
  openTasks?: () => void;
  newTask?: () => void;
  completeTask?: () => void;
  reassignTask?: () => void;
  snoozeTask?: () => void;
  reopenTask?: () => void;
  cancelTask?: () => void;
  openDailyExceptions?: () => void;
  openExceptionThresholds?: () => void;
};

export function shellRun(actions: ShellActions): Record<string, RunHandler> {
  return {
    show_keybindings: { fn: () => actions.write({ type: 'keys', filter: '' }) },
    sign_out: { fn: actions.signOut },
    clear_patient: { fn: actions.clearPatient },
    toggle_privacy: { fn: actions.togglePrivacy },
    register_patient: { fn: actions.registerPatient },
    add_insurance: { fn: actions.addInsurance },
    verify_coverage: { fn: actions.verifyCoverage },
    record_predetermination: { fn: actions.recordPredetermination },
    request_predetermination: { fn: actions.requestPredetermination },
    emergency_visit: { fn: actions.bookEmergencyVisit },
    show_patient_card: { fn: actions.showPatientCard },
    update_person_details: { fn: actions.updatePersonDetails },
    set_provider_of_record: { fn: actions.setProviderOfRecord },
    set_treatment_follow_up_owner: { fn: actions.setTreatmentFollowUpOwner },
    set_recall_plan: { fn: actions.setRecallPlan },
    set_patient_referral: { fn: actions.setPatientReferral },
    set_outreach_stop: { fn: actions.setOutreachStop },
    manage_communication: { fn: actions.manageCommunication },
    record_follow_up_call: { fn: actions.recordFollowUpCall },
    manage_forms: { fn: actions.manageForms },
    merge_patient: { fn: actions.mergePatient },
    show_ledger: { fn: actions.showLedger },
    manage_membership: { fn: actions.manageMembership },
    ledger_charge: { fn: actions.postLedgerCharges, posts: true },
    ledger_payment: { fn: actions.takeLedgerPayment },
    ledger_payment_plan: { fn: actions.setUpLedgerPaymentPlan },
    ledger_end_payment_plan: { fn: actions.endLedgerPaymentPlan },
    ledger_refund: { fn: actions.refundLedger },
    ledger_unapply: { fn: actions.unapplyLedger },
    ledger_apply_credit: { fn: actions.applyLedgerCredit },
    ledger_waive_fee: { fn: actions.waiveLedgerFee },
    ledger_reverse: { fn: actions.reverseLedgerRow },
    ledger_statement: { fn: actions.printStatement },
    ledger_family_statement: { fn: actions.printFamilyStatement },
    show_day_sheet: { fn: actions.showDaySheet },
    show_morning_huddle: { fn: () => actions.showMorningHuddle?.() },
    show_practice_scorecard: { fn: () => actions.showPracticeScorecard?.() },
    print_day_sheet: { fn: actions.printDaySheet },
    choose_day_sheet_day: { fn: actions.chooseDaySheetDay },
    show_reports: { fn: actions.showReports },
    show_worklists: { fn: actions.showWorklists },
    choose_report_period: { fn: actions.chooseReportPeriod },
    choose_report_filter: { fn: actions.chooseReportFilter },
    drill_report_row: { fn: actions.drillReportRow },
    report_back: { fn: actions.reportBack },
    open_report_patient: { fn: actions.openReportPatient },
    print_report: { fn: actions.printReport },
    report_export: { fn: actions.exportReport },
    deposit_funds: { fn: actions.depositFunds },
    close_books: { fn: actions.closeBooks },
    reopen_books: { fn: actions.reopenBooks },
    show_close_history: { fn: actions.showCloseHistory },
    show_month_close: { fn: actions.showMonthClose },
    import_remittance: { fn: actions.importRemittance },
    show_claims: { fn: actions.showClaims },
    claims_new: { fn: actions.newClaim },
    claims_attach: { fn: actions.attachClaim },
    claims_submit: { fn: actions.submitClaim },
    claims_eob: { fn: actions.postClaimEob },
    claims_recoup: { fn: actions.recoupClaim },
    claims_unpost: { fn: actions.unpostClaim },
    claims_close: { fn: actions.closeClaim },
    claims_refuse: { fn: actions.refuseClaim },
    claims_discard: { fn: actions.discardClaim, posts: true },
    claims_replace: { fn: actions.replaceClaim, posts: true },
    claims_fix: { fn: actions.fixClaim },
    show_break_glass_reviews: { fn: actions.showReviews },
    reviews_review: { fn: actions.reviewUse },
    reviews_flag: { fn: actions.flagUse },
    reviews_undo: { fn: actions.undoReview },
    show_users: { fn: actions.showUsers },
    show_sessions: { fn: actions.showSessions },
    set_up_second_factor: { fn: actions.setUpSecondFactor },
    set_fee: { fn: actions.setFee },
    create_dhmo_plan: { fn: actions.createDhmoPlan },
    set_provider_network: { fn: actions.setProviderNetwork },
    set_idle_lock: { fn: actions.setIdleLock },
    set_office_billing: { fn: () => actions.setOfficeBilling?.() },
    set_analytics_goals: { fn: () => actions.setAnalyticsGoals?.() },
    show_referral_sources: { fn: actions.showReferralSources },
    show_labs: { fn: actions.showLabs },
    show_referral_providers: { fn: actions.showReferralProviders },
    set_practice_policies: { fn: actions.setPracticePolicies },
    export_practice: { fn: actions.exportPractice, posts: true },
    set_online_booking_rule: { fn: actions.setOnlineBookingRule },
    show_api_clients: { fn: actions.showApiClients },
    show_integrations: { fn: actions.showIntegrations },
    show_workflows: { fn: () => actions.showWorkflows?.() },
    show_quick_buttons: { fn: () => actions.showQuickButtons?.() },
    show_learn: { fn: () => actions.showLearn?.() },
    show_waitlist: { fn: actions.showWaitlist },
    show_record_bundle: { fn: actions.showRecordBundle },
    show_intake_requests: { fn: actions.showIntakeRequests },
    show_estimate: { fn: actions.showEstimate },
    print_estimate: { fn: actions.printEstimate },
    correct_annual_max: { fn: actions.correctAnnualMax },
    give_good_faith_estimate: { fn: actions.giveGoodFaith },
    print_good_faith_estimate: { fn: actions.printGoodFaith },
    open_tasks: { fn: () => actions.openTasks?.() },
    new_task: { fn: () => actions.newTask?.() },
    complete_task: { fn: () => actions.completeTask?.() },
    reassign_task: { fn: () => actions.reassignTask?.() },
    snooze_task: { fn: () => actions.snoozeTask?.() },
    reopen_task: { fn: () => actions.reopenTask?.() },
    cancel_task: { fn: () => actions.cancelTask?.() },
    open_daily_exceptions: { fn: () => actions.openDailyExceptions?.() },
    open_exception_thresholds: { fn: () => actions.openExceptionThresholds?.() },
  };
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

export function lintHandlers(): Handlers {
  const noShell = new Proxy({}, { get: () => noop }) as ShellActions;
  const noSchedule = new Proxy({}, { get: () => noop }) as ScheduleActions;
  const noChart = new Proxy({}, { get: () => noop }) as ChartActions;
  return handlersFor(
    { ...shellRun(noShell), ...scheduleRun(noSchedule), ...chartRun(noChart) },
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
  const shellHandlers = shellRun({
    write: writeOverlay,
    signOut: deps.signOut,
    clearPatient: () => deps.setCurrent(null),
    togglePrivacy: deps.togglePrivacy,
    registerPatient: deps.registerPatient,
    addInsurance: deps.addInsurance,
    verifyCoverage: deps.verifyCoverage,
    recordPredetermination: deps.recordPredetermination,
    requestPredetermination: deps.requestPredetermination,
    bookEmergencyVisit: deps.bookEmergencyVisit,
    showPatientCard: deps.showPatientCard,
    updatePersonDetails: deps.updatePersonDetails,
    setProviderOfRecord: deps.setProviderOfRecord,
    setTreatmentFollowUpOwner: deps.setTreatmentFollowUpOwner,
    setRecallPlan: deps.setRecallPlan,
    setPatientReferral: deps.setPatientReferral,
    setOutreachStop: deps.setOutreachStop,
    manageCommunication: deps.manageCommunication,
    recordFollowUpCall: deps.recordFollowUpCall,
    manageForms: deps.manageForms,
    mergePatient: deps.mergePatient,
    showLedger: deps.showLedger,
    manageMembership: deps.manageMembership,
    postLedgerCharges: deps.postLedgerCharges,
    takeLedgerPayment: deps.takeLedgerPayment,
    setUpLedgerPaymentPlan: deps.setUpLedgerPaymentPlan,
    endLedgerPaymentPlan: deps.endLedgerPaymentPlan,
    refundLedger: deps.refundLedger,
    unapplyLedger: deps.unapplyLedger,
    applyLedgerCredit: deps.applyLedgerCredit,
    waiveLedgerFee: deps.waiveLedgerFee,
    reverseLedgerRow: deps.reverseLedgerRow,
    printStatement: deps.printStatement,
    printFamilyStatement: deps.printFamilyStatement,
    showDaySheet: deps.showDaySheet,
    showMorningHuddle: deps.showMorningHuddle,
    showPracticeScorecard: deps.showPracticeScorecard,
    printDaySheet: deps.printDaySheet,
    chooseDaySheetDay: deps.chooseDaySheetDay,
    showReports: deps.showReports,
    showWorklists: deps.showWorklists,
    chooseReportPeriod: deps.chooseReportPeriod,
    chooseReportFilter: deps.chooseReportFilter,
    drillReportRow: deps.drillReportRow,
    reportBack: deps.reportBack,
    openReportPatient: deps.openReportPatient,
    printReport: deps.printReport,
    exportReport: deps.exportReport,
    depositFunds: deps.depositFunds,
    closeBooks: deps.closeBooks,
    reopenBooks: deps.reopenBooks,
    showCloseHistory: deps.showCloseHistory,
    showMonthClose: deps.showMonthClose,
    importRemittance: deps.importRemittance,
    showClaims: deps.showClaims,
    newClaim: deps.newClaim,
    attachClaim: deps.attachClaim,
    submitClaim: deps.submitClaim,
    postClaimEob: deps.postClaimEob,
    recoupClaim: deps.recoupClaim,
    unpostClaim: deps.unpostClaim,
    closeClaim: deps.closeClaim,
    refuseClaim: deps.refuseClaim,
    discardClaim: deps.discardClaim,
    replaceClaim: deps.replaceClaim,
    fixClaim: deps.fixClaim,
    showReviews: deps.showReviews,
    reviewUse: deps.reviewUse,
    flagUse: deps.flagUse,
    undoReview: deps.undoReview,
    showUsers: deps.showUsers,
    showSessions: deps.showSessions,
    setUpSecondFactor: deps.setUpSecondFactor,
    setFee: deps.setFee,
    createDhmoPlan: deps.createDhmoPlan,
    setProviderNetwork: deps.setProviderNetwork,
    setIdleLock: deps.setIdleLock,
    setOfficeBilling: deps.setOfficeBilling,
    setAnalyticsGoals: deps.setAnalyticsGoals,
    showReferralSources: deps.showReferralSources,
    showLabs: deps.showLabs,
    showReferralProviders: deps.showReferralProviders,
    setPracticePolicies: deps.setPracticePolicies,
    exportPractice: deps.exportPractice,
    setOnlineBookingRule: deps.setOnlineBookingRule,
    showApiClients: deps.showApiClients,
    showIntegrations: deps.showIntegrations,
    showWorkflows: deps.showWorkflows,
    showQuickButtons: deps.showQuickButtons,
    showLearn: deps.showLearn,
    showWaitlist: deps.showWaitlist,
    showRecordBundle: deps.showRecordBundle,
    showIntakeRequests: deps.showIntakeRequests,
    showEstimate: deps.showEstimate,
    printEstimate: deps.printEstimate,
    correctAnnualMax: deps.correctAnnualMax,
    giveGoodFaith: deps.giveGoodFaith,
    printGoodFaith: deps.printGoodFaith,
    openTasks: deps.openTasks,
    newTask: deps.newTask,
    completeTask: deps.completeTask,
    reassignTask: deps.reassignTask,
    snoozeTask: deps.snoozeTask,
    reopenTask: deps.reopenTask,
    cancelTask: deps.cancelTask,
    openDailyExceptions: deps.openDailyExceptions,
    openExceptionThresholds: deps.openExceptionThresholds,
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
