<script lang="ts">
  import { flushSync, tick, untrack, type Snippet } from 'svelte';
  import CommandBar from './lib/CommandBar.svelte';
  import {
    ApiError,
    REQUEST_FAILED,
    addCoverage,
    scanInsuranceCard,
    unfiledCardFiles,
    suggestCoverageOrder,
    bookAppointment,
    bookingProviders,
    listAppointmentTypes,
    readDayBook,
    chartDocuments,
    chartEntries,
    chartPlannedItems,
    chartSummary,
    closeClaim,
    denyClaim,
    discardClaim,
    replaceClaim,
    attachClaimDocuments,
    createClaim,
    createPerson,
    getChartEstimate,
    getGoodFaithEstimate,
    giveGoodFaithEstimate,
    listFeeSchedules,
    listInsurancePlans,
    listOffices,
    listProcedureCodes,
    listProviderPlanNetworks,
    acceptWaitlistOffer,
    createApiClient,
    listApiClients,
    readTlsStatus,
    listIntegrations,
    readDiagnosticsSnapshot,
    readOutboundMessagingPause,
    setOutboundMessagingPause,
    pauseIntegration,
    rerunIntegration,
    resumeIntegration,
    revokeApiClient,
    acknowledgeWorkflowAlert,
    activateWorkflowRule,
    createWorkflowRuleDraft,
    exportRulePack,
    importRulePack,
    listWorkflowAlerts,
    listWorkflowApprovals,
    listWorkflowRuleVersions,
    listWorkflowRules,
    listWorkflowRuns,
    pauseWorkflowRule,
    previewRulePackImport,
    previewWorkflowRule,
    resolveWorkflowApproval,
    resumeWorkflowRule,
    rollbackWorkflowRule,
    setGlobalAutomationPause,
    addWaitlistEntry,
    declineWaitlistOffer,
    readMenuOverlay,
    readPracticePolicies,
    readPerioVersions,
    readWaitlist,
    readRecordBundle,
    removeWaitlistEntry,
    setPracticePolicies,
    waiveLateCancelFee,
    readOnlineBookingRules,
    setOnlineBookingRule,
    readWebIntakeRequests,
    readWebIntakeRequestOpenings,
    acceptWebIntakeRequest,
    declineWebIntakeRequest,
    lockSession,
    postCharges,
    postEob,
    postRecoupment,
    unpostPayment,
    readBreakglassReviews,
    readAttachableDocuments,
    readClaims,
    readPermissions,
    reviewBreakglass,
    runChartCommand,
    closePeriod,
    reopenPeriod,
    postDeposit,
    importRemittance,
    readDaySheet,
    readMorningHuddle,
    readPracticeScorecardTrends,
    readAnalyticsGoals,
    setAnalyticsGoals,
    exportPractice,
    createSavedWorklist,
    executeWorklistBatch,
    exportReportCsv,
    exportSavedWorklistCsv,
    listSavedWorklists,
    previewWorklistBatch,
    retireSavedWorklist,
    runSavedWorklist,
    readReport,
    readReportIndex,
    readFamilyStatement,
    readLedger,
    readMembership,
    enrolMembership,
    readSession,
    refundReceipt,
    reverseEntry,
    setUpPaymentPlan,
    endPaymentPlan,
    unapplyAllocation,
    applyCredit,
    readPatient,
    readPatientForms,
    readPatientReliability,
    unfiledFormFiles,
    fileSignedForm,
    recordHipaaRefusal,
    listOfficeProviders,
    readRegistration,
    recordPredetermination,
    recordRecallContact,
    correctAccumulator,
    recordVerification,
    requestPredetermination,
    registerPatient,
    listReferralSources,
    listReferralProviders,
    listLabs,
    setLab,
    setReferralProvider,
    setCommunicationPreference,
    setMarketingConsent,
    setOutreachStop,
    setPatientReferral,
    setReferralSource,
    rejectClaim,
    searchPeople,
    searchPersons,
    createDhmoPlan,
    setFeeScheduleAmount,
    setIdleLockMinutes,
    readOfficeBillingConfig,
    setOfficeBillingConfig,
    setPersonDetails,
    setProviderOfRecord,
    setProviderPlanNetwork,
    setTreatmentFollowUpOwner,
    listStaff,
    listPatientTasks,
    listReportProcedureCodes,
    setRecallPlan,
    signOut,
    submitClaim,
    takePayment,
    undoBreakglassReview,
    clearUserSecondFactor,
    deactivateUser,
    endSession,
    enrollSecondFactor,
    listActiveSessions,
    listUsers,
    reactivateUser,
    startSecondFactor,
    undoDeactivation,
  } from './lib/api/api';
  import Chart from './lib/chart/Chart.svelte';
  import DayBook, { type SchedulePlace } from './lib/DayBook.svelte';
  import { MenuCancel, attachMenu } from './lib/menu/controller';
  import {
    adoptPatient,
    chipLabel,
    parseRoute,
    patientFromRead,
    readIsWanted,
    serializeRoute,
    unreadablePatient,
    wantedAfterSet,
    type ScheduleIntent,
  } from './lib/menu/currentPatient';
  import { menuEcho } from './lib/menu/echo';
  import { blocksLeader, fieldKind, hasNativeAction } from './lib/menu/fields';
  import KeyHints from './lib/menu/KeyHints.svelte';
  import KeyList from './lib/menu/KeyList.svelte';
  import Menu from './lib/menu/Menu.svelte';
  import { buildViewKeyHints, isKeyHintsChord, type KeyHintItem } from './lib/menu/keyHints';
  import { onApplePlatform } from './lib/undoKey';
  import {
    enterHasRow,
    groupKeybindings,
    menuKeyForEvent,
    menuScreen,
    mergePracticeOverlay,
    providerRows,
    rows as menuRowsOf,
    supplyProviderRows,
  } from './lib/menu/model';
  import type { CurrentPatient, Overlay, Provider, Row, SelectOption } from './lib/menu/model';
  import { createPeopleSearch } from './lib/menu/people';
  import {
    createKeystrokeSearch,
    providerFailed,
    planProviderFetch,
    providerFailureRows,
    providerOpenKey,
  } from './lib/menu/provider';
  import { registry as baseRegistry, scheduleHotkeys } from './lib/menu/registry';
  import { confirming, createMenuShell, HELD_KEY_CAP, lintHandlers, type MenuContribution } from './lib/menu/shell';
  import { provideShellState, type DirectPermission } from './lib/shellState';
  import { newIdempotencyKey } from './lib/idempotency';
  import { CoverageRefused, coverageOffice, runCoverage } from './lib/menu/coverage';
  import { CardScanRefused, runScanInsuranceCard } from './lib/menu/cardScan';
  import { MembershipRefused, runMembership } from './lib/menu/membership';
  import { VerificationRefused, runVerifyCoverage } from './lib/menu/verification';
  import { confirm } from './lib/menu/notes';
  import { PersonRefused, runFollowUpOwner, runProviderOfRecord, runUpdateDetails } from './lib/menu/personDetails';
  import { runCommunication } from './lib/menu/communication';
  import { runOutreach } from './lib/menu/outreach';
  import { FormsRefused, runManageForms } from './lib/menu/forms';
  import { runFollowUpCall } from './lib/menu/recallOutcome';
  import { RecallPlanRefused, runRecallPlan } from './lib/menu/recallPlan';
  import { PredeterminationRefused, runPredetermination } from './lib/menu/predetermination';
  import { PredeterminationRequestRefused, runRequestPredetermination } from './lib/menu/predeterminationRequest';
  import { BookingRefused } from './lib/menu/booking';
  import { emergencyTypesOf, runEmergencyVisit } from './lib/menu/emergency';
  import { RegistrationRefused, registrationOffice, runRegister } from './lib/menu/register';
  import { ReferralRefused, runPatientReferral, runReferralSources } from './lib/menu/referralSource';
  import { SetupLabsRefused, runLabs } from './lib/menu/labs';
  import { ReferralFlowRefused, runSetupReferralProviders } from './lib/menu/referrals';
  import BreakglassReviewsCard from './lib/BreakglassReviewsCard.svelte';
  import ClaimsCard from './lib/ClaimsCard.svelte';
  import {
    NOTHING_TO_REVIEW,
    NOTHING_TO_UNDO,
    NO_REVIEWS,
    PROMPT_FLAG_NOTE,
    REVIEWS_NOT_REFRESHED,
    ReviewsRefused,
    foldHeldChanges,
    afterReviewPost,
    afterReviewRefused,
    lateReviewAnswer,
    lateUndoAnswer,
    afterUndoPost,
    afterUndoRefused,
    highlightedReview,
    refreshedReviews,
    reviewCardKey,
    reviewFailureText,
    reviewRows,
    reviewsOffice,
    stepReviewHighlight,
  } from './lib/menu/breakglass';
  import type { ReviewChange, ReviewCounts, ReviewsState } from './lib/menu/breakglass';
  import DaySheetCard from './lib/DaySheetCard.svelte';
  import HuddleCard from './lib/HuddleCard.svelte';
  import PracticeGoalsView from './lib/PracticeGoalsView.svelte';
  import ExportCard from './lib/ExportCard.svelte';
  import EstimateCard from './lib/EstimateCard.svelte';
  import GoodFaithEstimateCard from './lib/GoodFaithEstimateCard.svelte';
  import ReportCard, { type SaveWorklistDraft } from './lib/ReportCard.svelte';
  import WorklistBatchDrawer from './lib/WorklistBatchDrawer.svelte';
  import {
    closedBatchDrawer,
    transition as stepBatchDrawer,
    type BatchDrawerEvent,
    type BatchDrawerState,
  } from './lib/worklistBatchState';
  import { noChartText } from './lib/chart/noChart';
  import { PROMPT_GIVE_GOOD_FAITH, confirmSentence, gaveToast, keyRefusal, type GoodFaithView } from './lib/menu/goodFaith';
  import {
    EstimateRefused,
    PROMPT_PRINT_ESTIMATE,
    UNCONFIRMED_PRINT_CONFIRM,
    hasUnconfirmedCoverage,
    runCorrectAnnualMax,
    type EstimateView,
  } from './lib/menu/estimate';
  import {
    CLAIM_CLOSED,
    CLAIM_DENIED,
    CLAIM_DISCARDED,
    CLAIM_REPLACED,
    CLAIM_REJECTED,
    CLAIM_ATTACHED,
    CLAIM_CREATED,
    CARD_NOT_REFRESHED,
    CARD_REREAD,
    CARD_STILL_UNREAD,
    CLAIM_SUBMITTED,
    ClaimsRefused,
    SELECT_A_CLAIM_FIRST,
    cardKey,
    claimActionsOf,
    claimFixable,
    claimFixed,
    claimRecoupable,
    claimsOffice,
    eobPosted,
    highlightedClaim,
    paymentUnposted,
    recoupmentPosted,
    runAttach,
    runClose,
    runEob,
    runFix,
    runNewClaim,
    runRecoup,
    runRefuse,
    runSubmit,
    runUnpost,
    stepHighlight,
  } from './lib/menu/claims';
  import LedgerCard from './lib/LedgerCard.svelte';
  import { isLeaving, startLeaving } from './lib/leaving';
  import { clearAllDrafts, clearDraftsExceptUser } from './lib/draftRecovery';
  import { closedCard, type Card, type CardEvent } from './lib/cardRequest';
  import { advance, beginPost, canPost, isLive, isPosting, openCardOf, release } from './lib/cardUse';
  import { closeOtherCardsFrom, type CardName } from './lib/cards';
  import { keyOwner } from './lib/keyOwner';
  import { createPatientMergeController, type PatientMergeView } from './lib/patientMergeController';
  import { createTasksController } from './lib/tasksController';
  import { createExceptionsController } from './lib/exceptionsController';
  import DailyExceptionsCard from './lib/DailyExceptionsCard.svelte';
  import {
    allowedActions as exceptionsCardActions,
    closedExceptionsCard,
    selectedItemOf as selectedExceptionOf,
    transition as stepExceptionsCard,
    type ExceptionsCardEvent,
    type ExceptionsCardState,
  } from './lib/exceptionsCardState';
  import type { ExceptionsBadgeCounts } from './lib/menu/exceptions';
  import { DaySheetRefused, daySheetOffice } from './lib/menu/daySheet';
  import { CLOSE_HISTORY_ENTRY, MONTH_CLOSE_ENTRY, NOTHING_TO_OPEN, NO_PATIENT_ON_ROW, WORKLIST_GROUP, dispositionFilename, downloadCsv, drillRequest, exportFilename, exportToast, filtersFromReportRequest, highlightedReportRow, keepHighlight, openingRequest, pickFilter, pickPeriod, pickReport, reportFilterable, reportParams, reportRowActions, stepReportHighlight } from './lib/menu/reports';
  import type { ReportRequest, ReportView } from './lib/menu/reports';
  import { DayEndRefused, booksClosed, booksReopened, depositPosted, runClosePeriod, runDeposit, runReopen } from './lib/menu/dayEnd';
  import { runImportRemittance } from './lib/menu/remittance';
  import { FeesStopped, feeOffice, runCreateDhmoPlan, runSetFee, runSetProviderNetwork } from './lib/menu/fees';
  import { WaitlistPolicyStopped, runAddWaitlistEntry, runSetPracticePolicies, runWaiveLateCancelFee } from './lib/menu/waitlistPolicy';
  import WaitlistCard from './lib/WaitlistCard.svelte';
  import RecordBundleCard from './lib/RecordBundleCard.svelte';
  import { OnlineIntakeStopped, runAcceptWebIntakeRequest, runSetOnlineBookingRule } from './lib/menu/onlineIntake';
  import IntakeRequestsCard from './lib/IntakeRequestsCard.svelte';
  import ApiClientsCard from './lib/ApiClientsCard.svelte';
  import IntegrationsCard from './lib/IntegrationsCard.svelte';
  import WorkflowsCard from './lib/WorkflowsCard.svelte';
  import type { RulePackJson, WorkflowPreviewPayload, WorkflowRuleSpec } from './lib/menu/workflows';
  import LearnCard from './lib/LearnCard.svelte';
  import QuickButtonsSettingsCard from './lib/QuickButtonsSettingsCard.svelte';
  import QuickButtonsBar from './lib/chart/QuickButtonsBar.svelte';
  import {
    loadQuickButtons,
    subscribeQuickButtons,
    type QuickButton,
    type QuickButtonArea,
  } from './lib/chart/quickButtons';
  import { chartRoleProfile } from './lib/chart/railOrder';
  import PerioHistoryCard from './lib/PerioHistoryCard.svelte';
  import { runCreateAiAssistantClient, runCreateApiClient } from './lib/menu/integrations';
  import { IdleLockStopped, idleLockToast, runSetIdleLock } from './lib/menu/idleLock';
  import { OfficeBillingStopped, officeBillingToast, runSetOfficeBilling } from './lib/menu/officeBilling';
  import { AnalyticsGoalsStopped, analyticsGoalsToast, runSetAnalyticsGoals } from './lib/menu/analytics';
  import { UsersStopped, runUsers } from './lib/menu/users';
  import { runSecondFactor } from './lib/menu/secondFactor';
  import { SessionsStopped, runSessions, sessionTimeZone } from './lib/menu/sessions';
  import type { CloseFollowUp, CloseRead } from './lib/menu/dayEnd';
  import { LedgerRefused, NOT_REVERSIBLE, NO_CREDIT_TO_APPLY, NO_LATE_FEE_TO_WAIVE, chargeIds, chargesPosted, creditApplied, formatCents, ledgerOffice, paymentPlanActionsOf, paymentPlanEnded, paymentPlanSetUp, paymentTaken, refundPosted, reversalPosted, reversibleRow, rowActionsOf, rowHighlight, runApplyCredit, runEndPaymentPlan, runPayment, runRefund, runReverse, runSetUpPaymentPlan, runUnapply, stepRowHighlight, unapplied } from './lib/menu/ledger';
  import PatientCard from './lib/PatientCard.svelte';
  import PatientMergeCard from './lib/PatientMergeCard.svelte';
  import TasksCard from './lib/TasksCard.svelte';
  import {
    allowedActions as taskCardActions,
    closedTasksCard,
    selectedTaskOf,
    TASK_TABS,
    transition as stepTasksCard,
    type TasksCardEvent,
    type TasksCardState,
  } from './lib/tasksCardState';
  import { TaskFlowStopped } from './lib/menu/tasks';
  import { failureText } from './lib/failureText';
  import { needsPermission } from './lib/labels';
  import type { ApiClientPayload, AppointmentPayload, BatchActionSpecPayload, BreakglassReviewPayload, CreatedApiClientPayload, DaySheetPayload, FamilyStatementPayload, GlobalAutomationStatusPayload, IntegrationPayload, LedgerPayload, ModeKind, MorningHuddlePayload, OfficePayload, OutboundMessagingStatusPayload, PatientClaimsPayload, PatientFormsPayload, PatientReliabilityPayload, PerioExamVersionsPayload, PracticeExportPayload, PracticeScorecardTrendsPayload, RecordBundlePayload, ReportIndexEntryPayload, RegistrationPayload, RulePackImportPreviewPayload, RulePackImportResultPayload, SavedWorklistPayload, SessionPayload, SetAnalyticsGoalsRequest, StaffTaskPayload, TakePaymentRequest, TlsStatusPayload, WaitlistBoardPayload, WaitlistEntryPayload, WaitlistOfferPayload, WebIntakeRequestPayload, WorkflowAlertPayload, WorkflowApprovalPayload, WorkflowRulePayload, WorkflowRuleVersionPayload, WorkflowRunPayload, WorklistBatchTargetPayload } from './lib/api/types';
  import { watchIdle, type IdleWatcher } from './lib/idle';
  import LockScreen from './lib/LockScreen.svelte';
  import { clockSkewNotice, displayName, onServerNoted, serverNow, shiftDate, todayIn } from './lib/time';
  import SignIn from './lib/SignIn.svelte';

  type Screen = 'checking' | 'sign-in' | 'day-book' | 'chart' | 'goals';

  let screen = $state<Screen>('checking');
  let commandContent = $state<Snippet | null>(null);

  function setCommandContent(content: Snippet | null): void {
    commandContent = content;
  }

  let contribution = $state.raw<MenuContribution | null>(null);
  type HeldKey = Pick<KeyboardEventInit, 'key' | 'code' | 'shiftKey' | 'ctrlKey' | 'metaKey'>;
  let heldForLoad = $state.raw<HeldKey[]>([]);
  let overlay = $state<Overlay>({ type: 'closed' });
  let altHeld = $state(false);
  let providerCache = new Map<string, readonly Row[]>();
  let providerGeneration = 0;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  let heldFindEnter = false;
  let keystrokeTarget: { menuId: string; name: string; privacy: boolean } | null = null;

  let screenRoot = $state<HTMLDivElement | null>(null);
  let recallFirst = $state(false);

  let current = $state<CurrentPatient | null>(null);
  let privacyOn = $state(false);
  let officeId = $state<string | null>(null);
  let knownOffices = $state<OfficePayload[]>([]);
  let intent = $state<ScheduleIntent | null>(null);
  let chartId = $state<string | null>(null);
  let ledgerCard = $state.raw<Card<LedgerView>>(closedCard());
  const ledgerView = $derived(ledgerCard.view);
  let daySheetCard = $state.raw<Card<DaySheetView>>(closedCard());
  const daySheetView = $derived(daySheetCard.view);
  let huddleCard = $state.raw<Card<HuddleView>>(closedCard());
  const huddleView = $derived(huddleCard.view);
  let goalsTrends = $state.raw<PracticeScorecardTrendsPayload | null>(null);
  let goalsLoading = $state(false);
  let goalsError = $state<string | null>(null);
  let goalsPeriod = $state('last_6_months');
  let goalsOfficeId = $state<string | null>(null);
  let goalsRequestToken = 0;
  let reportCard = $state.raw<Card<ReportView>>(closedCard());
  const reportView = $derived(reportCard.view);
  let estimateCard = $state.raw<Card<EstimateView>>(closedCard());
  const estimateView = $derived(estimateCard.view);
  let goodFaithCard = $state.raw<Card<GoodFaithView>>(closedCard());
  const goodFaithView = $derived(goodFaithCard.view);
  let dayEndBusy = false;
  let claimsCard = $state.raw<Card<ClaimsView>>(closedCard());
  const claimsView = $derived(claimsCard.view);

  let reviewsCard = $state.raw<Card<ReviewsView>>(closedCard());
  const reviewsView = $derived(reviewsCard.view);
  let reviewCountsGeneration = 0;
  let lateReviewChanges: ReviewChange[] = [];
  let reviewCounts = $state<ReviewCounts>(NO_REVIEWS);

  type ReviewsView = ReviewsState & { timeZone: string };

  type ClaimsView = { patient: CurrentPatient; claims: PatientClaimsPayload; highlightedId: string | null; officeId: string; today: string };

  type DaySheetView = { sheet: DaySheetPayload; officeName: string; timeZone: string };
  type HuddleView = { huddle: MorningHuddlePayload; timeZone: string };

  type LedgerView = { patient: CurrentPatient; ledger: LedgerPayload; familyStatement: FamilyStatementPayload | null; officeName: string; timeZone: string; today: string; receipt: boolean; highlightedKey: string | null };

  let closedStatementThrough = $state<{ patientId: string; through: string } | null>(null);

  const MENU_HASH_PREFIX = '#menu=';

  function writeRoute(push: boolean): void {
    if (screen !== 'day-book' && screen !== 'chart' && screen !== 'goals') return;
    if (window.location.hash.startsWith(MENU_HASH_PREFIX)) return;
    const patient = current;
    const opened = screen === 'chart' ? chartId : null;
    const patientId = patient !== null && (opened === null || patient.chartId === opened) ? patient.patientId : null;
    const next = serializeRoute({
      chartId: opened,
      patientId,
      view: screen === 'goals' ? 'goals' : null,
    });
    if (window.location.hash === next) return;
    const url = `${window.location.pathname}${window.location.search}${next}`;
    if (push) history.pushState(null, '', url);
    else history.replaceState(null, '', url);
  }

  let wantedRead: string | null = null;

  function setCurrent(next: CurrentPatient | null): void {
    if (next?.patientId !== closedStatementThrough?.patientId) closedStatementThrough = null;
    wantedRead = wantedAfterSet(wantedRead, next);
    current = next;
    writeRoute(false);
  }

  function adopt(next: CurrentPatient): void {
    untrack(() => setCurrent(adoptPatient(current, next)));
  }

  function signedOut(): void {
    clearAllDrafts();
    if (!window.location.hash.startsWith(MENU_HASH_PREFIX)) {
      history.replaceState(null, '', `${window.location.pathname}${window.location.search}`);
    }
    startLeaving();
    window.location.reload();
  }

  function handleScreenSignedOut(): void {
    if (locked) return;
    signedOut();
  }

  function handle401(error: ApiError): void {
    if (error.code === 'session_locked') lockForIdle();
    else if (!locked) signedOut();
  }

  let sessionHeldAnywhere = $state<readonly string[]>([]);
  let sessionUserId = $state('');
  let sessionUserName = $state('');
  let quickButtonsSettingsArea = $state<QuickButtonArea | null>(null);
  let learnOpen = $state(false);
  let quickButtonsStamp = $state(0);
  let scheduleButtons = $state<QuickButton[]>([]);
  const activeKeyListQuickButtons = $derived.by(() => {
    quickButtonsStamp;
    return loadQuickButtons(
      sessionUserId,
      screen === 'chart' ? 'chart' : 'schedule',
      chartRoleProfile(sessionHeldAnywhere),
    );
  });
  let scheduleBackslashArmed = $state(false);
  let scheduleBackslashTimer = 0;

  function openQuickButtonsSettings(area?: QuickButtonArea): void {
    quickButtonsSettingsArea = area ?? (screen === 'chart' ? 'chart' : 'schedule');
  }

  function disarmScheduleBackslash(): void {
    scheduleBackslashArmed = false;
    window.clearTimeout(scheduleBackslashTimer);
    scheduleBackslashTimer = 0;
  }

  function armScheduleBackslash(): void {
    scheduleBackslashArmed = true;
    window.clearTimeout(scheduleBackslashTimer);
    scheduleBackslashTimer = window.setTimeout(() => {
      scheduleBackslashArmed = false;
      scheduleBackslashTimer = 0;
    }, 3000);
  }

  function runScheduleQuickButton(button: QuickButton): void {
    disarmScheduleBackslash();
    shell.summon(button.snippet);
  }

  $effect(() => {
    const uid = sessionUserId;
    const role = chartRoleProfile(sessionHeldAnywhere);
    const refresh = () => {
      quickButtonsStamp = untrack(() => quickButtonsStamp) + 1;
      scheduleButtons = loadQuickButtons(uid, 'schedule', role);
    };
    refresh();
    return subscribeQuickButtons(refresh);
  });
  let sessionMode = $state<ModeKind | null>(null);
  let idleLockMinutes = $state(10);
  let locked = $state(false);
  let idleWatcher: IdleWatcher | null = null;
  let returnFocus: HTMLElement | null = null;

  function lockForIdle(): void {
    if (locked || !signedIn) return;
    returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    idleWatcher?.pause();
    locked = true;
    void lockSession().catch((error) => {
      if (error instanceof ApiError && error.status === 401 && error.code === 'unauthenticated') {
        signedOut();
      }
    });
  }

  function sameStrings(left: readonly string[], right: readonly string[]): boolean {
    return left.length === right.length && left.every((item, index) => item === right[index]);
  }

  async function unlockWith(session: SessionPayload): Promise<void> {
    clearDraftsExceptUser(session.user_id);
    sessionUserId = session.user_id;
    sessionUserName = session.user_name;
    if (!sameStrings(sessionHeldAnywhere, session.held_anywhere)) {
      sessionHeldAnywhere = session.held_anywhere;
    }
    idleLockMinutes = session.idle_lock_minutes;
    locked = false;
    idleWatcher?.setMinutes(idleLockMinutes);
    idleWatcher?.resume();
    await tick();
    const target = returnFocus;
    returnFocus = null;
    if (target !== null && target.isConnected) target.focus();
    else restoreFocus();
  }

  function overlayHasInputText(): boolean {
    if (overlay.type !== 'menu') return false;
    const top = overlay.stack[overlay.stack.length - 1];
    return top !== undefined && top.step === 'input' && top.filter.trim() !== '';
  }

  function currentUnsavedWork(): string[] {
    return chartScreen?.unsavedWork(overlayHasInputText()) ?? [];
  }

  function holds(directPermission: DirectPermission): boolean {
    return sessionHeldAnywhere.includes(directPermission);
  }

  async function readCurrent(patientId: string, chartHint: string | null): Promise<void> {
    wantedRead = patientId;
    if (!holds('patient.view')) {
      adopt(unreadablePatient(patientId, chartHint));
      return;
    }
    try {
      const read = await readPatient(patientId);
      if (readIsWanted(wantedRead, patientId)) {
        adopt(patientFromRead(read));
        if (read.merged_into_patient_id !== null) void openPatientCard();
      }
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        handle401(error);
        return;
      }
      if (!readIsWanted(wantedRead, patientId)) return;
      if (error instanceof ApiError && error.status === 403) adopt(unreadablePatient(patientId, chartHint));
      else untrack(() => writeRoute(false));
    }
  }

  provideShellState({
    officeId: () => officeId,
    setOfficeId: (id) => {
      officeId = id;
    },
    privacy: () => privacyOn,
    togglePrivacy: () => {
      privacyOn = !privacyOn;
    },
    current: () => current,
    adopt,
    holds,
    locked: () => locked,
  });

  async function leave(): Promise<void> {
    await signOut();
    signedOut();
  }

  let rawMenuOverlay = $state<unknown>(null);
  const overlayLintHandlers = lintHandlers();
  const mergedMenu = $derived(
    mergePracticeOverlay(baseRegistry, rawMenuOverlay, overlayLintHandlers, scheduleHotkeys),
  );
  const activeRegistry = $derived(mergedMenu.registry);

  const shell = createMenuShell({
    read: () => untrack(() => overlay),
    write: (next) => {
      const prev = untrack(() => overlay);
      if (prev.type !== 'menu' && next.type === 'menu') {
        try {
          flushSync(() => {
            overlay = next;
          });
        } catch {
          overlay = next;
        }
        if (typeof document !== 'undefined') {
          document.querySelector<HTMLInputElement>('[data-testid="menu-filter"]')?.focus();
        }
        return;
      }
      if (prev.type === 'closed' && next.type === 'closed') return;
      overlay = next;
    },
    onAltChange: (held) => {
      altHeld = held;
    },
    registry: () => activeRegistry,
    contribution: () => contribution,
    people: createPeopleSearch(searchPeople),
    current: () => current,
    setCurrent,
    officeId: () => officeId,
    privacy: () => privacyOn,
    emergencyTypes: () => emergencyTypeCount,
    ledgerOpen: () => ledgerView !== null,
    ledgerRowActions: () => rowActionsOf(highlightedLedgerRow()),
    ledgerPlanActions: () => paymentPlanActionsOf(ledgerView?.ledger ?? null),
    ledgerApplicableCredit: () => ledgerView?.ledger.applicable_credit_cents ?? null,
    daySheetOpen: () => daySheetView !== null,
    reportOpen: () => reportView !== null,
    reportRowActions: () => reportRowActions(reportView),
    reportDrilled: () => reportView?.parent != null,
    reportFilterable: () => reportFilterable(reportView),
    claimsOpen: () => claimsView !== null,
    claimActions: () => claimActionsOf(shownClaim()),
    claimFixable: () => claimFixable(shownClaim()),
    claimRecoupable: () => claimRecoupable(shownClaim()),
    reviewsOpen: () => reviewsView !== null,
    reviewActions: () => highlightedUse()?.allowed_actions ?? [],
    reviewUndoable: () => (reviewsView?.reviewedHere.length ?? 0) > 0,
    reviewCounts: () => reviewCounts,
    estimateOpen: () => estimateView !== null,
    goodFaithOpen: () => goodFaithView !== null,
    goodFaithActions: () => goodFaithView?.read.allowed_actions ?? [],
    goodFaithGiven: () => goodFaithView?.read.latest != null,
    tasksOpen: () => tasksState.phase !== 'closed',
    taskActions: () => selectedTaskOf(tasksState)?.allowed_actions ?? [],
    actions: {
      sign_out: () => void leave(),
      toggle_privacy: () => {
        privacyOn = !privacyOn;
      },
      register_patient: () => void startRegistration(),
      add_insurance: () => void startInsurance(),
      verify_coverage: () => void startVerifyCoverage(),
      record_predetermination: () => void startPredetermination(),
      request_predetermination: () => void startPredeterminationRequest(),
      emergency_visit: () => void startEmergencyVisit(),
      show_patient_card: () => void openPatientCard(),
      update_person_details: () => void startPersonDetails(),
      set_provider_of_record: () => void startProviderOfRecord(),
      set_treatment_follow_up_owner: () => void startFollowUpOwner(),
      set_recall_plan: () => void startRecallPlan(),
      set_patient_referral: () => void startPatientReferral(),
      set_outreach_stop: () => void startOutreach(),
      manage_communication: () => void startCommunication(),
      record_follow_up_call: () => void startFollowUpCall(),
      manage_forms: () => void startManageForms(),
      merge_patient: () => void startPatientMerge(),
      show_ledger: () => void openLedger(),
      manage_membership: () => void startMembership(),
      ledger_charge: () => void postLedgerCharges(),
      ledger_payment: () => void takeLedgerPayment(),
      ledger_payment_plan: () => void setUpLedgerPaymentPlan(),
      ledger_end_payment_plan: () => void endLedgerPaymentPlan(),
      ledger_refund: () => void refundLedger(),
      ledger_unapply: () => void unapplyLedger(),
      ledger_apply_credit: () => void applyLedgerCredit(),
      ledger_waive_fee: () => void waiveLedgerFee(),
      ledger_reverse: () => void reverseLedgerRow(),
      ledger_statement: () => void printLedgerStatement(),
      ledger_family_statement: () => void printFamilyStatement(),
      show_day_sheet: () => void loadDaySheet(),
      show_morning_huddle: () => void loadMorningHuddle(),
      show_practice_scorecard: () => void enterGoals(),
      set_analytics_goals: () => void startSetAnalyticsGoals(),
      print_day_sheet: () => window.print(),
      choose_day_sheet_day: () => void chooseDaySheetDay(),
      show_reports: () => void startReports(),
      show_worklists: () => void startReports(WORKLIST_GROUP),
      choose_report_period: () => void chooseReportPeriod(),
      choose_report_filter: () => void chooseReportFilter(),
      drill_report_row: () => void drillReportRow(),
      report_back: () => leaveReportDrill(),
      open_report_patient: () => void openReportPatient(),
      print_report: () => window.print(),
      report_export: () => void exportCurrentReport(),
      deposit_funds: () => void depositFunds(),
      close_books: () => void closeBooks(),
      reopen_books: () => void reopenBooks(),
      show_close_history: () => void loadReport({ name: CLOSE_HISTORY_ENTRY.name }, null, CLOSE_HISTORY_ENTRY),
      show_month_close: () => void loadReport({ name: MONTH_CLOSE_ENTRY.name }, null, MONTH_CLOSE_ENTRY),
      import_remittance: () => void startImportRemittance(),
      show_claims: () => void openClaims(),
      claims_new: () => void startNewClaim(),
      claims_attach: () => void startAttach(),
      claims_submit: () => void startSubmit(),
      claims_eob: () => void startEob(),
      claims_recoup: () => void startRecoup(),
      claims_unpost: () => void startUnpost(),
      claims_close: () => void startClose(),
      claims_refuse: () => void startRefuse(),
      claims_discard: () => void startDiscard(),
      claims_replace: () => void startReplace(),
      claims_fix: () => void startFix(),
      show_break_glass_reviews: () => void openReviews(),
      reviews_review: () => void reviewHighlighted(),
      reviews_flag: () => void flagHighlighted(),
      reviews_undo: () => void undoLastReview(),
      show_users: () => void showUsers(),
      show_sessions: () => void showSessions(),
      set_up_second_factor: () => void startSecondFactorSetup(),
      set_fee: () => void startSetFee(),
      create_dhmo_plan: () => void startCreateDhmoPlan(),
      set_provider_network: () => void startSetProviderNetwork(),
      set_idle_lock: () => void startSetIdleLock(),
      set_office_billing: () => void startSetOfficeBilling(),
      show_referral_sources: () => void startReferralSources(),
      show_labs: () => void startLabs(),
      show_referral_providers: () => void startReferralProviders(),
      set_practice_policies: () => void startSetPracticePolicies(),
      export_practice: () => void startPracticeExport(),
      set_online_booking_rule: () => void startSetOnlineBookingRule(),
      show_api_clients: () => void openApiClients(),
      show_integrations: () => void openIntegrations(),
      show_workflows: () => void openWorkflows(),
      show_quick_buttons: () => openQuickButtonsSettings(),
      show_learn: () => {
        learnOpen = true;
      },
      show_waitlist: () => void openWaitlist(),
      show_record_bundle: () => void openRecordBundle(),
      show_intake_requests: () => void openIntakeRequests(),
      show_estimate: () => void openEstimate(),
      print_estimate: () => void startPrintEstimate(),
      correct_annual_max: () => void startCorrectAnnualMax(),
      give_good_faith_estimate: () => void giveGoodFaith(),
      print_good_faith_estimate: () => void printGoodFaith(),
      open_tasks: () => void openTasks(),
      new_task: () => void startNewTask(),
      complete_task: () => {
        const task = selectedTaskOf(tasksState);
        if (task !== null) void startCompleteTask(task);
      },
      reassign_task: () => {
        const task = selectedTaskOf(tasksState);
        if (task !== null) void startReassignTask(task);
      },
      snooze_task: () => {
        const task = selectedTaskOf(tasksState);
        if (task !== null) void startSnoozeTask(task);
      },
      reopen_task: () => {
        const task = selectedTaskOf(tasksState);
        if (task !== null) void startReopenTask(task);
      },
      cancel_task: () => {
        const task = selectedTaskOf(tasksState);
        if (task !== null) void startCancelTask(task);
      },
      open_daily_exceptions: () => void openDailyExceptions(),
      open_exception_thresholds: () => void openExceptionThresholds(),
    },
  });

  const TOAST_MS = 6000;
  let registrationToast = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  function showRegistrationToast(text: string): void {
    registrationToast = text;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (registrationToast = null), TOAST_MS);
  }

  async function startRegistration(): Promise<void> {
    registrationToast = null;
    try {
      const office = registrationOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const outcome = await runRegister({
        officeId: office.id,
        today: todayIn(office.timezone, serverNow()),
        menu: shell,
        findPersons: searchPersons,
        createPerson,
        register: registerPatient,
        referralSources: listReferralSources,
        newKey: newIdempotencyKey,
      });
      shell.openPatient(patientFromRead(await readPatient(outcome.patientId)));
      if (outcome.kind === 'registered') showRegistrationToast(`Registered ${outcome.name}.`);
    } catch (error) {
      reportFailure(error);
    }
  }

  function reportFailure(error: unknown): void {
    if (error instanceof MenuCancel) return;
    if (error instanceof ApiError && error.status === 401) {
      handle401(error);
      return;
    }
    if (error instanceof RegistrationRefused || error instanceof CoverageRefused || error instanceof CardScanRefused || error instanceof MembershipRefused || error instanceof VerificationRefused || error instanceof EstimateRefused || error instanceof PredeterminationRefused || error instanceof PredeterminationRequestRefused || error instanceof PersonRefused || error instanceof RecallPlanRefused || error instanceof FormsRefused || error instanceof LedgerRefused || error instanceof DaySheetRefused || error instanceof DayEndRefused || error instanceof ClaimsRefused || error instanceof ReviewsRefused || error instanceof BookingRefused || error instanceof UsersStopped || error instanceof SessionsStopped || error instanceof FeesStopped || error instanceof IdleLockStopped || error instanceof OfficeBillingStopped || error instanceof ReferralRefused || error instanceof SetupLabsRefused || error instanceof ReferralFlowRefused || error instanceof WaitlistPolicyStopped || error instanceof OnlineIntakeStopped || error instanceof TaskFlowStopped) showRegistrationToast(error.message);
    else showRegistrationToast(failureText(error));
  }

  async function startMembership(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const officePerms = shell.ctx().officePermissions ?? shell.ctx().permissions;
      const notice = await runMembership({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        today: todayIn(office.timezone, serverNow()),
        canCharge: officePerms.includes('money.charge'),
        read: () => readMembership(patient.patientId),
        enrol: async (discountPlanId) => {
          const enrolled = await enrolMembership(patient.patientId, {
            discount_plan_id: discountPlanId,
            office_id: office.id,
            idempotency_key: newIdempotencyKey(),
          });
          if (ledgerView?.patient.patientId === patient.patientId) {
            void refreshLedger(patient, true, ledgerCard.token).catch(() => undefined);
          }
          return enrolled;
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startInsurance(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const registration = await shell.wait(readRegistration(patient.patientId));
      await runCoverage({
        today: todayIn(office.timezone, serverNow()),
        patientPersonId: registration.person_id,
        menu: shell,
        findPersons: searchPersons,
        createPerson,
        plans: listInsurancePlans,
        suggestOrder: (query) => suggestCoverageOrder(patient.patientId, query),
        addCoverage: (body) => addCoverage(patient.patientId, body),
        newKey: newIdempotencyKey,
      });
      showRegistrationToast('Added insurance coverage.');
      summaryStamp += 1;
      formsStamp += 1;
      void refreshOpenPatientCard(patient.patientId);
      void refreshEstimateCard(patient.patientId);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startScanInsuranceCard(visit: AppointmentPayload): Promise<void> {
    registrationToast = null;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const today = todayIn(office.timezone, serverNow());
      const patientName = displayName(visit.patient_name, privacy);
      const verifyCoverageId = await runScanInsuranceCard({
        today,
        patientName,
        menu: shell,
        findPersons: searchPersons,
        createPerson,
        files: () => unfiledCardFiles(visit.patient_id),
        plans: listInsurancePlans,
        registration: () => readRegistration(visit.patient_id),
        suggestOrder: (query) => suggestCoverageOrder(visit.patient_id, query),
        scanCard: async (body) => {
          try {
            return await scanInsuranceCard(visit.patient_id, body);
          } finally {
            summaryStamp += 1;
            formsStamp += 1;
            void refreshOpenPatientCard(visit.patient_id);
            void refreshEstimateCard(visit.patient_id);
          }
        },
        onScanned: (notice) => {
          showRegistrationToast(notice);
        },
        newKey: newIdempotencyKey,
      });
      if (verifyCoverageId !== null) {
        const notice = await runVerifyCoverage({
          menu: shell,
          patientName,
          today,
          coverageId: verifyCoverageId,
          registration: () => readRegistration(visit.patient_id),
          record: async (coverageId, body) => {
            try {
              return await recordVerification(visit.patient_id, coverageId, body);
            } finally {
              summaryStamp += 1;
              formsStamp += 1;
              void refreshOpenPatientCard(visit.patient_id);
              void refreshEstimateCard(visit.patient_id);
            }
          },
          newKey: newIdempotencyKey,
        });
        showRegistrationToast(notice);
      }
    } catch (error) {
      reportFailure(error);
    }
  }

  async function refreshOpenPatientCard(patientId: string): Promise<void> {
    if (patientView === null || patientView.registration.patient_id !== patientId) return;
    stepPatientCard({ type: 'open' });
    const token = patientCard.token;
    try {
      const [registration, forms, reliability, tasks, workflowAlerts] = await Promise.all([
        readRegistration(patientId),
        readPatientForms(patientId),
        canReadReliability
          ? readPatientReliability(patientId, officeId || undefined).catch(() => null)
          : Promise.resolve<PatientReliabilityPayload | null>(null),
        canReadPatientTasks ? listPatientTasks(patientId) : Promise.resolve<StaffTaskPayload[]>([]),
        listWorkflowAlerts({ patient_id: patientId, active_only: true }).catch(() => [] as WorkflowAlertPayload[]),
      ]);
      if (!isLive(patientCard, token)) return;
      stepPatientCard(
        current?.patientId === patientId
          ? { type: 'loaded', token, view: { registration, forms, reliability, tasks, workflowAlerts } }
          : { type: 'failed', token },
      );
    } catch {
      if (!isLive(patientCard, token)) return;
      stepPatientCard({ type: 'failed', token });
    }
  }

  async function refreshEstimateCard(patientId: string): Promise<void> {
    const view = estimateView;
    if (view === null || view.patient.patientId !== patientId || view.patient.chartId === null) return;
    stepEstimate({ type: 'open' });
    const token = estimateCard.token;
    try {
      const estimate = await getChartEstimate(view.patient.chartId);
      if (!isLive(estimateCard, token)) return;
      stepEstimate(
        current?.patientId === patientId
          ? { type: 'loaded', token, view: { patient: view.patient, estimate, timeZone: view.timeZone } }
          : { type: 'failed', token },
      );
    } catch {
      stepEstimate({ type: 'failed', token });
    }
  }

  async function startVerifyCoverage(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const notice = await runVerifyCoverage({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        today: todayIn(office.timezone, serverNow()),
        registration: () => readRegistration(patient.patientId),
        record: (coverageId, body) => recordVerification(patient.patientId, coverageId, body),
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(notice);
      summaryStamp += 1;
      formsStamp += 1;
      void refreshOpenPatientCard(patient.patientId);
      void refreshEstimateCard(patient.patientId);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startPrintEstimate(): Promise<void> {
    const view = estimateView;
    if (view === null) return;
    if (!hasUnconfirmedCoverage(view.estimate.coverages)) {
      window.print();
      return;
    }
    try {
      await confirm({ menu: shell }, PROMPT_PRINT_ESTIMATE, UNCONFIRMED_PRINT_CONFIRM);
      if (estimateView !== null) window.print();
    } catch (error) {
      if (error instanceof MenuCancel) return;
      reportFailure(error);
    }
  }

  async function startCorrectAnnualMax(): Promise<void> {
    registrationToast = null;
    const view = estimateView;
    if (view === null) return;
    const patientId = view.patient.patientId;
    try {
      const notice = await runCorrectAnnualMax({
        menu: shell,
        coverages: view.estimate.coverages,
        correct: (coverageId, body) => correctAccumulator(patientId, coverageId, body),
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(notice);
      summaryStamp += 1;
      await refreshEstimateCard(patientId);
    } catch (error) {
      reportFailure(error);
    }
  }

  let summaryStamp = $state(0);
  let recallStamp = $state(0);
  let formsStamp = $state(0);
  let emergencyTypeCount = $state<number | null>(null);
  let placedVisit = $state<{ stamp: number; appointmentId: string; date: string } | null>(null);
  let chartScreen = $state<ReturnType<typeof Chart> | null>(null);
  const signedIn = $derived(screen === 'day-book' || screen === 'chart' || screen === 'goals');
  const scheduleAnywhere = $derived(holds('schedule.view'));
  const isMenuOverlayAdmin = $derived(
    sessionHeldAnywhere.includes('setup.catalog') || sessionHeldAnywhere.includes('security.admin'),
  );
  const menuOverlayError = $derived(
    signedIn && isMenuOverlayAdmin && mergedMenu.errors.length > 0
      ? `Practice command-menu overlay ignored: ${mergedMenu.errors[0].message}`
      : null,
  );

  $effect(() => {
    if (!signedIn) {
      rawMenuOverlay = null;
      return;
    }
    let live = true;
    readMenuOverlay()
      .then((payload) => {
        if (live) rawMenuOverlay = payload.overlay;
      })
      .catch((error) => {
        if (!live) return;
        if (error instanceof ApiError && error.status === 401) {
          handle401(error);
          return;
        }
        rawMenuOverlay = null;
      });
    return () => {
      live = false;
    };
  });

  $effect(() => {
    const wanted = officeId;
    if (!signedIn) {
      knownOffices = [];
      emergencyTypeCount = null;
      return;
    }
    let live = true;
    listOffices()
      .then((offices) => {
        if (!live) return;
        knownOffices = offices;
        if (!scheduleAnywhere) {
          emergencyTypeCount = null;
          return;
        }
        return listAppointmentTypes(coverageOffice(offices, wanted).id).then((types) => {
          if (live) emergencyTypeCount = emergencyTypesOf(types).length;
        });
      })
      .catch(() => {
        if (live) emergencyTypeCount = null;
      });
    return () => {
      live = false;
    };
  });

  async function startEmergencyVisit(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const session = await shell.wait(readSession());
      const visit = await runEmergencyVisit({
        patientId: patient.patientId,
        patientName: chipLabel(patient, privacy),
        officeId: office.id,
        timeZone: office.timezone,
        privacy,
        now: () => serverNow(),
        signedInProviderId: session.provider_id,
        wait: (read) => shell.wait(read),
        ask: async (options, prompt, opts) => {
          await Promise.resolve();
          const value = await shell.select(options, { prompt, ...opts });
          if (typeof value !== 'string') throw new MenuCancel();
          return value;
        },
        askText: async (prompt) => {
          await Promise.resolve();
          return shell.input(prompt);
        },
        loadTypes: () => listAppointmentTypes(office.id),
        loadProviders: (typeId, date) => bookingProviders(office.id, date, typeId, patient.patientId),
        loadDayBook: (date) => readDayBook(office.id, date),
        book: bookAppointment,
        newKey: newIdempotencyKey,
      });
      if (visit === null) return;
      placedVisit = { stamp: (placedVisit?.stamp ?? 0) + 1, appointmentId: visit.appointmentId, date: visit.date };
      if (screen === 'chart') await chartScreen?.reloadChart().catch(() => undefined);
      showRegistrationToast(visit.message);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startPredetermination(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const notice = await runPredetermination({
        menu: shell,
        chartId: patient.chartId,
        patientName: chipLabel(patient, privacy),
        today: todayIn(office.timezone, serverNow()),
        coverages: async () => (await readClaims(patient.patientId)).coverages,
        items: chartPlannedItems,
        summary: chartSummary,
        record: async (body) => {
          try {
            await recordPredetermination(patient.patientId, body);
          } finally {
            summaryStamp += 1;
          }
        },
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  const PREDETERMINATION_REQUEST_PERMISSIONS = ['patient.edit', 'patient.view', 'chart.view'] as const;

  function resubmitPredetermination(): void {
    const missing = PREDETERMINATION_REQUEST_PERMISSIONS.find(
      (permission) => !sessionHeldAnywhere.includes(permission),
    );
    if (missing !== undefined) {
      showRegistrationToast(`${needsPermission(missing)}.`);
      return;
    }
    void startPredeterminationRequest();
  }

  async function startPredeterminationRequest(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const notice = await runRequestPredetermination({
        menu: shell,
        chartId: patient.chartId,
        patientName: chipLabel(patient, privacy),
        today: todayIn(office.timezone, serverNow()),
        registration: () => readRegistration(patient.patientId),
        summary: chartSummary,
        documents: chartDocuments,
        submit: async (body) => {
          try {
            await requestPredetermination(patient.patientId, body);
          } finally {
            summaryStamp += 1;
          }
        },
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startPersonDetails(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runUpdateDetails({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        read: () => readRegistration(patient.patientId),
        save: async (body) => {
          try {
            await setPersonDetails(patient.patientId, { idempotency_key: newIdempotencyKey(), ...body });
          } finally {
            summaryStamp += 1;
          }
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startProviderOfRecord(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const notice = await runProviderOfRecord({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        providers: () => listOfficeProviders(office.id),
        save: async (providerId) => {
          try {
            await setProviderOfRecord(patient.patientId, { idempotency_key: newIdempotencyKey(), provider_id: providerId });
          } finally {
            summaryStamp += 1;
          }
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startFollowUpOwner(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runFollowUpOwner({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        staff: listStaff,
        save: async (userId) => {
          await setTreatmentFollowUpOwner(patient.patientId, { idempotency_key: newIdempotencyKey(), user_id: userId });
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startPatientReferral(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runPatientReferral({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        sources: listReferralSources,
        save: async (body) => {
          await setPatientReferral(patient.patientId, { idempotency_key: newIdempotencyKey(), ...body });
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startOutreach(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runOutreach({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        save: async (reason) => {
          try {
            await setOutreachStop(patient.patientId, { idempotency_key: newIdempotencyKey(), reason });
          } finally {
            recallStamp += 1;
            void refreshOpenPatientCard(patient.patientId);
          }
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startCommunication(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runCommunication({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        savePreference: async (preferred_channel, allow_voicemail) => {
          try {
            await setCommunicationPreference(patient.patientId, {
              idempotency_key: newIdempotencyKey(),
              preferred_channel,
              allow_voicemail,
            });
          } finally {
            void refreshOpenPatientCard(patient.patientId);
          }
        },
        saveMarketingConsent: async (opted_out) => {
          try {
            await setMarketingConsent(patient.patientId, {
              idempotency_key: newIdempotencyKey(),
              opted_out,
            });
          } finally {
            void refreshOpenPatientCard(patient.patientId);
          }
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startFollowUpCall(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runFollowUpCall({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        record: async (outcome) => {
          await recordRecallContact(patient.patientId, {
            idempotency_key: newIdempotencyKey(),
            outcome,
            purpose: 'treatment',
          });
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startManageForms(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const office = coverageOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      const notice = await runManageForms({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        today: todayIn(office.timezone, serverNow()),
        files: () => unfiledFormFiles(patient.patientId),
        registration: () => readRegistration(patient.patientId),
        fileForm: async (body) => {
          try {
            await fileSignedForm(patient.patientId, {
              idempotency_key: newIdempotencyKey(),
              ...body,
            });
          } finally {
            summaryStamp += 1;
            formsStamp += 1;
            void refreshOpenPatientCard(patient.patientId);
          }
        },
        recordRefusal: async (body) => {
          try {
            await recordHipaaRefusal(patient.patientId, {
              idempotency_key: newIdempotencyKey(),
              ...body,
            });
          } finally {
            summaryStamp += 1;
            formsStamp += 1;
            void refreshOpenPatientCard(patient.patientId);
          }
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startReferralSources(): Promise<void> {
    registrationToast = null;
    try {
      const notice = await runReferralSources({
        menu: shell,
        read: listReferralSources,
        save: async (body) => {
          await setReferralSource({ idempotency_key: newIdempotencyKey(), ...body });
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startLabs(): Promise<void> {
    registrationToast = null;
    try {
      const notice = await runLabs({
        menu: shell,
        read: listLabs,
        save: async (body) => {
          await setLab({ idempotency_key: newIdempotencyKey(), ...body });
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startReferralProviders(): Promise<void> {
    registrationToast = null;
    try {
      const notice = await runSetupReferralProviders({
        menu: shell,
        read: listReferralProviders,
        save: async (body) => {
          await setReferralProvider({ idempotency_key: newIdempotencyKey(), ...body });
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startRecallPlan(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    try {
      const notice = await runRecallPlan({
        menu: shell,
        patientName: chipLabel(patient, privacy),
        read: async () => (await readRegistration(patient.patientId)).recall_plan,
        save: async (body) => {
          try {
            await setRecallPlan(patient.patientId, { idempotency_key: newIdempotencyKey(), ...body });
          } finally {
            summaryStamp += 1;
            recallStamp += 1;
            void refreshOpenPatientCard(patient.patientId);
          }
        },
      });
      showRegistrationToast(notice);
    } catch (error) {
      reportFailure(error);
    }
  }

  type PatientCardView = {
    registration: RegistrationPayload;
    forms: PatientFormsPayload;
    reliability: PatientReliabilityPayload | null;
    tasks: StaffTaskPayload[];
    workflowAlerts: WorkflowAlertPayload[];
  };

  let patientCard = $state.raw<Card<PatientCardView>>(closedCard());
  const patientView = $derived(patientCard.view);
  let tasksState = $state.raw<TasksCardState>(closedTasksCard());
  let exceptionsState = $state.raw<ExceptionsCardState>(closedExceptionsCard());
  let exceptionBadge = $state<ExceptionsBadgeCounts | null>(null);
  let lastBadgeOffice: string | null = null;
  const activeOfficePerms = $derived(
    contribution?.ctx().officePermissions ?? contribution?.ctx().permissions ?? sessionHeldAnywhere,
  );
  const canReadReliability = $derived(activeOfficePerms.includes('schedule.view'));
  const canReadPatientTasks = $derived(
    activeOfficePerms.includes('schedule.view') && activeOfficePerms.includes('patient.view'),
  );
  const canWriteTasks = $derived(activeOfficePerms.includes('patient.edit'));
  const canViewDailyExceptions = $derived(activeOfficePerms.includes('schedule.view'));
  const canEditExceptionThresholds = $derived(
    activeOfficePerms.includes('setup.office') || sessionHeldAnywhere.includes('setup.office'),
  );
  const canSaveWorklist = $derived(activeOfficePerms.includes('schedule.view'));
  const canRunWorklistBatch = $derived(
    activeOfficePerms.includes('schedule.view') &&
      activeOfficePerms.includes('patient.view') &&
      activeOfficePerms.includes('patient.edit'),
  );
  let savingWorklist = $state(false);
  let batchDrawerState = $state.raw<BatchDrawerState>(closedBatchDrawer());

  function stepBatch(event: BatchDrawerEvent): void {
    batchDrawerState = stepBatchDrawer(batchDrawerState, event);
  }

  type WaitlistView = {
    officeId: string;
    officeName: string;
    board: WaitlistBoardPayload;
    highlightedKey: string | null;
  };

  let waitlistCard = $state.raw<Card<WaitlistView>>(closedCard());
  const waitlistView = $derived(waitlistCard.view);
  let exportCard = $state.raw<Card<PracticeExportPayload>>(closedCard());
  const exportView = $derived(exportCard.view);
  let exportBusy = false;

  type RecordBundleView = {
    patientId: string;
    reason: string;
    bundle: RecordBundlePayload;
    highlightedProcedureId: string | null;
  };

  let recordBundleCard = $state.raw<Card<RecordBundleView>>(closedCard());
  const recordBundleView = $derived(recordBundleCard.view);

  type IntakeRequestsView = {
    officeId: string;
    officeName: string;
    timeZone: string;
    requests: WebIntakeRequestPayload[];
    highlightedId: string | null;
  };

  let intakeRequestsCard = $state.raw<Card<IntakeRequestsView>>(closedCard());
  const intakeRequestsView = $derived(intakeRequestsCard.view);

  type ApiClientsView = {
    clients: ApiClientPayload[];
    tls: TlsStatusPayload | null;
    highlightedId: string | null;
    created: CreatedApiClientPayload | null;
  };

  let apiClientsCard = $state.raw<Card<ApiClientsView>>(closedCard());
  const apiClientsView = $derived(apiClientsCard.view);

  type IntegrationsView = {
    integrations: IntegrationPayload[];
    outboundMessaging: OutboundMessagingStatusPayload | null;
    highlightedId: string | null;
  };

  let integrationsCard = $state.raw<Card<IntegrationsView>>(closedCard());
  const integrationsView = $derived(integrationsCard.view);

  type WorkflowsView = {
    globalStatus: GlobalAutomationStatusPayload;
    rules: WorkflowRulePayload[];
    runs: WorkflowRunPayload[];
    approvals: WorkflowApprovalPayload[];
    preview: WorkflowPreviewPayload | null;
    previewError: string | null;
    versionsByRule: Record<string, WorkflowRuleVersionPayload[]>;
    exportedPack: RulePackJson | null;
    importPreview: RulePackImportPreviewPayload | null;
    importResult: RulePackImportResultPayload | null;
  };

  let workflowsCard = $state.raw<Card<WorkflowsView>>(closedCard());
  const workflowsView = $derived(workflowsCard.view);
  let officeWorkflowAlerts = $state<WorkflowAlertPayload[]>([]);

  type PerioHistoryView = {
    patientName: string;
    timeZone: string;
    versions: PerioExamVersionsPayload;
  };

  let perioHistoryCard = $state.raw<Card<PerioHistoryView>>(closedCard());
  const perioHistoryView = $derived(perioHistoryCard.view);

  let patientMergeCard = $state.raw<Card<PatientMergeView>>(closedCard());
  const patientMergeView = $derived(patientMergeCard.view);

  const card = $derived(
    openCardOf({
      patient: patientView !== null,
      ledger: ledgerView !== null,
      daySheet: daySheetView !== null,
      claims: claimsView !== null,
      reviews: reviewsView !== null,
      reports: reportView !== null,
      estimate: estimateView !== null,
      goodFaith: goodFaithView !== null,
      waitlist: waitlistView !== null,
      export: exportView !== null,
      recordBundle: recordBundleView !== null,
      intakeRequests: intakeRequestsView !== null,
      apiClients: apiClientsView !== null,
      integrations: integrationsView !== null,
      perioHistory: perioHistoryView !== null,
      patientMerge: patientMergeView !== null,
      tasks: tasksState.phase !== 'closed',
      dailyExceptions: exceptionsState.phase !== 'closed',
      workflows: workflowsView !== null,
      huddle: huddleView !== null,
    }),
  );

  function closeExport(): void {
    exportCard = advance(exportCard, { type: 'close' });
  }

  function stepExport(event: CardEvent<PracticeExportPayload>): void {
    exportCard = advance(exportCard, event);
  }

  function closeRecordBundle(): void {
    recordBundleCard = advance(recordBundleCard, { type: 'close' });
  }

  function stepRecordBundle(event: CardEvent<RecordBundleView>): void {
    recordBundleCard = advance(recordBundleCard, event);
  }

  function closeApiClients(): void {
    apiClientsCard = advance(apiClientsCard, { type: 'close' });
  }

  function stepApiClients(event: CardEvent<ApiClientsView>): void {
    apiClientsCard = advance(apiClientsCard, event);
  }

  function closeIntegrations(): void {
    integrationsCard = advance(integrationsCard, { type: 'close' });
  }

  function stepIntegrations(event: CardEvent<IntegrationsView>): void {
    integrationsCard = advance(integrationsCard, event);
  }

  function closeWorkflows(): void {
    workflowsCard = advance(workflowsCard, { type: 'close' });
  }

  function stepWorkflows(event: CardEvent<WorkflowsView>): void {
    workflowsCard = advance(workflowsCard, event);
  }

  function closeHuddle(): void {
    huddleCard = advance(huddleCard, { type: 'close' });
  }

  function stepHuddle(event: CardEvent<HuddleView>): void {
    huddleCard = advance(huddleCard, event);
  }

  function closePerioHistory(): void {
    perioHistoryCard = advance(perioHistoryCard, { type: 'close' });
  }

  function stepPerioHistory(event: CardEvent<PerioHistoryView>): void {
    perioHistoryCard = advance(perioHistoryCard, event);
  }

  function closeWaitlist(): void {
    waitlistCard = advance(waitlistCard, { type: 'close' });
  }

  function stepWaitlist(event: CardEvent<WaitlistView>): void {
    waitlistCard = advance(waitlistCard, event);
  }

  function closeIntakeRequests(): void {
    intakeRequestsCard = advance(intakeRequestsCard, { type: 'close' });
  }

  function stepIntakeRequests(event: CardEvent<IntakeRequestsView>): void {
    intakeRequestsCard = advance(intakeRequestsCard, event);
  }

  function closePatientCard(): void {
    patientCard = advance(patientCard, { type: 'close' });
  }

  function stepPatientCard(event: CardEvent<PatientCardView>): void {
    patientCard = advance(patientCard, event);
  }

  function closePatientMerge(): void {
    patientMergeCard = advance(patientMergeCard, { type: 'close' });
  }

  function stepPatientMerge(event: CardEvent<PatientMergeView>): void {
    patientMergeCard = advance(patientMergeCard, event);
  }

  function stepTasks(event: TasksCardEvent): void {
    tasksState = stepTasksCard(tasksState, event);
  }

  function closeTasks(): void {
    stepTasks({ type: 'close' });
  }

  function stepExceptions(event: ExceptionsCardEvent): void {
    exceptionsState = stepExceptionsCard(exceptionsState, event);
  }

  function closeExceptions(): void {
    stepExceptions({ type: 'close' });
  }

  function closeOtherCards(keep: CardName): void {
    closeOtherCardsFrom(
      {
        patient: closePatientCard,
        ledger: closeLedger,
        daySheet: closeDaySheet,
        claims: closeClaims,
        reviews: closeReviews,
        reports: closeReport,
        estimate: closeEstimate,
        goodFaith: closeGoodFaith,
        waitlist: closeWaitlist,
        export: closeExport,
        recordBundle: closeRecordBundle,
        intakeRequests: closeIntakeRequests,
        apiClients: closeApiClients,
        integrations: closeIntegrations,
        perioHistory: closePerioHistory,
        patientMerge: closePatientMerge,
        tasks: closeTasks,
        dailyExceptions: closeExceptions,
        workflows: closeWorkflows,
        huddle: closeHuddle,
      },
      keep,
    );
  }

  const tasksController = createTasksController({
    getState: () => tasksState,
    step: stepTasks,
    closeOtherCards: () => closeOtherCards('tasks'),
    clearToast: () => {
      registrationToast = null;
    },
    showToast: showRegistrationToast,
    getOfficeId: () => officeId,
    getKnownOffices: () => knownOffices,
    setKnownOffices: (offices) => {
      knownOffices = offices;
    },
    getSessionUser: () => ({ id: sessionUserId, name: sessionUserName }),
    getCurrentPatient: () => current,
    getOpenPatientId: () => patientView?.registration.patient_id ?? null,
    closePatientCard,
    openPatientCard,
    refreshOpenPatientCard,
    adoptPatientRead: (read) => adopt(patientFromRead(read)),
    writeRoute: () => writeRoute(false),
    menu: shell,
    handle401,
    reportFailure,
  });

  const {
    open: openTasks,
    switchTab: switchTasksTab,
    openPatient: openTaskPatient,
    startNew: startNewTask,
    startReassign: startReassignTask,
    startSnooze: startSnoozeTask,
    startComplete: startCompleteTask,
    startReopen: startReopenTask,
    startCancel: startCancelTask,
  } = tasksController;

  const exceptionsController = createExceptionsController({
    getState: () => exceptionsState,
    step: stepExceptions,
    closeOtherCards: () => closeOtherCards('dailyExceptions'),
    clearToast: () => {
      registrationToast = null;
    },
    showToast: showRegistrationToast,
    getOfficeId: () => officeId,
    getKnownOffices: () => knownOffices,
    setKnownOffices: (offices) => {
      knownOffices = offices;
    },
    canViewSchedule: () => canViewDailyExceptions,
    onBadgeChange: (counts) => {
      exceptionBadge = counts;
    },
    adoptPatientRead: (read) => adopt(patientFromRead(read)),
    writeRoute: () => writeRoute(false),
    openPatientCard,
    openClaims,
    openLedger,
    openChart: (targetChartId) => enterChart(targetChartId, true),
    openTasksOverdue: () => openTasks('overdue'),
    openIntegrations,
    startVerifyCoverage,
    bumpScheduleStamp: () => {
      formsStamp += 1;
    },
    handle401,
    reportFailure,
  });

  const {
    open: openDailyExceptions,
    openThresholds: openExceptionThresholds,
    refresh: refreshDailyExceptions,
    refreshBadge: refreshDailyExceptionsBadge,
    takeAction: takeExceptionAction,
    saveThresholds: saveDailyExceptionThresholds,
  } = exceptionsController;

  $effect(() => {
    if (screen !== 'day-book' || officeId === null || !canViewDailyExceptions) {
      if (!canViewDailyExceptions) {
        lastBadgeOffice = null;
        exceptionBadge = null;
      }
      return;
    }
    if (lastBadgeOffice === officeId) return;
    lastBadgeOffice = officeId;
    void refreshDailyExceptionsBadge();
    void refreshOfficeWorkflowAlerts();
  });

  async function refreshOfficeWorkflowAlerts(): Promise<void> {
    if (officeId === null || !canViewDailyExceptions) {
      officeWorkflowAlerts = [];
      return;
    }
    try {
      officeWorkflowAlerts = await listWorkflowAlerts({ office_id: officeId, active_only: true });
    } catch {
      officeWorkflowAlerts = [];
    }
  }

  async function acknowledgeActiveWorkflowAlert(alert: WorkflowAlertPayload): Promise<void> {
    try {
      await acknowledgeWorkflowAlert(alert.id, {
        idempotency_key: newIdempotencyKey(),
        note: 'Acknowledged in app',
      });
      officeWorkflowAlerts = officeWorkflowAlerts.filter((item) => item.id !== alert.id);
      if (patientView !== null) {
        patientCard = {
          ...patientCard,
          view: {
            ...patientView,
            workflowAlerts: patientView.workflowAlerts.filter((item) => item.id !== alert.id),
          },
        };
      }
      showRegistrationToast(`Acknowledged alert: ${alert.title}`);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function openPatientCard(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    closeOtherCards('patient');
    stepPatientCard({ type: 'open' });
    const token = patientCard.token;
    try {
      const [registration, forms, reliability, tasks, workflowAlerts] = await Promise.all([
        readRegistration(patient.patientId),
        readPatientForms(patient.patientId),
        canReadReliability
          ? readPatientReliability(patient.patientId, officeId || undefined).catch(() => null)
          : Promise.resolve<PatientReliabilityPayload | null>(null),
        canReadPatientTasks ? listPatientTasks(patient.patientId) : Promise.resolve<StaffTaskPayload[]>([]),
        listWorkflowAlerts({ patient_id: patient.patientId, active_only: true }).catch(() => [] as WorkflowAlertPayload[]),
      ]);
      const stillCurrent = current?.patientId === patient.patientId;
      stepPatientCard(
        stillCurrent
          ? { type: 'loaded', token, view: { registration, forms, reliability, tasks, workflowAlerts } }
          : { type: 'failed', token },
      );
    } catch (error) {
      const live = isLive(patientCard, token);
      stepPatientCard({ type: 'failed', token });
      if (live && current?.patientId === patient.patientId) reportFailure(error);
    }
  }

  async function openMergedTargetPatient(targetPatientId: string): Promise<void> {
    registrationToast = null;
    try {
      const target = await readPatient(targetPatientId);
      adopt(patientFromRead(target));
      if (screen === 'chart' && target.chart_id !== null) enterChart(target.chart_id, false);
      else writeRoute(false);
      await openPatientCard();
    } catch (error) {
      reportFailure(error);
    }
  }

  const patientMergeController = createPatientMergeController({
    getCard: () => patientMergeCard,
    setCard: (next) => {
      patientMergeCard = next;
    },
    step: stepPatientMerge,
    close: closePatientMerge,
    closeOtherCards: () => closeOtherCards('patientMerge'),
    closePatientCard,
    getCurrentPatient: () => current,
    getPrivacy: () => privacy,
    clearToast: () => {
      registrationToast = null;
    },
    showToast: showRegistrationToast,
    bumpAfterMerge: () => {
      formsStamp += 1;
      recallStamp += 1;
    },
    openMergedTargetPatient,
    menu: shell,
    reportFailure,
  });

  const {
    start: startPatientMerge,
    swapDirection: swapPatientMergeDirection,
    confirm: confirmPatientMerge,
  } = patientMergeController;

  function closeLedger(): void {
    closedStatementThrough = null;
    ledgerCard = advance(ledgerCard, { type: 'close' });
  }

  function stepLedger(event: CardEvent<LedgerView>): void {
    ledgerCard = advance(ledgerCard, event);
  }

  async function readLedgerView(patient: CurrentPatient, receipt: boolean): Promise<LedgerView> {
    const office = ledgerOffice(await listOffices(), shell.ctx().officeId ?? null);
    const ledger = await readLedger(patient.patientId);
    return { patient, ledger, familyStatement: null, officeName: office.name, timeZone: office.timezone, today: todayIn(office.timezone, serverNow()), receipt, highlightedKey: null };
  }

  async function printLedgerStatement(): Promise<void> {
    if (ledgerCard.phase === 'stale') {
      await rereadStaleLedger();
      return;
    }
    const view = ledgerView;
    if (view === null) return;
    if (view.familyStatement !== null) {
      ledgerCard = { ...ledgerCard, view: { ...view, familyStatement: null } };
      await tick();
    }
    window.print();
  }

  async function printFamilyStatement(): Promise<void> {
    if (ledgerCard.phase === 'stale') {
      await rereadStaleLedger();
      return;
    }
    const view = ledgerView;
    if (view === null) return;
    registrationToast = null;
    const token = ledgerCard.token;
    const through = closedStatementThrough?.patientId === view.patient.patientId ? closedStatementThrough.through : undefined;
    try {
      const statement = await shell.wait(readFamilyStatement(view.patient.patientId, through));
      if (!isLive(ledgerCard, token) || ledgerView === null) return;
      ledgerCard = { ...ledgerCard, view: { ...ledgerView, familyStatement: statement } };
      await tick();
      window.print();
    } catch (error) {
      if (isLive(ledgerCard, token)) reportFailure(error);
    }
  }

  function keepingHighlight(read: LedgerView): LedgerView {
    return { ...read, highlightedKey: ledgerView?.highlightedKey ?? null };
  }

  async function refreshLedger(patient: CurrentPatient, receipt: boolean, token: number): Promise<void> {
    const read = await readLedgerView(patient, receipt);
    stepLedger({ type: 'settled', token, view: keepingHighlight(read) });
  }

  type LedgerRefresh = 'ok' | 'failed';

  const LEDGER_POST_KEYS = new Set(['c', 'p', 'n', 'e', 'r', 'u', 'a', 'w', 'x', 's', 'f']);
  const pendingPatientPosts = new Map<string, Set<Promise<void>>>();

  function isCardStale(card: Card<unknown>): boolean {
    return card.phase === 'stale' || card.phase === 'rereading';
  }

  function postMayHaveLanded(error: unknown): boolean {
    return !(error instanceof ApiError) || error.status >= 500 || error.code === REQUEST_FAILED;
  }

  function trackPatientPost<T>(patientId: string, send: () => Promise<T>): Promise<T> {
    const sent = send();
    const settled = sent.then(() => undefined, () => undefined);
    const active = pendingPatientPosts.get(patientId) ?? new Set<Promise<void>>();
    active.add(settled);
    pendingPatientPosts.set(patientId, active);
    return sent.finally(() => {
      active.delete(settled);
      if (active.size === 0) pendingPatientPosts.delete(patientId);
    });
  }

  async function waitForPatientPosts(patientId: string): Promise<void> {
    for (;;) {
      const active = pendingPatientPosts.get(patientId);
      if (active === undefined || active.size === 0) return;
      await shell.wait(Promise.all([...active]));
    }
  }

  async function trackLedgerPost<T>(token: number, patientId: string, send: () => Promise<T>): Promise<T> {
    try {
      return await trackPatientPost(patientId, send);
    } catch (error) {
      if (postMayHaveLanded(error)) stepLedger({ type: 'unread', token });
      throw error;
    }
  }

  async function trackClaimsPost<T>(token: number, patientId: string, send: () => Promise<T>): Promise<T> {
    try {
      return await trackPatientPost(patientId, send);
    } catch (error) {
      if (postMayHaveLanded(error)) stepClaims({ type: 'unread', token });
      throw error;
    }
  }

  function withNotRefreshed(confirmation: string): string {
    return confirmation.endsWith('.') ? `${confirmation} ${CARD_NOT_REFRESHED}` : `${confirmation}. ${CARD_NOT_REFRESHED}`;
  }

  async function refreshLiveLedger(patient: CurrentPatient, receipt: boolean, token: number): Promise<LedgerRefresh> {
    if (!isLive(ledgerCard, token)) return 'ok';
    try {
      await refreshLedger(patient, receipt, token);
      return 'ok';
    } catch {
      if (!isLive(ledgerCard, token)) return 'ok';
      stepLedger({ type: 'unread', token });
      return 'failed';
    }
  }

  async function rereadStaleLedger(): Promise<void> {
    const view = ledgerView;
    if (view === null || ledgerCard.phase !== 'stale') return;
    registrationToast = null;
    stepLedger({ type: 'open' });
    const token = ledgerCard.token;
    const watched = current?.patientId ?? null;
    try {
      const read = await readLedgerView(view.patient, view.receipt);
      if (!isLive(ledgerCard, token)) return;
      const stillWatched = (current?.patientId ?? null) === watched;
      stepLedger(stillWatched ? { type: 'loaded', token, view: keepingHighlight(read) } : { type: 'failed', token });
      if (stillWatched) showRegistrationToast(CARD_REREAD);
    } catch (error) {
      const live = isLive(ledgerCard, token);
      stepLedger({ type: 'failed', token });
      if (!live || (current?.patientId ?? null) !== watched) return;
      if (error instanceof ApiError && error.status === 401) {
        handle401(error);
        return;
      }
      showRegistrationToast(CARD_STILL_UNREAD);
    }
  }

  function highlightedLedgerRow() {
    return ledgerView === null ? null : rowHighlight(ledgerView.ledger, ledgerView.highlightedKey);
  }

  function moveLedgerHighlight(step: number): void {
    const view = ledgerView;
    if (view === null) return;
    ledgerCard = { ...ledgerCard, view: { ...view, highlightedKey: stepRowHighlight(view.ledger, view.highlightedKey, step) } };
  }

  function applyCreditKey(): void {
    if ((ledgerView?.ledger.applicable_credit_cents ?? 0) <= 0) showRegistrationToast(NO_CREDIT_TO_APPLY);
    else shell.summon('ledger.apply_credit');
  }

  function reverseLedgerKey(): void {
    const row = highlightedLedgerRow();
    if (row !== null && !reversibleRow(row)) showRegistrationToast(NOT_REVERSIBLE);
    else shell.summon('ledger.reverse');
  }

  async function openLedger(shown: CurrentPatient | null = current): Promise<void> {
    registrationToast = null;
    if (shown === null) return;
    closeOtherCards('ledger');
    stepLedger({ type: 'open' });
    const token = ledgerCard.token;
    const watched = current?.patientId ?? null;
    try {
      await waitForPatientPosts(shown.patientId);
      if (!isLive(ledgerCard, token)) return;
      if ((current?.patientId ?? null) !== watched) {
        stepLedger({ type: 'failed', token });
        return;
      }
      const read = await readLedgerView(shown, false);
      const stillWatched = (current?.patientId ?? null) === watched;
      stepLedger(stillWatched ? { type: 'loaded', token, view: keepingHighlight(read) } : { type: 'failed', token });
    } catch (error) {
      const live = isLive(ledgerCard, token);
      if (error instanceof MenuCancel) {
        if (live) closeLedger();
        return;
      }
      stepLedger({ type: 'failed', token });
      if (live && (current?.patientId ?? null) === watched) reportFailure(error);
    }
  }

  async function postLedgerCharges(): Promise<void> {
    if (ledgerCard.phase === 'stale') {
      await rereadStaleLedger();
      return;
    }
    const view = ledgerView;
    const posting = beginPost(ledgerCard);
    if (view === null || posting === null) return;
    ledgerCard = posting;
    const { patient } = view;
    const token = posting.token;
    registrationToast = null;
    try {
      const procedureIds = chargeIds(await shell.wait(readLedger(patient.patientId)));
      await trackLedgerPost(token, patient.patientId, () => postCharges(patient.patientId, { idempotency_key: newIdempotencyKey(), procedure_ids: procedureIds }));
      const refreshed = await refreshLiveLedger(patient, false, token);
      const confirmation = chargesPosted(procedureIds.length, chipLabel(patient, privacy));
      showRegistrationToast(refreshed === 'failed' ? withNotRefreshed(confirmation) : confirmation);
    } catch (error) {
      reportFailure(error);
    } finally {
      ledgerCard = release(ledgerCard, token);
    }
  }

  async function takeLedgerPayment(): Promise<void> {
    if (ledgerCard.phase === 'stale') {
      await rereadStaleLedger();
      return;
    }
    const view = ledgerView;
    const posting = beginPost(ledgerCard);
    if (view === null || posting === null) return;
    ledgerCard = posting;
    const { patient } = view;
    const token = posting.token;
    registrationToast = null;
    try {
      const sent: TakePaymentRequest[] = [];
      await runPayment({
        menu: shell,
        take: (body) => {
          sent.push(body);
          return trackLedgerPost(token, patient.patientId, () => takePayment(patient.patientId, body));
        },
        newKey: newIdempotencyKey,
      });
      const refreshed = await refreshLiveLedger(patient, true, token);
      if (refreshed === 'failed' || !isLive(ledgerCard, token)) {
        const [{ amount_cents, tender }] = sent;
        const confirmation = paymentTaken(amount_cents, tender, chipLabel(patient, privacy));
        showRegistrationToast(refreshed === 'failed' ? withNotRefreshed(confirmation) : confirmation);
      }
    } catch (error) {
      reportFailure(error);
    } finally {
      ledgerCard = release(ledgerCard, token);
    }
  }

  async function postFromLedger(run: (view: LedgerView, ledger: LedgerPayload, token: number) => Promise<string>): Promise<void> {
    if (ledgerCard.phase === 'stale') {
      await rereadStaleLedger();
      return;
    }
    const view = ledgerView;
    const posting = beginPost(ledgerCard);
    if (view === null || posting === null) return;
    ledgerCard = posting;
    const { patient } = view;
    const token = posting.token;
    registrationToast = null;
    try {
      let ledger: LedgerPayload;
      try {
        ledger = await shell.wait(readLedger(patient.patientId));
      } catch (error) {
        if (isLive(ledgerCard, token)) reportFailure(error);
        return;
      }
      if (!isLive(ledgerCard, token)) return;
      const message = await run(view, ledger, token);
      const refreshed = await refreshLiveLedger(patient, false, token);
      if (refreshed === 'failed') showRegistrationToast(withNotRefreshed(message));
      else if (!isLive(ledgerCard, token)) showRegistrationToast(message);
    } catch (error) {
      reportFailure(error);
    } finally {
      ledgerCard = release(ledgerCard, token);
    }
  }

  async function refundLedger(): Promise<void> {
    await postFromLedger(async ({ patient }, ledger, token) => {
      const sent = await runRefund({
        menu: shell,
        ledger,
        refund: (receiptId, body) => trackLedgerPost(token, patient.patientId, () => refundReceipt(receiptId, body)),
        newKey: newIdempotencyKey,
      });
      return refundPosted(sent.amount_cents, sent.tender, chipLabel(patient, privacy));
    });
  }

  async function unapplyLedger(): Promise<void> {
    await postFromLedger(async ({ patient }, ledger, token) => {
      const cents = await runUnapply({
        menu: shell,
        ledger,
        unapply: (allocationId, body) => trackLedgerPost(token, patient.patientId, () => unapplyAllocation(allocationId, body)),
        newKey: newIdempotencyKey,
      });
      return unapplied(cents, chipLabel(patient, privacy));
    });
  }

  async function applyLedgerCredit(): Promise<void> {
    await postFromLedger(async ({ patient }, ledger, token) => {
      const cents = await runApplyCredit({
        menu: shell,
        ledger,
        apply: (body) => trackLedgerPost(token, patient.patientId, () => applyCredit(patient.patientId, body)),
        newKey: newIdempotencyKey,
      });
      return creditApplied(cents, chipLabel(patient, privacy));
    });
  }

  async function reverseLedgerRow(): Promise<void> {
    await postFromLedger(async ({ patient, ledger: shown, highlightedKey }, _ledger, token) => {
      const row = await runReverse({
        menu: shell,
        row: rowHighlight(shown, highlightedKey),
        reverse: (entryId, body) => trackLedgerPost(token, patient.patientId, () => reverseEntry(entryId, body)),
        newKey: newIdempotencyKey,
      });
      return reversalPosted(row, chipLabel(patient, privacy));
    });
  }

  async function waiveLedgerFee(): Promise<void> {
    await postFromLedger(async ({ patient, ledger: shown, highlightedKey }, _ledger, token) => {
      const row = rowHighlight(shown, highlightedKey);
      if (row === null || row.late_cancel_fee_id === null || !row.allowed_actions.includes('waive')) {
        throw new WaitlistPolicyStopped(NO_LATE_FEE_TO_WAIVE);
      }
      const waived = await runWaiveLateCancelFee({
        feeId: row.late_cancel_fee_id,
        code: row.code ?? 'D9986',
        amountCents: row.amount_cents,
        menu: shell,
        waive: (feeId, body) => trackLedgerPost(token, patient.patientId, () => waiveLateCancelFee(feeId, body)),
        newKey: newIdempotencyKey,
      });
      const reasonSuffix = waived.waive_reason ? ` (${waived.waive_reason})` : '';
      return `Waived ${waived.code} late cancellation fee of ${formatCents(waived.amount_cents)}${reasonSuffix}`;
    });
  }

  async function setUpLedgerPaymentPlan(): Promise<void> {
    await postFromLedger(async ({ patient, today }, ledger, token) => {
      const created = await runSetUpPaymentPlan({
        menu: shell,
        ledger,
        today,
        setUp: (body) => trackLedgerPost(token, patient.patientId, () => setUpPaymentPlan(patient.patientId, body)),
        newKey: newIdempotencyKey,
      });
      return paymentPlanSetUp(created.total_cents, chipLabel(patient, privacy));
    });
  }

  async function endLedgerPaymentPlan(): Promise<void> {
    await postFromLedger(async ({ patient }, ledger, token) => {
      await runEndPaymentPlan({
        menu: shell,
        ledger,
        end: (planId, body) => trackLedgerPost(token, patient.patientId, () => endPaymentPlan(planId, body)),
        newKey: newIdempotencyKey,
      });
      return paymentPlanEnded(chipLabel(patient, privacy));
    });
  }

  function closeClaims(): void {
    claimsCard = advance(claimsCard, { type: 'close' });
  }

  function stepClaims(event: CardEvent<ClaimsView>): void {
    claimsCard = advance(claimsCard, event);
  }

  async function readClaimsView(patient: CurrentPatient, highlightedId: string | null): Promise<ClaimsView> {
    const office = claimsOffice(await listOffices(), shell.ctx().officeId ?? null);
    const claims = await readClaims(patient.patientId);
    return { patient, claims, highlightedId, officeId: office.id, today: todayIn(office.timezone, serverNow()) };
  }

  async function refreshClaims(patient: CurrentPatient, token: number, highlightedId: string | null): Promise<void> {
    const read = await readClaimsView(patient, highlightedId);
    stepClaims({ type: 'settled', token, view: read });
  }

  async function openClaims(shown: CurrentPatient | null = current): Promise<void> {
    registrationToast = null;
    if (shown === null) return;
    closeOtherCards('claims');
    stepClaims({ type: 'open' });
    const token = claimsCard.token;
    const watched = current?.patientId ?? null;
    try {
      await waitForPatientPosts(shown.patientId);
      if (!isLive(claimsCard, token)) return;
      if ((current?.patientId ?? null) !== watched) {
        stepClaims({ type: 'failed', token });
        return;
      }
      const read = await readClaimsView(shown, null);
      const stillWatched = (current?.patientId ?? null) === watched;
      stepClaims(stillWatched ? { type: 'loaded', token, view: read } : { type: 'failed', token });
    } catch (error) {
      const live = isLive(claimsCard, token);
      if (error instanceof MenuCancel) {
        if (live) closeClaims();
        return;
      }
      stepClaims({ type: 'failed', token });
      if (live && (current?.patientId ?? null) === watched) reportFailure(error);
    }
  }

  async function rereadStaleClaims(): Promise<void> {
    const view = claimsView;
    if (view === null || claimsCard.phase !== 'stale') return;
    registrationToast = null;
    stepClaims({ type: 'open' });
    const token = claimsCard.token;
    const watched = current?.patientId ?? null;
    try {
      const read = await readClaimsView(view.patient, view.highlightedId);
      if (!isLive(claimsCard, token)) return;
      const stillWatched = (current?.patientId ?? null) === watched;
      stepClaims(stillWatched ? { type: 'loaded', token, view: read } : { type: 'failed', token });
      if (stillWatched) showRegistrationToast(CARD_REREAD);
    } catch (error) {
      const live = isLive(claimsCard, token);
      stepClaims({ type: 'failed', token });
      if (!live || (current?.patientId ?? null) !== watched) return;
      if (error instanceof ApiError && error.status === 401) {
        handle401(error);
        return;
      }
      showRegistrationToast(CARD_STILL_UNREAD);
    }
  }

  type ClaimsOutcome = { message: string; highlightedId: string | null };

  async function postFromClaims(run: (view: ClaimsView, token: number) => Promise<ClaimsOutcome>): Promise<void> {
    if (claimsCard.phase === 'stale') {
      await rereadStaleClaims();
      return;
    }
    const view = claimsView;
    const posting = beginPost(claimsCard);
    if (view === null || posting === null) return;
    claimsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      const outcome = await run(view, token);
      let message = outcome.message;
      try {
        if (isLive(claimsCard, token)) await refreshClaims(view.patient, token, outcome.highlightedId);
      } catch {
        if (isLive(claimsCard, token)) stepClaims({ type: 'unread', token });
        message = `${message} ${CARD_NOT_REFRESHED}`;
      }
      showRegistrationToast(message);
    } catch (error) {
      reportFailure(error);
    } finally {
      claimsCard = release(claimsCard, token);
    }
  }

  function shownClaim() {
    return claimsView === null ? null : highlightedClaim(claimsView.claims.claims, claimsView.highlightedId);
  }

  function highlightedOf(view: ClaimsView) {
    const claim = highlightedClaim(view.claims.claims, view.highlightedId);
    if (claim === null) throw new ClaimsRefused(SELECT_A_CLAIM_FIRST);
    return claim;
  }

  async function startNewClaim(): Promise<void> {
    await postFromClaims(async (view, token) => {
      let data: PatientClaimsPayload;
      try {
        data = await shell.wait(readClaims(view.patient.patientId));
      } catch (error) {
        if (!isLive(claimsCard, token)) throw new MenuCancel();
        throw error;
      }
      const created = await runNewClaim({
        menu: shell,
        data,
        documents: () => readAttachableDocuments(view.patient.patientId),
        create: (body) => trackClaimsPost(token, view.patient.patientId, () => createClaim(view.patient.patientId, body)),
        newKey: newIdempotencyKey,
      });
      const warnings = created.predetermination_warnings ?? [];
      const message =
        warnings.length > 0 ? `${CLAIM_CREATED} ${warnings.map((warning) => warning.message).join(' ')}` : CLAIM_CREATED;
      return { message, highlightedId: created.claim_id };
    });
  }

  async function startAttach(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      await runAttach({
        menu: shell,
        claim,
        documents: () => readAttachableDocuments(view.patient.patientId),
        attach: (body) => trackClaimsPost(token, view.patient.patientId, () => attachClaimDocuments(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: CLAIM_ATTACHED, highlightedId: claim.claim_id };
    });
  }

  async function startSubmit(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      await runSubmit({
        menu: shell,
        claim,
        submit: (body) => trackClaimsPost(token, view.patient.patientId, () => submitClaim(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: CLAIM_SUBMITTED, highlightedId: claim.claim_id };
    });
  }

  async function startEob(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      const posted = await runEob({
        menu: shell,
        claim,
        officeId: view.officeId,
        patientName: chipLabel(view.patient, privacy),
        post: (body) => trackClaimsPost(token, view.patient.patientId, () => postEob(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: eobPosted(posted, chipLabel(view.patient, privacy)), highlightedId: claim.claim_id };
    });
  }

  async function startRecoup(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      const posted = await runRecoup({
        menu: shell,
        claim,
        post: (body) => trackClaimsPost(token, view.patient.patientId, () => postRecoupment(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: recoupmentPosted(posted, chipLabel(view.patient, privacy)), highlightedId: claim.claim_id };
    });
  }

  async function startUnpost(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      const posted = await runUnpost({
        menu: shell,
        claim,
        post: (body) => trackClaimsPost(token, view.patient.patientId, () => unpostPayment(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: paymentUnposted(posted, chipLabel(view.patient, privacy)), highlightedId: claim.claim_id };
    });
  }

  async function startClose(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      await runClose({
        menu: shell,
        claim,
        close: (body) => trackClaimsPost(token, view.patient.patientId, () => closeClaim(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: CLAIM_CLOSED, highlightedId: claim.claim_id };
    });
  }

  async function startRefuse(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      const kind = await runRefuse({
        menu: shell,
        claim,
        today: view.today,
        permissions: shell.ctx().permissions,
        officePermissions: shell.ctx().officePermissions ?? shell.ctx().permissions,
        reject: (body) => trackClaimsPost(token, view.patient.patientId, () => rejectClaim(claim.claim_id, body)),
        deny: (body) => trackClaimsPost(token, view.patient.patientId, () => denyClaim(claim.claim_id, body)),
        newKey: newIdempotencyKey,
      });
      return { message: kind === 'deny' ? CLAIM_DENIED : CLAIM_REJECTED, highlightedId: claim.claim_id };
    });
  }

  async function startDiscard(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      await trackClaimsPost(token, view.patient.patientId, () => discardClaim(claim.claim_id, { idempotency_key: newIdempotencyKey() }));
      return { message: CLAIM_DISCARDED, highlightedId: claim.claim_id };
    });
  }

  async function startReplace(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      const created = await trackClaimsPost(token, view.patient.patientId, () => replaceClaim(claim.claim_id, { idempotency_key: newIdempotencyKey() }));
      return { message: CLAIM_REPLACED, highlightedId: created.claim_id };
    });
  }

  async function startFix(): Promise<void> {
    await postFromClaims(async (view, token) => {
      const claim = highlightedOf(view);
      const where = await runFix({
        menu: shell,
        claim,
        chartId: view.patient.chartId,
        entries: chartEntries,
        revise: (chartId, command) => trackClaimsPost(token, view.patient.patientId, () => runChartCommand(chartId, newIdempotencyKey(), command)),
      });
      return { message: claimFixed(where, chipLabel(view.patient, privacy)), highlightedId: claim.claim_id };
    });
  }

  function closeReviews(): void {
    reviewsCard = advance(reviewsCard, { type: 'close' });
  }

  function stepReviews(event: CardEvent<ReviewsView>): void {
    reviewsCard = advance(reviewsCard, event);
  }

  function highlightedUse(): BreakglassReviewPayload | null {
    return reviewsView === null ? null : highlightedReview(reviewsView.reviews, reviewsView.highlightedId);
  }

  async function refreshReviewCounts(wantedOffice: string | null, quiet = false): Promise<void> {
    if (wantedOffice === null) return;
    reviewCountsGeneration += 1;
    const generation = reviewCountsGeneration;
    try {
      const payload = await readPermissions(wantedOffice);
      if (generation !== reviewCountsGeneration) return;
      reviewCounts = { pending: payload.pending_break_glass_reviews, overdue: payload.overdue_break_glass_reviews };
    } catch (error) {
      if (!quiet && error instanceof ApiError && error.status === 401) handle401(error);
    }
  }

  $effect(() => {
    const wanted = officeId;
    if (!signedIn) {
      reviewCountsGeneration += 1;
      reviewCounts = NO_REVIEWS;
      return;
    }
    untrack(() => void refreshReviewCounts(wanted));
  });

  function reportReviewFailure(error: unknown): void {
    if (error instanceof ApiError && error.status !== 401) showRegistrationToast(reviewFailureText(error.code, error.body.message ?? null, error.status));
    else reportFailure(error);
  }

  async function openReviews(): Promise<void> {
    registrationToast = null;
    closeOtherCards('reviews');
    stepReviews({ type: 'open' });
    const token = reviewsCard.token;
    lateReviewChanges = [];
    try {
      const [offices, reviews] = await shell.wait(Promise.all([listOffices(), readBreakglassReviews()]));
      if (!isLive(reviewsCard, token)) return;
      const office = reviewsOffice(offices, shell.ctx().officeId ?? null);
      const opened: ReviewsState = { reviews, highlightedId: reviews[0]?.id ?? null, reviewedHere: [] };
      stepReviews({ type: 'loaded', token, view: { ...foldHeldChanges(opened, lateReviewChanges), timeZone: office.timezone } });
      lateReviewChanges = [];
      void refreshReviewCounts(office.id);
    } catch (error) {
      const live = isLive(reviewsCard, token);
      stepReviews({ type: 'failed', token });
      if (live) reportReviewFailure(error);
    }
  }

  type ReviewStep = {
    post: () => Promise<unknown>;
    answered: (state: ReviewsState) => ReviewsState;
    refused: (state: ReviewsState, code: string) => ReviewsState;
    late: (state: ReviewsState, code: string | null) => ReviewsState;
    done: string;
  };

  const LIST_CHANGED_STATUSES: readonly number[] = [404, 409];

  async function writeReview(plan: (view: ReviewsView) => Promise<ReviewStep>): Promise<void> {
    const view = reviewsView;
    const posting = beginPost(reviewsCard);
    if (view === null || posting === null) return;
    reviewsCard = posting;
    const token = posting.token;
    registrationToast = null;
    let step: ReviewStep | null = null;
    try {
      const planned = await plan(view);
      step = planned;
      await planned.post();
      await settleReview(token, planned.answered, (state) => planned.late(state, null), planned.done, true);
    } catch (error) {
      if (step !== null && error instanceof ApiError && LIST_CHANGED_STATUSES.includes(error.status)) {
        const refused = step;
        const code = error.code;
        await settleReview(
          token,
          (state) => refused.refused(state, code),
          (state) => refused.late(state, code),
          reviewFailureText(code, error.body.message ?? null, error.status),
          false,
        );
      } else reportReviewFailure(error);
    } finally {
      reviewsCard = release(reviewsCard, token);
    }
  }

  function applyToReviews(token: number, change: (state: ReviewsState) => ReviewsState): void {
    if (!isLive(reviewsCard, token) || reviewsView === null) return;
    reviewsCard = { ...reviewsCard, view: { ...reviewsView, ...change(reviewsView) } };
  }

  function applyLateToReviews(change: (state: ReviewsState) => ReviewsState): void {
    if (reviewsView === null) lateReviewChanges.push(change);
    else reviewsCard = { ...reviewsCard, view: { ...reviewsView, ...change(reviewsView) } };
  }

  async function settleReview(
    token: number,
    change: (state: ReviewsState) => ReviewsState,
    late: (state: ReviewsState) => ReviewsState,
    message: string,
    landed: boolean,
  ): Promise<void> {
    if (isLive(reviewsCard, token)) applyToReviews(token, change);
    else applyLateToReviews(late);
    let shown = message;
    if (isLive(reviewsCard, token)) {
      try {
        const reviews = await readBreakglassReviews();
        if (isLive(reviewsCard, token) && reviewsView !== null) {
          stepReviews({ type: 'settled', token, view: { ...reviewsView, ...refreshedReviews(reviewsView, reviews) } });
        }
      } catch (error) {
        if (!landed && error instanceof ApiError && error.status === 401) {
          handle401(error);
          return;
        }
        shown = `${message} ${REVIEWS_NOT_REFRESHED}`;
      }
    }
    void refreshReviewCounts(shell.ctx().officeId ?? null, landed);
    showRegistrationToast(shown);
  }

  function reviewedNote(use: BreakglassReviewPayload): string {
    return `${use.user_name}'s use on ${displayName(use.patient_name, privacy)}`;
  }

  function reviewPlan(use: BreakglassReviewPayload, outcome: 'reviewed' | 'flagged', note: string | null): ReviewStep {
    const summary = reviewedNote(use);
    return {
      post: () => reviewBreakglass(use.id, { idempotency_key: newIdempotencyKey(), outcome, note }),
      answered: (state) => afterReviewPost(state, use, outcome, summary),
      refused: (state, code) => afterReviewRefused(state, use, code),
      late: (state, code) => lateReviewAnswer(state, use, code),
      done: `${outcome === 'reviewed' ? 'Marked reviewed' : 'Flagged'}: ${summary}.`,
    };
  }

  async function reviewHighlighted(): Promise<void> {
    await writeReview(async (view) => {
      const use = highlightedReview(view.reviews, view.highlightedId);
      if (use === null) throw new ReviewsRefused(NOTHING_TO_REVIEW);
      return reviewPlan(use, 'reviewed', null);
    });
  }

  async function flagHighlighted(): Promise<void> {
    await writeReview(async (view) => {
      const use = highlightedReview(view.reviews, view.highlightedId);
      if (use === null) throw new ReviewsRefused(NOTHING_TO_REVIEW);
      await Promise.resolve();
      const note = (await shell.input(PROMPT_FLAG_NOTE, { confirms: true })).trim();
      return reviewPlan(use, 'flagged', note === '' ? null : note);
    });
  }

  async function undoLastReview(): Promise<void> {
    await writeReview(async (view) => {
      const last = view.reviewedHere[view.reviewedHere.length - 1];
      if (last === undefined) throw new ReviewsRefused(NOTHING_TO_UNDO);
      return {
        post: () => undoBreakglassReview(last.useId, { idempotency_key: newIdempotencyKey() }),
        answered: afterUndoPost,
        refused: afterUndoRefused,
        late: (state, code) => lateUndoAnswer(state, last.use, code),
        done: `Review undone: ${last.summary}.`,
      };
    });
  }

  function moveReviewsHighlight(step: number): void {
    const view = reviewsView;
    if (view === null) return;
    reviewsCard = { ...reviewsCard, view: { ...view, highlightedId: stepReviewHighlight(view.reviews, view.highlightedId, step) } };
  }

  function reviewCardKeyPress(key: string): void {
    const view = reviewsView;
    if (view === null) return;
    const pressed = reviewCardKey(key, highlightedReview(view.reviews, view.highlightedId), view.reviewedHere.length > 0);
    if (pressed === null) return;
    if ('refusal' in pressed) showRegistrationToast(pressed.refusal);
    else shell.summon(pressed.route);
  }

  function moveClaimsHighlight(step: number): void {
    const view = claimsView;
    if (view === null) return;
    claimsCard = { ...claimsCard, view: { ...view, highlightedId: stepHighlight(view.claims.claims, view.highlightedId, step) } };
  }

  function closeDaySheet(): void {
    daySheetCard = advance(daySheetCard, { type: 'close' });
  }

  function stepDaySheet(event: CardEvent<DaySheetView>): void {
    daySheetCard = advance(daySheetCard, event);
  }

  async function loadDaySheet(day?: string, quiet = false): Promise<boolean> {
    registrationToast = null;
    closeOtherCards('daySheet');
    stepDaySheet({ type: 'open' });
    const token = daySheetCard.token;
    const wantedOffice = officeId;
    try {
      const office = daySheetOffice(await listOffices(), wantedOffice);
      const sheet = await readDaySheet(office.id, day);
      const live = isLive(daySheetCard, token);
      const stillOffice = wantedOffice === officeId;
      stepDaySheet(stillOffice ? { type: 'loaded', token, view: { sheet, officeName: office.name, timeZone: office.timezone } } : { type: 'failed', token });
      return !live || stillOffice;
    } catch (error) {
      const live = isLive(daySheetCard, token);
      stepDaySheet({ type: 'failed', token });
      if (!quiet && live && wantedOffice === officeId) reportFailure(error);
      return !live;
    }
  }

  async function chooseDaySheetDay(): Promise<void> {
    const view = daySheetView;
    if (view === null) return;
    registrationToast = null;
    try {
      await Promise.resolve();
      const day = await shell.typed('Day', { kind: 'date', today: todayIn(view.timeZone, serverNow()) });
      if (daySheetView === null) return;
      await loadDaySheet(day);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function refreshOpenDaySheet(): Promise<boolean> {
    const view = daySheetView;
    return view === null ? true : loadDaySheet(view.sheet.day, true);
  }

  function closeReport(): void {
    stepBatch({ type: 'close' });
    reportCard = advance(reportCard, { type: 'close' });
  }

  function closeEstimate(): void {
    estimateCard = advance(estimateCard, { type: 'close' });
  }

  function stepEstimate(event: CardEvent<EstimateView>): void {
    estimateCard = advance(estimateCard, event);
  }

  async function openEstimate(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    if (patient.chartId === null) {
      showRegistrationToast(noChartText(chipLabel(patient, privacy)));
      return;
    }
    closeOtherCards('estimate');
    stepEstimate({ type: 'open' });
    const token = estimateCard.token;
    const watched = patient.patientId;
    const wantedChart = patient.chartId;
    const wantedOffice = officeId;
    try {
      const [offices, estimate] = await shell.wait(Promise.all([listOffices(), getChartEstimate(wantedChart)]));
      if (!isLive(estimateCard, token)) return;
      if (current?.patientId !== watched) {
        stepEstimate({ type: 'failed', token });
        return;
      }
      const office = daySheetOffice(offices, wantedOffice);
      stepEstimate({ type: 'loaded', token, view: { patient, estimate, timeZone: office.timezone } });
    } catch (error) {
      const live = isLive(estimateCard, token);
      if (error instanceof MenuCancel) {
        if (live) stepEstimate({ type: 'failed', token });
        return;
      }
      stepEstimate({ type: 'failed', token });
      if (live && current?.patientId === watched) reportFailure(error);
    }
  }

  function closeGoodFaith(): void {
    goodFaithCard = advance(goodFaithCard, { type: 'close' });
  }

  function stepGoodFaith(event: CardEvent<GoodFaithView>): void {
    goodFaithCard = advance(goodFaithCard, event);
  }

  async function openGoodFaith(visit: AppointmentPayload): Promise<void> {
    registrationToast = null;
    closeOtherCards('goodFaith');
    stepGoodFaith({ type: 'open' });
    const token = goodFaithCard.token;
    try {
      const read = await shell.wait(getGoodFaithEstimate(visit.appointment_id));
      if (!isLive(goodFaithCard, token)) return;
      stepGoodFaith({ type: 'loaded', token, view: { visit, read } });
    } catch (error) {
      const live = isLive(goodFaithCard, token);
      stepGoodFaith({ type: 'failed', token });
      if (live && !(error instanceof MenuCancel)) reportFailure(error);
    }
  }

  async function giveGoodFaith(): Promise<void> {
    const view = goodFaithView;
    const posting = beginPost(goodFaithCard);
    if (view === null || posting === null) return;
    goodFaithCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      await confirm({ menu: shell }, PROMPT_GIVE_GOOD_FAITH, confirmSentence(view, privacy));
      const copy = await giveGoodFaithEstimate(view.visit.appointment_id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(goodFaithCard, token)) return;
      stepGoodFaith({ type: 'settled', token, view: { visit: view.visit, read: { ...view.read, latest: copy, changed: false } } });
      showRegistrationToast(gaveToast(copy, privacy));
      await tick();
      window.print();
    } catch (error) {
      if (!(error instanceof MenuCancel)) reportFailure(error);
      stepGoodFaith({ type: 'failed', token });
    }
  }

  function printGoodFaith(): void {
    if (goodFaithView?.read.latest != null) window.print();
  }

  function stepReport(event: CardEvent<ReportView>): void {
    reportCard = advance(reportCard, event);
  }

  async function loadReport(request: ReportRequest, parent: ReportView | null = null, opened: ReportIndexEntryPayload | null = null): Promise<void> {
    registrationToast = null;
    closeOtherCards('reports');
    stepReport({ type: 'open' });
    const token = reportCard.token;
    const wantedOffice = officeId;
    const entry = opened ?? reportView?.entry;
    try {
      const [offices, report] = await shell.wait(Promise.all([listOffices(), readReport(request.name, reportParams(request))]));
      if (!isLive(reportCard, token)) return;
      if (wantedOffice !== officeId || entry === undefined) {
        stepReport({ type: 'failed', token });
        return;
      }
      const office = daySheetOffice(offices, wantedOffice);
      const shown = parent ?? reportView?.parent ?? reportView;
      const view: ReportView = { report, request, timeZone: office.timezone, entry, highlightedKey: keepHighlight(report, parent === null ? (shown?.highlightedKey ?? null) : null), parent };
      stepReport({ type: 'loaded', token, view });
    } catch (error) {
      const live = isLive(reportCard, token);
      stepReport({ type: 'failed', token });
      if (live && wantedOffice === officeId) reportFailure(error);
    }
  }

  async function loadSavedWorklist(saved: SavedWorklistPayload, entry: ReportIndexEntryPayload, drill?: string, parent: ReportView | null = null): Promise<void> {
    registrationToast = null;
    closeOtherCards('reports');
    stepReport({ type: 'open' });
    const token = reportCard.token;
    const wantedOffice = officeId;
    try {
      const [offices, report] = await shell.wait(Promise.all([listOffices(), runSavedWorklist(saved.id, drill)]));
      if (!isLive(reportCard, token)) return;
      if (wantedOffice !== officeId) {
        stepReport({ type: 'failed', token });
        return;
      }
      const office = daySheetOffice(offices, wantedOffice);
      const view: ReportView = {
        report,
        request: { name: saved.source_report, drill },
        timeZone: office.timezone,
        entry,
        highlightedKey: keepHighlight(report, null),
        parent,
        savedWorklist: saved,
      };
      stepReport({ type: 'loaded', token, view });
    } catch (error) {
      const live = isLive(reportCard, token);
      stepReport({ type: 'failed', token });
      if (live && wantedOffice === officeId) reportFailure(error);
    }
  }

  async function startReports(group?: string): Promise<void> {
    registrationToast = null;
    try {
      const picked = await pickReport(shell, readReportIndex, group, canSaveWorklist ? listSavedWorklists : undefined);
      if ('message' in picked) showRegistrationToast(picked.message);
      else if ('saved' in picked) {
        await loadSavedWorklist(picked.saved, picked.entry);
      } else {
        const request = openingRequest(picked.entry, current?.patientId ?? null);
        if ('message' in request) showRegistrationToast(request.message);
        else await loadReport(request, null, picked.entry);
      }
    } catch (error) {
      reportFailure(error);
    }
  }

  async function chooseReportPeriod(): Promise<void> {
    const view = reportView;
    if (view === null) return;
    registrationToast = null;
    try {
      const request = await pickPeriod(shell, view.request, todayIn(view.timeZone, serverNow()));
      if (reportView !== null) await loadReport(request);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function chooseReportFilter(): Promise<void> {
    const view = reportView;
    if (view === null) return;
    registrationToast = null;
    const token = reportCard.token;
    const wantedOffice = officeId;
    const filterOfficeId = async (): Promise<string> => {
      if (wantedOffice !== null) return wantedOffice;
      const offices = await listOffices();
      if (!isLive(reportCard, token)) throw new MenuCancel();
      return daySheetOffice(offices, null).id;
    };
    const readForCard = async <T>(read: (id: string) => Promise<T>): Promise<T> => {
      const targetOffice = await filterOfficeId();
      if (!isLive(reportCard, token)) throw new MenuCancel();
      const result = await read(targetOffice);
      if (!isLive(reportCard, token)) throw new MenuCancel();
      return result;
    };
    const patient = current;
    try {
      const request = await pickFilter(shell, view, {
        providers: () => readForCard(listOfficeProviders),
        appointmentTypes: () => readForCard(listAppointmentTypes),
        staff: listStaff,
        procedureCodes: listReportProcedureCodes,
        currentPatient: patient === null ? null : { patientId: patient.patientId, name: chipLabel(patient, privacy) },
      });
      if (reportView !== null && isLive(reportCard, token)) await loadReport(request);
    } catch (error) {
      if (!isLive(reportCard, token)) return;
      reportFailure(error);
    }
  }

  async function drillReportRow(): Promise<void> {
    const view = reportView;
    const token = highlightedReportRow(view)?.drill;
    if (view === null || token == null) return;
    if (view.savedWorklist != null) {
      await loadSavedWorklist(view.savedWorklist, view.entry, token, view);
    } else {
      await loadReport(drillRequest(view.request, token), view);
    }
  }

  function leaveReportDrill(): void {
    const parent = reportView?.parent;
    if (parent == null) return;
    stepReport({ type: 'open' });
    stepReport({ type: 'loaded', token: reportCard.token, view: parent });
  }

  async function openReportPatient(): Promise<void> {
    const patientId = highlightedReportRow(reportView)?.patient_id;
    if (patientId == null) return;
    const through = reportView?.report.name === MONTH_CLOSE_ENTRY.name ? (reportView.report.period?.to ?? null) : null;
    stepReport({ type: 'open' });
    const token = reportCard.token;
    try {
      const patient = await shell.wait(readPatient(patientId));
      if (!isLive(reportCard, token)) return;
      closedStatementThrough = through === null ? null : { patientId: patient.patient_id, through };
      closeReport();
      shell.openPatient(patientFromRead(patient));
    } catch (error) {
      const live = isLive(reportCard, token);
      stepReport({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  async function exportCurrentReport(): Promise<void> {
    const view = reportView;
    if (view === null) return;
    registrationToast = null;
    const token = reportCard.token;
    const wantedOffice = officeId;
    try {
      const exported = await shell.wait(
        view.savedWorklist != null
          ? exportSavedWorklistCsv(view.savedWorklist.id, view.request.drill)
          : exportReportCsv(view.request.name, reportParams(view.request)),
      );
      if (!isLive(reportCard, token) || wantedOffice !== officeId) return;
      downloadCsv(exported.csv, dispositionFilename(exported.disposition) ?? exportFilename(view.report));
      showRegistrationToast(exportToast(exported.rowCount ?? view.report.rows.length));
    } catch (error) {
      if (!isLive(reportCard, token) || wantedOffice !== officeId) return;
      reportFailure(error);
    }
  }

  async function saveCurrentAsWorklist(draft: SaveWorklistDraft): Promise<boolean> {
    const view = reportView;
    if (view === null || savingWorklist) return false;
    savingWorklist = true;
    try {
      const baseFilters =
        view.savedWorklist != null
          ? view.savedWorklist.filters
          : filtersFromReportRequest(view.request);
      const saved = await createSavedWorklist({
        idempotency_key: newIdempotencyKey(),
        name: draft.name,
        source_report: view.savedWorklist?.source_report ?? view.request.name,
        filters: baseFilters,
        columns: draft.columns,
        sort_column: draft.sortColumn,
        sort_dir: draft.sortDir,
        shared: draft.shared,
      });
      showRegistrationToast(`Saved worklist "${saved.name}".`);
      await loadSavedWorklist(saved, view.entry);
      return true;
    } catch (error) {
      reportFailure(error);
      return false;
    } finally {
      savingWorklist = false;
    }
  }

  async function retireCurrentSavedWorklist(): Promise<void> {
    const saved = reportView?.savedWorklist ?? null;
    if (saved === null) return;
    try {
      await retireSavedWorklist(saved.id, { idempotency_key: newIdempotencyKey() });
      closeReport();
      showRegistrationToast(`Retired worklist "${saved.name}".`);
    } catch (error) {
      reportFailure(error);
    }
  }

  function batchTargetForReport(view: ReportView): WorklistBatchTargetPayload {
    if (view.savedWorklist != null) {
      return { kind: 'saved', worklist_id: view.savedWorklist.id };
    }
    const baseFilters = filtersFromReportRequest(view.request);
    return {
      kind: 'built_in',
      report_name: view.request.name,
      filters: {
        ...baseFilters,
        office_id: baseFilters.office_id ?? officeId,
      },
    };
  }

  async function previewCurrentBatch(action: BatchActionSpecPayload): Promise<void> {
    const view = reportView;
    if (view === null) return;
    stepBatch({ type: 'begin_preview' });
    const token = batchDrawerState.token;
    try {
      const preview = await previewWorklistBatch({
        target: batchTargetForReport(view),
        action,
      });
      stepBatch({ type: 'preview_loaded', token, preview });
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        handle401(error);
        return;
      }
      stepBatch({ type: 'preview_failed', token, message: failureText(error) });
    }
  }

  async function executeCurrentBatch(action: BatchActionSpecPayload, previewHash: string): Promise<void> {
    const view = reportView;
    if (view === null) return;
    stepBatch({ type: 'begin_execute' });
    const token = batchDrawerState.token;
    try {
      const result = await executeWorklistBatch({
        idempotency_key: newIdempotencyKey(),
        target: batchTargetForReport(view),
        action,
        preview_hash: previewHash,
      });
      stepBatch({ type: 'execute_done', token, result });
      showRegistrationToast(`Batch action completed (${result.succeeded} succeeded).`);
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        handle401(error);
        return;
      }
      stepBatch({ type: 'execute_failed', token, message: failureText(error) });
    }
  }

  function summonReportRow(action: 'drill' | 'patient', route: string, refusal: string): void {
    if (reportRowActions(reportView).includes(action)) shell.summon(route);
    else showRegistrationToast(refusal);
  }

  function moveReportHighlight(step: 1 | -1): void {
    const view = reportView;
    if (view !== null) reportCard = { ...reportCard, view: { ...view, highlightedKey: stepReportHighlight(view.report, view.highlightedKey, step) } };
  }

  async function showUsers(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runUsers({
        menu: shell,
        read: listUsers,
        change: (userId, action, body) => {
          if (action === 'deactivate') return deactivateUser(userId, body);
          if (action === 'undo') return undoDeactivation(userId, body);
          if (action === 'clear_second_factor') return clearUserSecondFactor(userId, body);
          return reactivateUser(userId, body);
        },
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function showSessions(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runSessions({
        menu: shell,
        load: async () => {
          const [offices, sessions] = await Promise.all([listOffices(), listActiveSessions()]);
          const timeZone = sessionTimeZone(offices, officeId);
          return {
            timeZone,
            today: todayIn(timeZone, serverNow()),
            sessions,
          };
        },
        end: endSession,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startSecondFactorSetup(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runSecondFactor({
        menu: shell,
        start: startSecondFactor,
        enroll: enrollSecondFactor,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startSetFee(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runSetFee({
        menu: shell,
        load: async () => {
          const [offices, schedules, codes] = await Promise.all([
            listOffices(),
            listFeeSchedules(),
            listProcedureCodes(),
          ]);
          const office = feeOffice(offices, officeId);
          return {
            today: todayIn(office.timezone, serverNow()),
            schedules,
            codes,
          };
        },
        save: setFeeScheduleAmount,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startCreateDhmoPlan(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runCreateDhmoPlan({
        menu: shell,
        load: listFeeSchedules,
        save: createDhmoPlan,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startSetProviderNetwork(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runSetProviderNetwork({
        menu: shell,
        load: listProviderPlanNetworks,
        save: setProviderPlanNetwork,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
      summaryStamp += 1;
      if (estimateView !== null) await openEstimate();
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startSetPracticePolicies(): Promise<void> {
    registrationToast = null;
    try {
      const toast = await runSetPracticePolicies({
        menu: shell,
        load: readPracticePolicies,
        save: setPracticePolicies,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startPracticeExport(): Promise<void> {
    if (exportBusy) return;
    exportBusy = true;
    registrationToast = null;
    closeOtherCards('export');
    stepExport({ type: 'open' });
    const token = exportCard.token;
    try {
      const bundle = await shell.wait(exportPractice({ idempotency_key: newIdempotencyKey() }));
      if (!isLive(exportCard, token)) return;
      stepExport({ type: 'loaded', token, view: bundle });
    } catch (error) {
      const live = isLive(exportCard, token);
      stepExport({ type: 'failed', token });
      if (live) reportFailure(error);
    } finally {
      exportBusy = false;
    }
  }

  function downloadPracticeDictionary(): void {
    const bundle = exportView;
    if (bundle === null) return;
    const blob = new Blob([bundle.dictionary_markdown], { type: 'text/markdown;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = 'dictionary.md';
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
    URL.revokeObjectURL(url);
    showRegistrationToast('Downloaded data dictionary (dictionary.md).');
  }

  function waitlistRowKeys(board: WaitlistBoardPayload): string[] {
    return [
      ...board.offers.map((offer) => `offer:${offer.id}`),
      ...board.entries.map((entry) => `entry:${entry.id}`),
    ];
  }

  function defaultWaitlistHighlight(board: WaitlistBoardPayload, previous: string | null): string | null {
    const keys = waitlistRowKeys(board);
    if (previous !== null && keys.includes(previous)) return previous;
    const active = board.offers.find((offer) => offer.allowed_actions.includes('accept'));
    if (active !== undefined) return `offer:${active.id}`;
    return keys[0] ?? null;
  }

  async function openWaitlist(): Promise<void> {
    registrationToast = null;
    closeOtherCards('waitlist');
    stepWaitlist({ type: 'open' });
    const token = waitlistCard.token;
    try {
      const offices = await listOffices();
      const office = daySheetOffice(offices, officeId);
      const board = await readWaitlist(office.id);
      if (!isLive(waitlistCard, token)) return;
      stepWaitlist({
        type: 'loaded',
        token,
        view: {
          officeId: office.id,
          officeName: office.name,
          board,
          highlightedKey: defaultWaitlistHighlight(board, null),
        },
      });
    } catch (error) {
      const live = isLive(waitlistCard, token);
      stepWaitlist({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  async function refreshWaitlist(): Promise<void> {
    const shown = waitlistView;
    if (shown === null) return;
    stepWaitlist({ type: 'open' });
    const token = waitlistCard.token;
    try {
      const board = await readWaitlist(shown.officeId);
      if (!isLive(waitlistCard, token)) return;
      stepWaitlist({
        type: 'loaded',
        token,
        view: {
          ...shown,
          board,
          highlightedKey: defaultWaitlistHighlight(board, shown.highlightedKey),
        },
      });
    } catch (error) {
      const live = isLive(waitlistCard, token);
      stepWaitlist({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  function moveWaitlistHighlight(delta: number): void {
    const shown = waitlistView;
    if (shown === null) return;
    const keys = waitlistRowKeys(shown.board);
    if (keys.length === 0) return;
    const currentIndex = shown.highlightedKey === null ? -1 : keys.indexOf(shown.highlightedKey);
    const nextIndex = currentIndex < 0 ? 0 : Math.max(0, Math.min(keys.length - 1, currentIndex + delta));
    waitlistCard = {
      ...waitlistCard,
      view: { ...shown, highlightedKey: keys[nextIndex] ?? null },
    };
  }

  function highlightWaitlistKey(key: string): void {
    const shown = waitlistView;
    if (shown === null) return;
    waitlistCard = { ...waitlistCard, view: { ...shown, highlightedKey: key } };
  }

  function highlightedWaitlistOffer(): WaitlistOfferPayload | null {
    const shown = waitlistView;
    if (shown === null || shown.highlightedKey === null || !shown.highlightedKey.startsWith('offer:')) return null;
    const id = shown.highlightedKey.slice('offer:'.length);
    return shown.board.offers.find((offer) => offer.id === id) ?? null;
  }

  function highlightedWaitlistEntry(): WaitlistEntryPayload | null {
    const shown = waitlistView;
    if (shown === null || shown.highlightedKey === null || !shown.highlightedKey.startsWith('entry:')) return null;
    const id = shown.highlightedKey.slice('entry:'.length);
    return shown.board.entries.find((entry) => entry.id === id) ?? null;
  }

  async function startAddWaitlist(): Promise<void> {
    const shown = waitlistView;
    if (shown === null) return;
    registrationToast = null;
    try {
      const added = await runAddWaitlistEntry({
        officeId: shown.officeId,
        current,
        menu: shell,
        providers: () => listOfficeProviders(shown.officeId),
        findPeople: (query, limit) => searchPeople(query, limit),
        add: addWaitlistEntry,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(`Added ${added.patientName} to waitlist`);
      await refreshWaitlist();
    } catch (error) {
      reportFailure(error);
    }
  }

  async function acceptOffer(offer: WaitlistOfferPayload): Promise<void> {
    const shown = waitlistView;
    const posting = beginPost(waitlistCard);
    if (shown === null || posting === null) return;
    waitlistCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      await acceptWaitlistOffer(offer.id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(waitlistCard, token)) return;
      showRegistrationToast(`Booked ${offer.patient_name} from waitlist`);
      formsStamp += 1;
      const board = await readWaitlist(shown.officeId);
      if (!isLive(waitlistCard, token)) return;
      stepWaitlist({
        type: 'settled',
        token,
        view: {
          ...shown,
          board,
          highlightedKey: defaultWaitlistHighlight(board, shown.highlightedKey),
        },
      });
    } catch (error) {
      if (isLive(waitlistCard, token)) reportFailure(error);
    } finally {
      waitlistCard = release(waitlistCard, token);
    }
  }

  async function declineOffer(offer: WaitlistOfferPayload): Promise<void> {
    const shown = waitlistView;
    const posting = beginPost(waitlistCard);
    if (shown === null || posting === null) return;
    waitlistCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      const result = await declineWaitlistOffer(offer.id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(waitlistCard, token)) return;
      showRegistrationToast(
        result.next_offer_id !== null
          ? `Declined offer for ${offer.patient_name} · next waitlist match offered`
          : `Declined offer for ${offer.patient_name}`,
      );
      const board = await readWaitlist(shown.officeId);
      if (!isLive(waitlistCard, token)) return;
      stepWaitlist({
        type: 'settled',
        token,
        view: {
          ...shown,
          board,
          highlightedKey: defaultWaitlistHighlight(board, shown.highlightedKey),
        },
      });
    } catch (error) {
      if (isLive(waitlistCard, token)) reportFailure(error);
    } finally {
      waitlistCard = release(waitlistCard, token);
    }
  }

  async function removeWaitlistItem(entry: WaitlistEntryPayload): Promise<void> {
    const shown = waitlistView;
    const posting = beginPost(waitlistCard);
    if (shown === null || posting === null) return;
    waitlistCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      await removeWaitlistEntry(entry.id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(waitlistCard, token)) return;
      showRegistrationToast(`Removed ${entry.patient_name} from waitlist`);
      const board = await readWaitlist(shown.officeId);
      if (!isLive(waitlistCard, token)) return;
      stepWaitlist({
        type: 'settled',
        token,
        view: {
          ...shown,
          board,
          highlightedKey: defaultWaitlistHighlight(board, shown.highlightedKey),
        },
      });
    } catch (error) {
      if (isLive(waitlistCard, token)) reportFailure(error);
    } finally {
      waitlistCard = release(waitlistCard, token);
    }
  }

  async function startSetOnlineBookingRule(): Promise<void> {
    registrationToast = null;
    try {
      const offices = await listOffices();
      const office = daySheetOffice(offices, officeId);
      const toast = await runSetOnlineBookingRule({
        officeId: office.id,
        menu: shell,
        appointmentTypes: () => listAppointmentTypes(office.id),
        rules: () => readOnlineBookingRules(office.id),
        save: setOnlineBookingRule,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(toast);
    } catch (error) {
      reportFailure(error);
    }
  }

  function defaultIntakeHighlight(
    requests: readonly WebIntakeRequestPayload[],
    previous: string | null,
  ): string | null {
    if (previous !== null && requests.some((row) => row.id === previous)) return previous;
    return requests[0]?.id ?? null;
  }

  async function openIntakeRequests(): Promise<void> {
    registrationToast = null;
    closeOtherCards('intakeRequests');
    stepIntakeRequests({ type: 'open' });
    const token = intakeRequestsCard.token;
    try {
      const offices = await listOffices();
      const office = daySheetOffice(offices, officeId);
      const requests = await readWebIntakeRequests(office.id);
      if (!isLive(intakeRequestsCard, token)) return;
      stepIntakeRequests({
        type: 'loaded',
        token,
        view: {
          officeId: office.id,
          officeName: office.name,
          timeZone: office.timezone,
          requests,
          highlightedId: defaultIntakeHighlight(requests, null),
        },
      });
    } catch (error) {
      const live = isLive(intakeRequestsCard, token);
      stepIntakeRequests({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  function moveIntakeHighlight(delta: number): void {
    const shown = intakeRequestsView;
    if (shown === null || shown.requests.length === 0) return;
    const currentIndex =
      shown.highlightedId === null
        ? -1
        : shown.requests.findIndex((row) => row.id === shown.highlightedId);
    const nextIndex =
      currentIndex < 0
        ? 0
        : Math.max(0, Math.min(shown.requests.length - 1, currentIndex + delta));
    intakeRequestsCard = {
      ...intakeRequestsCard,
      view: { ...shown, highlightedId: shown.requests[nextIndex]?.id ?? null },
    };
  }

  function highlightIntakeId(id: string): void {
    const shown = intakeRequestsView;
    if (shown === null) return;
    intakeRequestsCard = { ...intakeRequestsCard, view: { ...shown, highlightedId: id } };
  }

  function highlightedIntakeRequest(): WebIntakeRequestPayload | null {
    const shown = intakeRequestsView;
    if (shown === null || shown.highlightedId === null) return null;
    return shown.requests.find((row) => row.id === shown.highlightedId) ?? null;
  }

  async function acceptIntakeItem(item: WebIntakeRequestPayload): Promise<void> {
    const shown = intakeRequestsView;
    const posting = beginPost(intakeRequestsCard);
    if (shown === null || posting === null) return;
    intakeRequestsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      const today = todayIn(shown.timeZone, serverNow());
      const through = shiftDate(today, 14);
      const { accepted, slot } = await runAcceptWebIntakeRequest({
        request: item,
        menu: shell,
        openings: () => readWebIntakeRequestOpenings(item.id, today, through),
        accept: acceptWebIntakeRequest,
        newKey: newIdempotencyKey,
      });
      if (!isLive(intakeRequestsCard, token)) return;
      const fullName = `${item.first_name} ${item.last_name}`;
      const bookedVisit = {
        appointmentId: accepted.appointment_id,
        officeId: shown.officeId,
        date: slot.starts_local.slice(0, 10),
      };
      setCurrent({
        patientId: accepted.patient_id,
        chartId: accepted.chart_id,
        name: fullName,
        chartNumber: null,
        nextVisit: bookedVisit,
      });
      closeIntakeRequests();
      formsStamp += 1;
      requestIntent({
        type: 'next_visit',
        visit: bookedVisit,
      });
      showRegistrationToast(
        `Accepted ${fullName} · booked ${slot.appointment_type_name} with ${slot.provider_name}`,
      );
    } catch (error) {
      if (isLive(intakeRequestsCard, token)) reportFailure(error);
    } finally {
      intakeRequestsCard = release(intakeRequestsCard, token);
    }
  }

  async function declineIntakeItem(item: WebIntakeRequestPayload): Promise<void> {
    const shown = intakeRequestsView;
    const posting = beginPost(intakeRequestsCard);
    if (shown === null || posting === null) return;
    intakeRequestsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      await declineWebIntakeRequest(item.id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(intakeRequestsCard, token)) return;
      showRegistrationToast(`Declined intake request for ${item.first_name} ${item.last_name}`);
      const requests = await readWebIntakeRequests(shown.officeId);
      if (!isLive(intakeRequestsCard, token)) return;
      stepIntakeRequests({
        type: 'settled',
        token,
        view: {
          ...shown,
          requests,
          highlightedId: defaultIntakeHighlight(requests, shown.highlightedId),
        },
      });
    } catch (error) {
      if (isLive(intakeRequestsCard, token)) reportFailure(error);
    } finally {
      intakeRequestsCard = release(intakeRequestsCard, token);
    }
  }

  async function startSetIdleLock(): Promise<void> {
    registrationToast = null;
    try {
      const saved = await runSetIdleLock({
        menu: shell,
        save: setIdleLockMinutes,
        newKey: newIdempotencyKey,
      });
      idleLockMinutes = saved.idle_lock_minutes;
      idleWatcher?.setMinutes(idleLockMinutes);
      showRegistrationToast(idleLockToast(idleLockMinutes));
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startSetOfficeBilling(): Promise<void> {
    registrationToast = null;
    try {
      const saved = await runSetOfficeBilling({
        menu: shell,
        offices: listOffices,
        read: readOfficeBillingConfig,
        feeSchedules: listFeeSchedules,
        save: setOfficeBillingConfig,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(officeBillingToast(saved));
    } catch (error) {
      reportFailure(error);
    }
  }

  async function loadMorningHuddle(day?: string): Promise<boolean> {
    registrationToast = null;
    closeOtherCards('huddle');
    stepHuddle({ type: 'open' });
    const token = huddleCard.token;
    try {
      const office = daySheetOffice(await listOffices(), officeId);
      const huddle = await readMorningHuddle(office.id, day);
      if (!isLive(huddleCard, token)) return false;
      stepHuddle({
        type: 'loaded',
        token,
        view: { huddle, timeZone: office.timezone },
      });
      return true;
    } catch (error) {
      const live = isLive(huddleCard, token);
      stepHuddle({ type: 'failed', token });
      if (live) reportFailure(error);
      return false;
    }
  }

  async function chooseHuddleDay(): Promise<void> {
    const view = huddleView;
    if (view === null) return;
    registrationToast = null;
    try {
      await Promise.resolve();
      const day = await shell.typed('Day', { kind: 'date', today: todayIn(view.timeZone, serverNow()) });
      if (huddleView === null) return;
      await loadMorningHuddle(day);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function openHuddlePatient(patientId: string): Promise<void> {
    closeHuddle();
    try {
      const read = await readPatient(patientId);
      adopt(patientFromRead(read));
      await openPatientCard();
    } catch (error) {
      reportFailure(error);
    }
  }

  const GOALS_PERIOD_OPTIONS = [
    { id: 'last_6_months', label: 'Last 6 months', key: '6', glyph: 'calendar' as const },
    { id: 'last_12_months', label: 'Last 12 months', key: '2', glyph: 'calendar' as const },
    { id: 'this_quarter', label: 'This quarter', key: 'q', glyph: 'calendar' as const },
    { id: 'last_quarter', label: 'Last quarter', key: 'u', glyph: 'calendar' as const },
    { id: 'trailing_90_days', label: 'Trailing 90 days', key: '9', glyph: 'calendar' as const },
    { id: 'this_month', label: 'This month', key: 'm', glyph: 'calendar' as const },
    { id: 'last_month', label: 'Last month', key: 'l', glyph: 'calendar' as const },
    { id: 'this_year', label: 'This year', key: 'y', glyph: 'calendar' as const },
    { id: 'last_year', label: 'Last year', key: 'a', glyph: 'calendar' as const },
  ];

  async function loadPracticeGoalsTrends(period?: string, scopeOffice?: string | null): Promise<boolean> {
    const wantedPeriod = period ?? goalsPeriod ?? 'last_6_months';
    const wantedOffice = scopeOffice === undefined ? goalsOfficeId : scopeOffice;
    goalsPeriod = wantedPeriod;
    goalsOfficeId = wantedOffice;
    const token = ++goalsRequestToken;
    goalsLoading = true;
    goalsError = null;
    try {
      const offices = await listOffices();
      knownOffices = offices;
      const trends = await readPracticeScorecardTrends({
        period: wantedPeriod,
        office_id: wantedOffice ?? undefined,
      });
      if (token !== goalsRequestToken) return false;
      goalsTrends = trends;
      return true;
    } catch (error) {
      if (token !== goalsRequestToken) return false;
      if (error instanceof ApiError && error.status === 401) {
        handle401(error);
        return false;
      }
      goalsError = failureText(error);
      return false;
    } finally {
      if (token === goalsRequestToken) goalsLoading = false;
    }
  }

  function enterGoals(period?: string, scopeOffice?: string | null, push = true): void {
    if (!holds('report.production')) {
      screen = 'day-book';
      writeRoute(false);
      showRegistrationToast(needsPermission('report.production'));
      return;
    }
    registrationToast = null;
    closeOtherCards('huddle');
    closeHuddle();
    closePerioHistory();
    chartHistory = [];
    chartId = null;
    screen = 'goals';
    writeRoute(push);
    void loadPracticeGoalsTrends(period ?? goalsPeriod, scopeOffice);
  }

  function leaveGoals(push = true): void {
    if (screen !== 'goals') return;
    screen = 'day-book';
    writeRoute(push);
  }

  async function chooseGoalsPeriod(): Promise<void> {
    if (screen !== 'goals') return;
    registrationToast = null;
    try {
      const picked = await shell.select(GOALS_PERIOD_OPTIONS, { prompt: 'Practice analytics period' });
      if (typeof picked !== 'string' || screen !== 'goals') return;
      await loadPracticeGoalsTrends(picked, goalsOfficeId);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function saveGoalsInline(body: SetAnalyticsGoalsRequest): Promise<void> {
    await setAnalyticsGoals(body);
    showRegistrationToast(analyticsGoalsToast());
    await loadPracticeGoalsTrends(goalsPeriod, goalsOfficeId);
  }

  async function startSetAnalyticsGoals(): Promise<void> {
    registrationToast = null;
    try {
      await runSetAnalyticsGoals({
        menu: shell,
        read: readAnalyticsGoals,
        save: setAnalyticsGoals,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(analyticsGoalsToast());
      if (screen === 'goals') {
        await loadPracticeGoalsTrends(goalsPeriod, goalsOfficeId);
      }
    } catch (error) {
      if (error instanceof AnalyticsGoalsStopped) {
        showRegistrationToast(error.message);
      } else {
        reportFailure(error);
      }
    }
  }

  function defaultApiClientHighlight(clients: readonly ApiClientPayload[], previous: string | null): string | null {
    if (previous !== null && clients.some((client) => client.id === previous)) return previous;
    return clients[0]?.id ?? null;
  }

  async function openApiClients(): Promise<void> {
    registrationToast = null;
    closeOtherCards('apiClients');
    stepApiClients({ type: 'open' });
    const token = apiClientsCard.token;
    try {
      const [clients, tls] = await Promise.all([
        listApiClients(),
        readTlsStatus().catch(() => null),
      ]);
      if (!isLive(apiClientsCard, token)) return;
      stepApiClients({
        type: 'loaded',
        token,
        view: {
          clients,
          tls,
          highlightedId: defaultApiClientHighlight(clients, null),
          created: null,
        },
      });
    } catch (error) {
      const live = isLive(apiClientsCard, token);
      stepApiClients({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  async function refreshApiClients(created: CreatedApiClientPayload | null = null): Promise<void> {
    const shown = apiClientsView;
    if (shown === null) return;
    stepApiClients({ type: 'open' });
    const token = apiClientsCard.token;
    try {
      const clients = await listApiClients();
      if (!isLive(apiClientsCard, token)) return;
      stepApiClients({
        type: 'loaded',
        token,
        view: {
          clients,
          tls: shown.tls,
          highlightedId: created?.id ?? defaultApiClientHighlight(clients, shown.highlightedId),
          created: created ?? shown.created,
        },
      });
    } catch (error) {
      const live = isLive(apiClientsCard, token);
      stepApiClients({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  function highlightApiClient(id: string): void {
    const shown = apiClientsView;
    if (shown === null) return;
    apiClientsCard = {
      ...apiClientsCard,
      view: { ...shown, highlightedId: id },
    };
  }

  function moveApiClientHighlight(delta: number): void {
    const shown = apiClientsView;
    if (shown === null || shown.clients.length === 0) return;
    const index = shown.clients.findIndex((client) => client.id === shown.highlightedId);
    const next = index < 0 ? 0 : Math.max(0, Math.min(shown.clients.length - 1, index + delta));
    highlightApiClient(shown.clients[next].id);
  }

  function highlightedApiClient(): ApiClientPayload | null {
    const shown = apiClientsView;
    if (shown === null) return null;
    return shown.clients.find((client) => client.id === shown.highlightedId) ?? shown.clients[0] ?? null;
  }

  async function startCreateApiClient(): Promise<void> {
    if (apiClientsView === null || !canPost(apiClientsCard)) return;
    registrationToast = null;
    try {
      const created = await runCreateApiClient({
        menu: shell,
        create: createApiClient,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(`Created API client ${created.name}`);
      await refreshApiClients(created);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function startCreateAiAssistant(): Promise<void> {
    if (apiClientsView === null || !canPost(apiClientsCard)) return;
    registrationToast = null;
    try {
      const created = await runCreateAiAssistantClient({
        menu: shell,
        create: createApiClient,
        newKey: newIdempotencyKey,
      });
      showRegistrationToast(`Created AI assistant ${created.name}`);
      await refreshApiClients(created);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function revokeSelectedApiClient(client: ApiClientPayload): Promise<void> {
    const shown = apiClientsView;
    if (shown === null || client.revoked_at !== null) return;
    const posting = beginPost(apiClientsCard);
    if (posting === null) return;
    apiClientsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      await revokeApiClient(client.id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(apiClientsCard, token)) return;
      showRegistrationToast(`Revoked API client ${client.name}`);
      const clients = await listApiClients();
      if (!isLive(apiClientsCard, token)) return;
      stepApiClients({
        type: 'settled',
        token,
        view: {
          clients,
          tls: shown.tls,
          highlightedId: defaultApiClientHighlight(clients, shown.highlightedId),
          created: shown.created?.id === client.id ? null : shown.created,
        },
      });
    } catch (error) {
      if (isLive(apiClientsCard, token)) reportFailure(error);
    } finally {
      apiClientsCard = release(apiClientsCard, token);
    }
  }

  function defaultIntegrationHighlight(
    items: readonly IntegrationPayload[],
    previous: string | null,
  ): string | null {
    if (previous !== null && items.some((item) => item.id === previous)) return previous;
    const failing = items.find((item) => item.allowed_actions.includes('rerun'));
    return failing?.id ?? items[0]?.id ?? null;
  }

  async function openIntegrations(): Promise<void> {
    registrationToast = null;
    closeOtherCards('integrations');
    stepIntegrations({ type: 'open' });
    const token = integrationsCard.token;
    try {
      const [items, outboundMessaging] = await Promise.all([
        listIntegrations(),
        readOutboundMessagingPause().catch(() => null),
      ]);
      if (!isLive(integrationsCard, token)) return;
      stepIntegrations({
        type: 'loaded',
        token,
        view: {
          integrations: items,
          outboundMessaging,
          highlightedId: defaultIntegrationHighlight(items, null),
        },
      });
    } catch (error) {
      const live = isLive(integrationsCard, token);
      stepIntegrations({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  function highlightIntegration(id: string): void {
    const shown = integrationsView;
    if (shown === null) return;
    integrationsCard = {
      ...integrationsCard,
      view: { ...shown, highlightedId: id },
    };
  }

  function moveIntegrationHighlight(delta: number): void {
    const shown = integrationsView;
    if (shown === null || shown.integrations.length === 0) return;
    const index = shown.integrations.findIndex((item) => item.id === shown.highlightedId);
    const next = index < 0 ? 0 : Math.max(0, Math.min(shown.integrations.length - 1, index + delta));
    highlightIntegration(shown.integrations[next].id);
  }

  function highlightedIntegration(): IntegrationPayload | null {
    const shown = integrationsView;
    if (shown === null) return null;
    return shown.integrations.find((item) => item.id === shown.highlightedId) ?? shown.integrations[0] ?? null;
  }

  async function rerunSelectedIntegration(item: IntegrationPayload): Promise<void> {
    const shown = integrationsView;
    if (shown === null) return;
    if (!item.allowed_actions.includes('rerun')) {
      showRegistrationToast(`${item.name} has no failed sync to re-run.`);
      return;
    }
    const posting = beginPost(integrationsCard);
    if (posting === null) return;
    integrationsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      const result = await rerunIntegration(item.id, { idempotency_key: newIdempotencyKey() });
      if (!isLive(integrationsCard, token)) return;
      const word = result.rerun_count === 1 ? 'record' : 'records';
      showRegistrationToast(`Re-ran ${result.rerun_count} unsynced ${word} for ${item.name}`);
      const items = await listIntegrations();
      if (!isLive(integrationsCard, token)) return;
      stepIntegrations({
        type: 'settled',
        token,
        view: {
          integrations: items,
          outboundMessaging: shown.outboundMessaging,
          highlightedId: defaultIntegrationHighlight(items, shown.highlightedId),
        },
      });
    } catch (error) {
      if (isLive(integrationsCard, token)) reportFailure(error);
    } finally {
      integrationsCard = release(integrationsCard, token);
    }
  }

  async function togglePauseSelectedIntegration(item: IntegrationPayload): Promise<void> {
    const shown = integrationsView;
    if (shown === null) return;
    const posting = beginPost(integrationsCard);
    if (posting === null) return;
    integrationsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      if (item.allowed_actions.includes('pause')) {
        await pauseIntegration(item.id, { idempotency_key: newIdempotencyKey() });
        if (!isLive(integrationsCard, token)) return;
        showRegistrationToast(`Paused ${item.name}`);
      } else if (item.allowed_actions.includes('resume')) {
        await resumeIntegration(item.id, { idempotency_key: newIdempotencyKey() });
        if (!isLive(integrationsCard, token)) return;
        showRegistrationToast(`Resumed ${item.name}`);
      }
      const items = await listIntegrations();
      if (!isLive(integrationsCard, token)) return;
      stepIntegrations({
        type: 'settled',
        token,
        view: {
          integrations: items,
          outboundMessaging: shown.outboundMessaging,
          highlightedId: defaultIntegrationHighlight(items, shown.highlightedId),
        },
      });
    } catch (error) {
      if (isLive(integrationsCard, token)) reportFailure(error);
    } finally {
      integrationsCard = release(integrationsCard, token);
    }
  }

  async function toggleOutboundMessagingPause(paused: boolean): Promise<void> {
    const shown = integrationsView;
    if (shown === null) return;
    const posting = beginPost(integrationsCard);
    if (posting === null) return;
    integrationsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      const outboundMessaging = await setOutboundMessagingPause({
        idempotency_key: newIdempotencyKey(),
        paused,
        reason: paused ? 'Paused from Integrations' : null,
        dedup_window_minutes: null,
      });
      if (!isLive(integrationsCard, token)) return;
      showRegistrationToast(
        outboundMessaging.paused
          ? 'Paused outbound patient messaging'
          : 'Resumed outbound patient messaging',
      );
      stepIntegrations({
        type: 'settled',
        token,
        view: {
          ...shown,
          outboundMessaging,
        },
      });
    } catch (error) {
      if (isLive(integrationsCard, token)) reportFailure(error);
    } finally {
      integrationsCard = release(integrationsCard, token);
    }
  }

  async function exportSupportDiagnostics(): Promise<void> {
    registrationToast = null;
    try {
      const bundle = await readDiagnosticsSnapshot('json');
      const blob = new Blob([bundle.text], { type: bundle.mime });
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement('a');
      anchor.href = url;
      anchor.download = bundle.filename;
      document.body.append(anchor);
      anchor.click();
      anchor.remove();
      URL.revokeObjectURL(url);
      showRegistrationToast('Exported non-PHI support diagnostics snapshot.');
    } catch (error) {
      reportFailure(error);
    }
  }

  async function loadWorkflowsSnapshot(
    existing?: WorkflowsView | null,
  ): Promise<WorkflowsView> {
    const [overview, runs, approvals] = await Promise.all([
      listWorkflowRules(),
      listWorkflowRuns({ limit: 50 }),
      listWorkflowApprovals(false),
    ]);
    return {
      globalStatus: overview.global_status,
      rules: overview.rules,
      runs,
      approvals,
      preview: existing?.preview ?? null,
      previewError: existing?.previewError ?? null,
      versionsByRule: existing?.versionsByRule ?? {},
      exportedPack: existing?.exportedPack ?? null,
      importPreview: existing?.importPreview ?? null,
      importResult: existing?.importResult ?? null,
    };
  }

  async function openWorkflows(): Promise<void> {
    registrationToast = null;
    closeOtherCards('workflows');
    stepWorkflows({ type: 'open' });
    const token = workflowsCard.token;
    try {
      const view = await loadWorkflowsSnapshot(null);
      if (!isLive(workflowsCard, token)) return;
      stepWorkflows({ type: 'loaded', token, view });
    } catch (error) {
      const live = isLive(workflowsCard, token);
      stepWorkflows({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  async function refreshWorkflowsView(): Promise<void> {
    const shown = workflowsView;
    if (shown === null) return;
    const posting = beginPost(workflowsCard);
    if (posting === null) return;
    workflowsCard = posting;
    const token = posting.token;
    try {
      const view = await loadWorkflowsSnapshot(shown);
      if (!isLive(workflowsCard, token)) return;
      stepWorkflows({ type: 'settled', token, view });
    } catch (error) {
      if (isLive(workflowsCard, token)) reportFailure(error);
    } finally {
      workflowsCard = release(workflowsCard, token);
    }
  }

  async function runWorkflowMutation(
    work: (shown: WorkflowsView) => Promise<Partial<WorkflowsView> | void>,
    toast?: string,
  ): Promise<void> {
    const shown = workflowsView;
    if (shown === null) return;
    const posting = beginPost(workflowsCard);
    if (posting === null) return;
    workflowsCard = posting;
    const token = posting.token;
    registrationToast = null;
    try {
      const patch = await work(shown);
      if (!isLive(workflowsCard, token)) return;
      const base = await loadWorkflowsSnapshot(shown);
      if (!isLive(workflowsCard, token)) return;
      stepWorkflows({ type: 'settled', token, view: { ...base, ...(patch ?? {}) } });
      if (toast) showRegistrationToast(toast);
    } catch (error) {
      if (isLive(workflowsCard, token)) reportFailure(error);
    } finally {
      workflowsCard = release(workflowsCard, token);
    }
  }

  async function runPreviewWorkflowRule(spec: WorkflowRuleSpec): Promise<void> {
    const shown = workflowsView;
    if (shown === null) return;
    const posting = beginPost(workflowsCard);
    if (posting === null) return;
    workflowsCard = posting;
    const token = posting.token;
    try {
      const result = await previewWorkflowRule({ spec, office_id: officeId, sample_limit: 10 });
      if (!isLive(workflowsCard, token)) return;
      stepWorkflows({
        type: 'settled',
        token,
        view: { ...shown, preview: result, previewError: null },
      });
    } catch (error) {
      if (isLive(workflowsCard, token)) {
        stepWorkflows({
          type: 'settled',
          token,
          view: { ...shown, preview: null, previewError: failureText(error) },
        });
      }
    } finally {
      workflowsCard = release(workflowsCard, token);
    }
  }

  async function loadVersionsForRule(ruleId: string): Promise<void> {
    const shown = workflowsView;
    if (shown === null) return;
    try {
      const versions = await listWorkflowRuleVersions(ruleId);
      if (workflowsView === null) return;
      workflowsCard = {
        ...workflowsCard,
        view: {
          ...workflowsView,
          versionsByRule: { ...workflowsView.versionsByRule, [ruleId]: versions },
        },
      };
    } catch (error) {
      reportFailure(error);
    }
  }

  function holdKeysForWorkflows(event: KeyboardEvent): void {
    const target = event.target as HTMLElement | null;
    const inField =
      target !== null &&
      (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.tagName === 'SELECT');
    if (event.key === 'Escape') {
      event.preventDefault();
      if (!isPosting(workflowsCard)) closeWorkflows();
      return;
    }
    if (inField) return;
  }

  async function depositFunds(): Promise<void> {
    if (dayEndBusy) return;
    dayEndBusy = true;
    registrationToast = null;
    const wantedOffice = officeId;
    try {
      const office = daySheetOffice(await shell.wait(listOffices()), wantedOffice);
      const sheet = await shell.wait(readDaySheet(office.id));
      if (wantedOffice !== officeId) return;
      const sent = await runDeposit({ menu: shell, sheet, deposit: postDeposit, newKey: newIdempotencyKey });
      const refreshed = await refreshOpenDaySheet();
      const confirmation = depositPosted(sent.amount_cents, sent.kind);
      showRegistrationToast(refreshed ? confirmation : withNotRefreshed(confirmation));
    } catch (error) {
      reportFailure(error);
    } finally {
      dayEndBusy = false;
    }
  }

  async function openReportNamed(name: string): Promise<void> {
    registrationToast = null;
    try {
      const entry = (await shell.wait(readReportIndex())).find((candidate) => candidate.name === name);
      if (entry === undefined) {
        showRegistrationToast('That report is not available to you.');
        return;
      }
      const request = openingRequest(entry, current?.patientId ?? null);
      if ('message' in request) showRegistrationToast(request.message);
      else await loadReport(request, null, entry);
    } catch (error) {
      reportFailure(error);
    }
  }

  async function reopenBooks(): Promise<void> {
    if (dayEndBusy) return;
    dayEndBusy = true;
    registrationToast = null;
    try {
      const home = daySheetOffice(await shell.wait(listOffices()), officeId);
      const through = await runReopen({ menu: shell, today: todayIn(home.timezone, serverNow()), reopen: reopenPeriod, newKey: newIdempotencyKey });
      const refreshed = await refreshOpenDaySheet();
      const confirmation = booksReopened(through);
      showRegistrationToast(refreshed ? confirmation : withNotRefreshed(confirmation));
    } catch (error) {
      reportFailure(error);
    } finally {
      dayEndBusy = false;
    }
  }

  async function closeBooks(): Promise<void> {
    if (dayEndBusy) return;
    dayEndBusy = true;
    registrationToast = null;
    const wantedOffice = officeId;
    let followUp: CloseFollowUp | null = null;
    try {
      const offices = await shell.wait(listOffices());
      const home = daySheetOffice(offices, wantedOffice);
      const read = async (day: string): Promise<CloseRead> => {
        const sheets = await Promise.all(
          offices.map(async (office) => {
            try {
              return { office: office.name, sheet: await readDaySheet(office.id, day) };
            } catch (error) {
              if (error instanceof ApiError && error.status === 403) return { office: office.name, sheet: null };
              throw error;
            }
          }),
        );
        return {
          closedThrough: sheets.find((entry) => entry.sheet !== null)?.sheet?.closed_through,
          offices: sheets.map((entry) => ({ office: entry.office, undepositedCents: entry.sheet?.undeposited_cents ?? null })),
        };
      };
      const officeName = (id: string): string => offices.find((office) => office.id === id)?.name ?? id;
      const result = await runClosePeriod({ menu: shell, today: todayIn(home.timezone, serverNow()), read, close: closePeriod, officeName, newKey: newIdempotencyKey });
      if ('opens' in result) followUp = result.opens;
      else {
        const refreshed = await refreshOpenDaySheet();
        const confirmation = booksClosed(result.closed);
        showRegistrationToast(refreshed ? confirmation : withNotRefreshed(confirmation));
      }
    } catch (error) {
      reportFailure(error);
    } finally {
      dayEndBusy = false;
    }
    if (followUp === 'deposit') void depositFunds();
    else if (followUp !== null) void openReportNamed(followUp);
  }

  async function startImportRemittance(): Promise<void> {
    if (dayEndBusy) return;
    dayEndBusy = true;
    registrationToast = null;
    try {
      const office = claimsOffice(await shell.wait(listOffices()), shell.ctx().officeId ?? null);
      await runImportRemittance({
        menu: shell,
        today: todayIn(office.timezone, serverNow()),
        read: (body) => shell.wait(importRemittance(body)),
        postEob,
        deny: denyClaim,
        recordPredetermination,
        posted: showRegistrationToast,
      });
    } catch (error) {
      reportFailure(error);
    } finally {
      dayEndBusy = false;
    }
  }

  function setMenu(next: MenuContribution | null): void {
    contribution = next;
    heldForLoad = [];
    if (next === null) shell.close();
  }

  const rootTitle = $derived(shell.rootTitle());
  const pasting = $derived(overlay.type === 'menu' && overlay.stack[overlay.stack.length - 1]?.paste === true);
  const typedInput = $derived(screen === 'chart' || pasting);
  const privacy = $derived(privacyOn);

  const menuView = $derived.by(() => {
    if (overlay.type !== 'menu') return null;
    return menuScreen(activeRegistry, overlay, shell.ctx(), shell.handlers(), rootTitle, altHeld);
  });

  const keyItems = $derived(overlay.type === 'keys' ? shell.keyItems(overlay.filter) : []);
  let keyHintsOpen = $state(false);

  const activeKeyHints = $derived.by(() => {
    if (!keyHintsOpen) return null;
    const ctx = shell.ctx();
    const handlers = shell.handlers();
    const rootRows = menuRowsOf(activeRegistry, '', ctx, handlers);
    const perioTab =
      screen === 'chart' &&
      typeof document !== 'undefined' &&
      document.querySelector('[data-testid="quick-line"]')?.getAttribute('data-perio') === 'true';
    const currentScreen: 'schedule' | 'chart' | 'home' =
      screen === 'chart' ? 'chart' : ctx.screen === 'home' ? 'home' : 'schedule';
    return buildViewKeyHints({
      card,
      screen: currentScreen,
      perioTab,
      menuOpen: menuView !== null,
      menuTitle: menuView?.title ?? '',
      menuRows: menuView?.rows ?? [],
      rootRows,
      platform: onApplePlatform() ? 'mac' : 'other',
    });
  });

  function chooseKeyHint(item: KeyHintItem): void {
    keyHintsOpen = false;
    if (item.route !== undefined) shell.summon(item.route);
  }
  const keyGroups = $derived(groupKeybindings(keyItems));
  const keyHighlight = $derived(
    overlay.type === 'keys' ? (keyItems[Math.min(overlay.index ?? 0, keyItems.length - 1)]?.id ?? null) : null,
  );

  const barContent = $derived(commandContent ?? (screen === 'day-book' ? echoContent : null));

  function providerNamed(name: string | undefined): Provider | undefined {
    const providers = shell.handlers().provider;
    if (name === undefined || !Object.hasOwn(providers, name)) return undefined;
    return providers[name];
  }

  const openKey = $derived.by(() => {
    if (overlay.type !== 'menu') return providerOpenKey({ open: false, stack: [] });
    const frame = overlay.stack[overlay.stack.length - 1];
    const name = frame === undefined ? undefined : activeRegistry[frame.menuId]?.provider;
    return providerOpenKey({ open: true, stack: overlay.stack, provider: providerNamed(name) });
  });

  const providerQueryKey = $derived.by(() => {
    if (overlay.type !== 'menu') return '';
    const frame = overlay.stack[overlay.stack.length - 1];
    if (frame === undefined || frame.step !== undefined) return '';
    const provider = providerNamed(activeRegistry[frame.menuId]?.provider);
    if (provider === undefined || provider.keystroke !== true) return '';
    return frame.menuId + '\n' + frame.filter;
  });

  function openProviderSnapshot(): { menuId: string; volatile: boolean; fn: Provider } | null {
    if (overlay.type !== 'menu') return null;
    const frame = overlay.stack[overlay.stack.length - 1];
    if (frame === undefined) return null;
    const provider = providerNamed(activeRegistry[frame.menuId]?.provider);
    if (provider === undefined || provider.keystroke === true) return null;
    return { menuId: frame.menuId, volatile: provider.volatile === true, fn: provider };
  }

  const keystrokeSearch = createKeystrokeSearch<readonly Row[]>({
    now: () => Date.now(),
    later(ms, run) {
      searchTimer = setTimeout(run, ms);
    },
    cancel() {
      if (searchTimer !== undefined) clearTimeout(searchTimer);
      searchTimer = undefined;
    },
    load(query, generation) {
      const target = keystrokeTarget;
      if (target === null) return;
      const provider = providerNamed(target.name);
      if (provider === undefined) return;
      const menuId = target.menuId;
      void Promise.resolve()
        .then(() => provider(shell.ctx(), query))
        .then(
          (items) => {
            keystrokeSearch.receive(generation, providerRows(menuId, items));
          },
          () => {
            keystrokeSearch.receive(generation, providerFailureRows(menuId, query));
          },
        );
    },
    apply(_generation, rows) {
      const target = keystrokeTarget;
      if (target === null || overlay.type !== 'menu') return;
      const frame = overlay.stack[overlay.stack.length - 1];
      if (frame?.menuId !== target.menuId) return;
      overlay = supplyProviderRows(overlay, rows);
      const enter = heldFindEnter;
      heldFindEnter = false;
      if (enter && !providerFailed(rows)) shell.press('Enter');
    },
  });

  $effect(() => {
    const key = openKey;
    if (key === 'closed') {
      providerCache.clear();
      return;
    }
    if (!key.startsWith('volatile:') && !key.startsWith('once:')) return;
    const snapshot = untrack(() => openProviderSnapshot());
    if (snapshot === null) return;
    const loaded = providerCache.has(snapshot.menuId);
    const action = planProviderFetch({
      volatile: snapshot.volatile,
      loaded,
    });
    if (action !== 'run') {
      const cached = providerCache.get(snapshot.menuId);
      if (cached === undefined) return;
      const current = untrack(() => overlay);
      if (current.type !== 'menu') return;
      const frame = current.stack[current.stack.length - 1];
      if (frame?.menuId !== snapshot.menuId || frame.provided !== undefined) return;
      overlay = supplyProviderRows(current, cached);
      return;
    }
    const generation = ++providerGeneration;
    const menuId = snapshot.menuId;
    const ctx = untrack(() => shell.ctx());
    void Promise.resolve()
      .then(() => snapshot.fn(ctx, ''))
      .then(
        (items) => {
          if (generation !== providerGeneration) return;
          const listed = providerRows(menuId, items);
          if (!snapshot.volatile) providerCache.set(menuId, listed);
          if (overlay.type !== 'menu') return;
          const frame = overlay.stack[overlay.stack.length - 1];
          if (frame?.menuId !== menuId) return;
          overlay = supplyProviderRows(overlay, listed);
        },
        () => {
          if (generation !== providerGeneration) return;
          if (overlay.type !== 'menu') return;
          const frame = overlay.stack[overlay.stack.length - 1];
          if (frame === undefined || frame.menuId !== menuId) return;
          overlay = supplyProviderRows(overlay, providerFailureRows(menuId, frame.filter));
        },
      );
  });

  $effect(() => {
    const key = providerQueryKey;
    const namesHidden = privacy;
    if (key === '') {
      if (keystrokeTarget !== null) keystrokeSearch.reset();
      keystrokeTarget = null;
      return;
    }
    const split = key.indexOf('\n');
    const menuId = key.slice(0, split);
    const query = key.slice(split + 1);
    const name = activeRegistry[menuId]?.provider;
    if (name === undefined) {
      if (keystrokeTarget !== null) keystrokeSearch.reset();
      keystrokeTarget = null;
      return;
    }
    if (
      keystrokeTarget !== null &&
      (keystrokeTarget.menuId !== menuId || keystrokeTarget.privacy !== namesHidden)
    ) {
      keystrokeSearch.reset();
    }
    keystrokeTarget = { menuId, name, privacy: namesHidden };
    keystrokeSearch.note(query);
    return () => {
      if (searchTimer !== undefined) clearTimeout(searchTimer);
      searchTimer = undefined;
    };
  });

  function menuField(target: EventTarget | null): boolean {
    return target instanceof HTMLInputElement && target.dataset.testid === 'menu-filter';
  }

  function onMenuKey(event: KeyboardEvent): void {
    const frame = overlay.type === 'menu' ? overlay.stack[overlay.stack.length - 1] : undefined;
    const inputting = frame?.step === 'input';
    const field = menuField(event.target);
    if (fieldKind(event.target) === 'text' && !field) return;
    if (typedInput && inputting && field && event.key !== 'Enter' && event.key !== 'Escape') return;
    if (event.key === 'Escape' && inputting && (frame?.prompt ?? '').includes('entered in error')) {
      event.preventDefault();
      shell.cancelPrompt();
      return;
    }
    if (typedInput) event.preventDefault();
    if (
      event.key === 'Enter' &&
      providerQueryKey !== '' &&
      keystrokeSearch.pending() &&
      overlay.type === 'menu' &&
      !enterHasRow(overlay, activeRegistry, shell.ctx(), shell.handlers())
    ) {
      event.preventDefault();
      heldFindEnter = true;
      return;
    }
    heldFindEnter = false;
    if (
      field &&
      !(typedInput && inputting) &&
      (event.isComposing || event.key === 'Unidentified' || event.key === 'Process')
    ) {
      return;
    }
    const key = menuKeyForEvent(event);
    const pressed = shell.press(key, event.altKey);
    if (pressed !== null) event.preventDefault();
    else if (event.altKey && event.key === 'Dead') event.preventDefault();
    else if (
      field &&
      !(typedInput && inputting) &&
      !event.metaKey &&
      !event.ctrlKey &&
      (event.key.length === 1 || event.key === 'Backspace')
    ) {
      event.preventDefault();
    }
  }

  function onSpace(event: KeyboardEvent): void {
    const action = shell.space(event.target);
    if (action === 'pass') return;
    event.preventDefault();
  }

  function holdKeysForCard(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closePatientCard();
    else if (event.key === 'g' || event.key === 'Enter') {
      const targetId = patientView?.registration.merged_into?.patient_id ?? null;
      if (targetId !== null) void openMergedTargetPatient(targetId);
    }
  }

  function isEditableTarget(target: EventTarget | null): boolean {
    return (
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement ||
      target instanceof HTMLSelectElement
    );
  }

  function holdKeysForPatientMerge(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (!isPosting(patientMergeCard)) closePatientMerge();
      return;
    }
    if (isEditableTarget(event.target)) return;
    if (event.key === 'Tab') return;
    if (event.target instanceof HTMLButtonElement && (event.key === 'Enter' || event.key === ' ')) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (isPosting(patientMergeCard)) return;
    if (event.key === 's') void swapPatientMergeDirection();
    else if (event.key === 'r') {
      const input = document.querySelector<HTMLInputElement>('[data-testid="merge-reason-input"]');
      input?.focus();
    } else if (event.key === '?') shell.summon('help');
  }

  function holdKeysForTasks(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') {
      closeTasks();
      return;
    }
    if (event.key === '?') {
      shell.summon('help');
      return;
    }
    const actions = taskCardActions(tasksState);
    if (actions.includes('switch_tab')) {
      const tab = TASK_TABS.find((item) => item.key === event.key);
      if (tab !== undefined) {
        void switchTasksTab(tab.id);
        return;
      }
    }
    if (actions.includes('move')) {
      if (event.key === 'j' || event.key === 'ArrowDown') {
        stepTasks({ type: 'move', delta: 1 });
        return;
      }
      if (event.key === 'k' || event.key === 'ArrowUp') {
        stepTasks({ type: 'move', delta: -1 });
        return;
      }
    }
    if (event.key === 'n' && canWriteTasks && actions.includes('create')) {
      void startNewTask();
      return;
    }
    const selected = selectedTaskOf(tasksState);
    if (selected === null) return;
    if ((event.key === 'o' || event.key === 'Enter') && actions.includes('open_patient')) {
      void openTaskPatient(selected);
    } else if (event.key === 'c' && canWriteTasks && actions.includes('complete')) {
      void startCompleteTask(selected);
    } else if (event.key === 'r' && canWriteTasks && actions.includes('assign')) {
      void startReassignTask(selected);
    } else if (event.key === 's' && canWriteTasks && actions.includes('snooze')) {
      void startSnoozeTask(selected);
    } else if (event.key === 'p' && canWriteTasks && actions.includes('reopen')) {
      void startReopenTask(selected);
    } else if (event.key === 'x' && canWriteTasks && actions.includes('cancel')) {
      void startCancelTask(selected);
    }
  }

  function holdKeysForDailyExceptions(event: KeyboardEvent): void {
    if (fieldKind(event.target) === 'text' && event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') {
      closeExceptions();
      return;
    }
    if (event.key === '?') {
      shell.summon('help');
      return;
    }
    const actions = exceptionsCardActions(exceptionsState);
    if (event.key === 'r' && actions.includes('refresh')) {
      void refreshDailyExceptions();
      return;
    }
    if (event.key === 't' && canEditExceptionThresholds && actions.includes('toggle_settings')) {
      stepExceptions({ type: 'toggle_settings' });
      return;
    }
    if (actions.includes('move')) {
      if (event.key === 'j' || event.key === 'ArrowDown') {
        stepExceptions({ type: 'move', delta: 1 });
        return;
      }
      if (event.key === 'k' || event.key === 'ArrowUp') {
        stepExceptions({ type: 'move', delta: -1 });
        return;
      }
    }
    if (event.key === 'Enter' && actions.includes('take_action')) {
      const selected = selectedExceptionOf(exceptionsState);
      if (selected !== null) void takeExceptionAction(selected);
    }
  }

  function holdKeysForLedger(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeLedger();
    else if (isPosting(ledgerCard)) return;
    else if (event.key === 'j' || event.key === 'ArrowDown') moveLedgerHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveLedgerHighlight(-1);
    else if (event.key === '?') shell.summon('help');
    else if (ledgerCard.phase === 'stale') {
      if (LEDGER_POST_KEYS.has(event.key)) void rereadStaleLedger();
    } else if (!canPost(ledgerCard)) return;
    else if (event.key === 'c') shell.summon('ledger.charge');
    else if (event.key === 'p') shell.summon('ledger.payment');
    else if (event.key === 'n') shell.summon('ledger.payment_plan');
    else if (event.key === 'e') shell.summon('ledger.end_payment_plan');
    else if (event.key === 'r') shell.summon('ledger.refund');
    else if (event.key === 'u') shell.summon('ledger.unapply');
    else if (event.key === 'a') applyCreditKey();
    else if (event.key === 'w') shell.summon('ledger.waive_fee');
    else if (event.key === 'x') reverseLedgerKey();
    else if (event.key === 's') shell.summon('ledger.statement');
    else if (event.key === 'f') shell.summon('ledger.family_statement');
  }

  function holdKeysForDaySheet(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeDaySheet();
    else if (event.key === 't') shell.summon('dayend.day');
    else if (event.key === 'p') shell.summon('dayend.print');
    else if (event.key === '?') shell.summon('help');
  }

  function holdKeysForHuddle(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeHuddle();
    else if (event.key === 't') void chooseHuddleDay();
    else if (event.key === 'p') window.print();
    else if (event.key === '?') shell.summon('help');
  }

  function holdKeysForExport(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeExport();
    else if (event.key === 'd') downloadPracticeDictionary();
    else if (event.key === '?') shell.summon('help');
  }

  async function openPerioHistory(
    targetChartId: string,
    examId: string,
    patientName: string,
    timeZone: string,
  ): Promise<void> {
    registrationToast = null;
    closeOtherCards('perioHistory');
    stepPerioHistory({ type: 'open' });
    const token = perioHistoryCard.token;
    try {
      const versions = await readPerioVersions(targetChartId, examId);
      if (!isLive(perioHistoryCard, token)) return;
      stepPerioHistory({
        type: 'loaded',
        token,
        view: { patientName, timeZone, versions },
      });
    } catch (error) {
      const live = isLive(perioHistoryCard, token);
      stepPerioHistory({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  function holdKeysForPerioHistory(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closePerioHistory();
    else if (event.key === '?') shell.summon('help');
  }

  function defaultBundleProcedureId(bundle: RecordBundlePayload, previous: string | null): string | null {
    if (bundle.procedure_id !== null) return bundle.procedure_id;
    if (previous !== null && bundle.procedures.some((item) => item.id === previous)) return previous;
    return bundle.procedures[0]?.id ?? null;
  }

  async function openRecordBundle(): Promise<void> {
    registrationToast = null;
    const patient = current;
    if (patient === null) return;
    let reason: string;
    try {
      reason = (await shell.input('Dispute or audit reason')).trim();
    } catch (error) {
      if (error instanceof MenuCancel) return;
      reportFailure(error);
      return;
    }
    if (reason === '') {
      showRegistrationToast('Enter a reason for pulling this record bundle.');
      return;
    }
    await loadRecordBundle(patient.patientId, reason, null);
  }

  async function loadRecordBundle(patientId: string, reason: string, procedureId: string | null): Promise<void> {
    closeOtherCards('recordBundle');
    stepRecordBundle({ type: 'open' });
    const token = recordBundleCard.token;
    const previousHighlight = recordBundleView?.highlightedProcedureId ?? null;
    try {
      const bundle = await readRecordBundle(patientId, reason, procedureId);
      if (!isLive(recordBundleCard, token)) return;
      stepRecordBundle({
        type: 'loaded',
        token,
        view: {
          patientId,
          reason,
          bundle,
          highlightedProcedureId: defaultBundleProcedureId(bundle, previousHighlight),
        },
      });
    } catch (error) {
      const live = isLive(recordBundleCard, token);
      stepRecordBundle({ type: 'failed', token });
      if (live) reportFailure(error);
    }
  }

  function moveRecordBundleHighlight(delta: number): void {
    const shown = recordBundleView;
    if (shown === null || shown.bundle.procedures.length === 0) return;
    const ids = shown.bundle.procedures.map((item) => item.id);
    const currentIndex = shown.highlightedProcedureId === null ? -1 : ids.indexOf(shown.highlightedProcedureId);
    const nextIndex = currentIndex < 0 ? 0 : Math.max(0, Math.min(ids.length - 1, currentIndex + delta));
    recordBundleCard = {
      ...recordBundleCard,
      view: { ...shown, highlightedProcedureId: ids[nextIndex] ?? null },
    };
  }

  function highlightRecordBundleProcedure(procedureId: string): void {
    const shown = recordBundleView;
    if (shown === null) return;
    recordBundleCard = { ...recordBundleCard, view: { ...shown, highlightedProcedureId: procedureId } };
  }

  function focusRecordBundleProcedure(procedureId: string | null): void {
    const shown = recordBundleView;
    if (shown === null) return;
    void loadRecordBundle(shown.patientId, shown.reason, procedureId);
  }

  function printRecordBundle(): void {
    window.print();
  }

  function holdKeysForRecordBundle(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeRecordBundle();
    else if (event.key === 'j' || event.key === 'ArrowDown') moveRecordBundleHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveRecordBundleHighlight(-1);
    else if (event.key === 'Enter') {
      const id = recordBundleView?.highlightedProcedureId ?? null;
      if (id !== null) focusRecordBundleProcedure(id);
    } else if (event.key === 'a') focusRecordBundleProcedure(null);
    else if (event.key === 'p') printRecordBundle();
    else if (event.key === '?') shell.summon('help');
  }

  function holdKeysForWaitlist(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeWaitlist();
    else if (isPosting(waitlistCard)) return;
    else if (event.key === 'j' || event.key === 'ArrowDown') moveWaitlistHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveWaitlistHighlight(-1);
    else if (event.key === '?') shell.summon('help');
    else if (!canPost(waitlistCard)) return;
    else if (event.key === 'a') void startAddWaitlist();
    else if (event.key === 'y') {
      const offer = highlightedWaitlistOffer();
      if (offer !== null && offer.allowed_actions.includes('accept')) void acceptOffer(offer);
    } else if (event.key === 'd') {
      const offer = highlightedWaitlistOffer();
      if (offer !== null && offer.allowed_actions.includes('decline')) void declineOffer(offer);
    } else if (event.key === 'r') {
      const entry = highlightedWaitlistEntry();
      if (entry !== null) void removeWaitlistItem(entry);
    }
  }

  function holdKeysForIntakeRequests(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeIntakeRequests();
    else if (isPosting(intakeRequestsCard)) return;
    else if (event.key === 'j' || event.key === 'ArrowDown') moveIntakeHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveIntakeHighlight(-1);
    else if (event.key === '?') shell.summon('help');
    else if (!canPost(intakeRequestsCard)) return;
    else if (event.key === 'a') {
      const item = highlightedIntakeRequest();
      if (item !== null && item.allowed_actions.includes('accept')) void acceptIntakeItem(item);
    } else if (event.key === 'd') {
      const item = highlightedIntakeRequest();
      if (item !== null && item.allowed_actions.includes('decline')) void declineIntakeItem(item);
    }
  }

  function holdKeysForApiClients(event: KeyboardEvent): void {
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape') {
      if (!isPosting(apiClientsCard)) closeApiClients();
    } else if (isPosting(apiClientsCard)) return;
    else if (event.key === 'j' || event.key === 'ArrowDown') moveApiClientHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveApiClientHighlight(-1);
    else if (event.key === '?') shell.summon('help');
    else if (!canPost(apiClientsCard)) return;
    else if (event.key === 'a') void startCreateAiAssistant();
    else if (event.key === 'n') void startCreateApiClient();
    else if (event.key === 'x') {
      const client = highlightedApiClient();
      if (client !== null && client.revoked_at === null) void revokeSelectedApiClient(client);
    }
  }

  function holdKeysForIntegrations(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') {
      if (!isPosting(integrationsCard)) closeIntegrations();
    } else if (isPosting(integrationsCard)) return;
    else if (event.key === 'j' || event.key === 'ArrowDown') moveIntegrationHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveIntegrationHighlight(-1);
    else if (event.key === '?') shell.summon('help');
    else if (!canPost(integrationsCard)) return;
    else if (event.key === 'r') {
      const item = highlightedIntegration();
      if (item !== null) void rerunSelectedIntegration(item);
    } else if (event.key === 'p') {
      const item = highlightedIntegration();
      if (item !== null) void togglePauseSelectedIntegration(item);
    }
  }

  function holdKeysForReport(event: KeyboardEvent): void {
    if (
      (fieldKind(event.target) === 'text' || event.target instanceof HTMLSelectElement) &&
      event.key !== 'Escape'
    ) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') {
      if (batchDrawerState.phase !== 'closed') {
        stepBatch({ type: 'close' });
      } else {
        closeReport();
      }
      return;
    }
    if (batchDrawerState.phase !== 'closed') return;
    if (event.key === 'j' || event.key === 'ArrowDown') moveReportHighlight(1);
    else if (event.key === 'k' || event.key === 'ArrowUp') moveReportHighlight(-1);
    else if (event.key === 't') shell.summon('report.period');
    else if (event.key === 'f') shell.summon('report.filter');
    else if (event.key === 'b' && canRunWorklistBatch && !reportView?.report.drilled) {
      stepBatch({ type: 'open' });
    } else if (event.key === 'Enter') summonReportRow('drill', 'report.drill', NOTHING_TO_OPEN);
    else if (event.key === 'Backspace') shell.summon('report.back');
    else if (event.key === 'o') summonReportRow('patient', 'report.open', NO_PATIENT_ON_ROW);
    else if (event.key === 'p') shell.summon('report.print');
    else if (event.key === 'x') shell.summon('report.export');
    else if (event.key === '?') shell.summon('help');
  }

  function holdKeysForEstimate(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeEstimate();
    else if (event.key === 'p') shell.summon('estimate.print');
    else if (event.key === 'c') shell.summon('estimate.correct_max');
    else if (event.key === '?') shell.summon('help');
  }

  function summonGoodFaith(route: 'gfe.give' | 'gfe.print'): void {
    const refusal = goodFaithView === null ? null : keyRefusal(route, goodFaithView.read);
    if (refusal === null) shell.summon(route);
    else showRegistrationToast(refusal);
  }

  function holdKeysForGoodFaith(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.key === 'Escape') closeGoodFaith();
    else if (event.key === 'n') summonGoodFaith('gfe.give');
    else if (event.key === 'p') summonGoodFaith('gfe.print');
    else if (event.key === '?') shell.summon('help');
  }

  function holdKeysForClaims(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    const key = event.key;
    if (key === 'Escape') closeClaims();
    else if (isPosting(claimsCard)) return;
    else if (key === 'j' || key === 'ArrowDown') moveClaimsHighlight(1);
    else if (key === 'k' || key === 'ArrowUp') moveClaimsHighlight(-1);
    else if (key === '?') shell.summon('help');
    else if (claimsCard.phase === 'stale') {
      if (cardKey(key, [], false) !== null) void rereadStaleClaims();
    } else if (canPost(claimsCard)) claimCardKey(key);
  }

  function holdKeysForReviews(event: KeyboardEvent): void {
    event.preventDefault();
    event.stopPropagation();
    if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
    const key = event.key;
    if (key === 'Escape') closeReviews();
    else if (isPosting(reviewsCard)) return;
    else if (key === 'j' || key === 'ArrowDown') moveReviewsHighlight(1);
    else if (key === 'k' || key === 'ArrowUp') moveReviewsHighlight(-1);
    else if (key === '?') shell.summon('help');
    else if (canPost(reviewsCard) && !event.repeat) reviewCardKeyPress(key);
  }

  function claimCardKey(key: string): void {
    const view = claimsView;
    if (view === null) return;
    const claim = highlightedClaim(view.claims.claims, view.highlightedId);
    const pressed = cardKey(key, claimActionsOf(claim), claimFixable(claim), claimRecoupable(claim));
    if (pressed === null) return;
    if ('refusal' in pressed) showRegistrationToast(pressed.refusal);
    else shell.summon(pressed.route);
  }

  const MODIFIER_KEYS = ['Shift', 'Control', 'Alt', 'Meta'];

  function isLeaderChord(event: KeyboardEvent): boolean {
    if (event.altKey || event.shiftKey || !(event.metaKey || event.ctrlKey)) return false;
    if (event.metaKey && event.ctrlKey) return false;
    if (event.key === 'k' || event.key === 'K') return true;
    return event.ctrlKey && (event.key === ' ' || event.key === 'Spacebar');
  }

  function isHeldWhileLoading(event: KeyboardEvent): boolean {
    if (event.isComposing || event.key === 'Escape' || MODIFIER_KEYS.includes(event.key)) return false;
    if (blocksLeader(event.target) || hasNativeAction(event.target, event)) return false;
    if (event.key === ' ' && !event.ctrlKey && !event.metaKey) return false;
    if (event.metaKey || event.ctrlKey || event.altKey) return isLeaderChord(event);
    return true;
  }

  function holdWhileLoading(event: KeyboardEvent): boolean {
    if (event.key === 'Escape' && heldForLoad.length > 0) {
      event.preventDefault();
      event.stopPropagation();
      heldForLoad = [];
      return true;
    }
    if (contribution?.loading?.() !== true || !isHeldWhileLoading(event)) return false;
    event.preventDefault();
    event.stopPropagation();
    const { key, code, shiftKey, ctrlKey, metaKey } = event;
    if (heldForLoad.length < HELD_KEY_CAP) heldForLoad = [...heldForLoad, { key, code, shiftKey, ctrlKey, metaKey }];
    return true;
  }

  function replayTarget(root: HTMLElement): HTMLElement {
    const focused = document.activeElement;
    return focused instanceof HTMLElement && root.contains(focused) ? focused : root;
  }

  async function replayHeldKeys(): Promise<void> {
    await tick();
    if (contribution?.loading?.() === true || screenRoot === null) return;
    const keys = heldForLoad;
    heldForLoad = [];
    let menuOpened = false;
    for (const [index, key] of keys.entries()) {
      if (confirming(overlay)) return;
      if (menuOpened && overlay.type === 'closed') return;
      if (contribution?.loading?.() === true) {
        heldForLoad = [...keys.slice(index), ...heldForLoad];
        return;
      }
      const before = overlay;
      replayTarget(screenRoot).dispatchEvent(new KeyboardEvent('keydown', { ...key, bubbles: true, cancelable: true }));
      await tick();
      if (before.type === 'menu' && overlay === before) return;
      menuOpened = menuOpened || overlay.type !== 'closed';
    }
  }

  $effect(() => {
    const loading = contribution?.loading?.() === true;
    if (loading || heldForLoad.length === 0) return;
    void replayHeldKeys();
  });

  function onKeyDown(event: KeyboardEvent): void {
    if (locked) return;
    if (isKeyHintsChord(event)) {
      event.preventDefault();
      event.stopPropagation();
      keyHintsOpen = !keyHintsOpen;
      return;
    }
    if (keyHintsOpen && event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      keyHintsOpen = false;
      return;
    }
    const owner = keyOwner({ overlay: overlay.type, card });
    if (owner === 'screen' && holdWhileLoading(event)) return;
    switch (owner) {
      case 'working':
        if (event.metaKey || event.ctrlKey || event.altKey) return;
        event.preventDefault();
        event.stopPropagation();
        if (event.key === 'Escape') shell.close();
        else shell.hold(event.key);
        return;
      case 'patient':
        holdKeysForCard(event);
        return;
      case 'ledger':
        holdKeysForLedger(event);
        return;
      case 'daySheet':
        holdKeysForDaySheet(event);
        return;
      case 'reports':
        holdKeysForReport(event);
        return;
      case 'estimate':
        holdKeysForEstimate(event);
        return;
      case 'goodFaith':
        holdKeysForGoodFaith(event);
        return;
      case 'claims':
        holdKeysForClaims(event);
        return;
      case 'reviews':
        holdKeysForReviews(event);
        return;
      case 'waitlist':
        holdKeysForWaitlist(event);
        return;
      case 'export':
        holdKeysForExport(event);
        return;
      case 'recordBundle':
        holdKeysForRecordBundle(event);
        return;
      case 'intakeRequests':
        holdKeysForIntakeRequests(event);
        return;
      case 'apiClients':
        holdKeysForApiClients(event);
        return;
      case 'integrations':
        holdKeysForIntegrations(event);
        return;
      case 'workflows':
        holdKeysForWorkflows(event);
        return;
      case 'perioHistory':
        holdKeysForPerioHistory(event);
        return;
      case 'patientMerge':
        holdKeysForPatientMerge(event);
        return;
      case 'tasks':
        holdKeysForTasks(event);
        return;
      case 'dailyExceptions':
        holdKeysForDailyExceptions(event);
        return;
      case 'huddle':
        holdKeysForHuddle(event);
        return;
    }
    if (contribution === null) return;
    if (event.isComposing) return;
    if (owner === 'menu' && !event.metaKey && !event.ctrlKey) {
      const frame = overlay.type === 'menu' ? overlay.stack[overlay.stack.length - 1] : undefined;
      if (event.key === 'Alt') {
        if (frame?.step !== 'input') shell.setAltHeld(true);
        return;
      }
      if (event.altKey) {
        if (frame?.step === 'input') return;
        shell.setAltHeld(true);
        onMenuKey(event);
        return;
      }
      if (altHeld) shell.setAltHeld(false);
    }
    if (event.altKey) return;
    const key = event.key;
    if ((event.metaKey || event.ctrlKey) && !event.shiftKey && (key === 'k' || key === 'K')) {
      event.preventDefault();
      shell.open();
      return;
    }
    if (event.ctrlKey && !event.metaKey && !event.shiftKey && (key === ' ' || key === 'Spacebar')) {
      event.preventDefault();
      shell.open();
      return;
    }
    if (event.metaKey || event.ctrlKey) return;
    if (owner === 'menu') {
      onMenuKey(event);
      return;
    }
    if (owner === 'keys') {
      if (shell.pressKeys(key)) event.preventDefault();
      return;
    }
    if (key === ' ' || key === 'Spacebar') {
      disarmScheduleBackslash();
      onSpace(event);
      return;
    }
    if (screen === 'day-book' && quickButtonsSettingsArea === null && fieldKind(event.target) !== 'text') {
      if (scheduleBackslashArmed) {
        if (key === 'Escape') {
          event.preventDefault();
          event.stopImmediatePropagation();
          disarmScheduleBackslash();
          return;
        }
        if (/^[1-9]$/.test(key)) {
          event.preventDefault();
          event.stopImmediatePropagation();
          const btn = scheduleButtons[Number(key) - 1];
          disarmScheduleBackslash();
          if (btn !== undefined) runScheduleQuickButton(btn);
          return;
        }
        disarmScheduleBackslash();
      } else if (key === '\\') {
        event.preventDefault();
        event.stopImmediatePropagation();
        armScheduleBackslash();
        return;
      }
    }
    if (screen === 'goals' && fieldKind(event.target) !== 'text' && fieldKind(event.target) !== 'select') {
      if (key === 'Escape') {
        event.preventDefault();
        leaveGoals();
        return;
      }
      if (key === 't' || key === 'T') {
        event.preventDefault();
        void chooseGoalsPeriod();
        return;
      }
      if (key === 'p' || key === 'P') {
        event.preventDefault();
        window.print();
        return;
      }
    }
    if ((key === '/' || key === '?') && fieldKind(event.target) !== 'text') {
      event.preventDefault();
      shell.summon(key === '/' ? 'find' : 'help');
    }
  }

  function restoreFocus(): void {
    if (document.activeElement?.closest('[data-keeps-focus]')) return;
    screenRoot?.focus({ preventScroll: true });
  }

  function onPointerActivation(event: MouseEvent): void {
    if (event.detail === 0 || overlay.type !== 'closed' || blocksLeader(event.target)) return;
    if (event.target instanceof HTMLSelectElement) return;
    restoreFocus();
  }

  let menuWasOpen = false;

  $effect(() => {
    const open = overlay.type !== 'closed';
    if (menuWasOpen && !open) restoreFocus();
    menuWasOpen = open;
  });

  $effect(() => {
    screen;
    untrack(restoreFocus);
  });

  function menuRouteFromHash(): string | null {
    const hash = window.location.hash;
    const prefix = '#menu=';
    if (!hash.startsWith(prefix)) return null;
    const route = decodeURIComponent(hash.slice(prefix.length));
    return route === '' ? null : route;
  }

  function applyMenuHash(): void {
    const route = menuRouteFromHash();
    if (route === null) return;
    shell.summon(route);
  }

  function onKeyUp(event: KeyboardEvent): void {
    if (event.key === 'Alt' || !event.altKey) shell.setAltHeld(false);
  }

  function onWindowBlur(): void {
    shell.setAltHeld(false);
  }

  function onVisibilityChange(): void {
    if (document.hidden) shell.setAltHeld(false);
  }

  $effect(() => {
    attachMenu(shell);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('keyup', onKeyUp, true);
    window.addEventListener('blur', onWindowBlur);
    document.addEventListener('visibilitychange', onVisibilityChange);
    window.addEventListener('click', onPointerActivation, true);
    return () => {
      attachMenu(null);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('keyup', onKeyUp, true);
      window.removeEventListener('blur', onWindowBlur);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      window.removeEventListener('click', onPointerActivation, true);
    };
  });

  $effect(() => {
    if (contribution === null) return;
    untrack(() => applyMenuHash());
    const onHash = () => untrack(() => applyMenuHash());
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  });

  const CHART_WITHHELD = 'Your account does not have chart access, so the chart was not opened.';
  const CHART_WITHHELD_BREAK_GLASS = `${CHART_WITHHELD} Break glass from the patient menu to open it.`;

  let schedulePlace = $state<SchedulePlace | null>(null);
  let chartHistory = $state<string[]>([]);

  function enterChart(id: string, push = true) {
    if (!holds('chart.view') && !holds('breakglass.use')) {
      chartId = null;
      screen = 'day-book';
      writeRoute(false);
      showRegistrationToast(CHART_WITHHELD);
      return;
    }
    closePerioHistory();
    if (screen === 'chart' && chartId !== null && chartId !== id) {
      chartHistory = [...chartHistory, chartId];
    }
    chartId = id;
    screen = 'chart';
    if (push) writeRoute(true);
  }

  function bounceChart(id: string) {
    if (screen !== 'chart' || chartId !== id) return;
    closePerioHistory();
    chartHistory = [];
    chartId = null;
    screen = 'day-book';
    writeRoute(false);
    showRegistrationToast(CHART_WITHHELD_BREAK_GLASS);
  }

  function leaveChart(recall = false, popHistory = false) {
    closePerioHistory();
    if (popHistory && !recall && chartHistory.length > 0) {
      const previous = chartHistory[chartHistory.length - 1];
      chartHistory = chartHistory.slice(0, -1);
      chartId = previous;
      screen = 'chart';
      writeRoute(true);
      return;
    }
    chartHistory = [];
    chartId = null;
    recallFirst = recall;
    screen = 'day-book';
    writeRoute(true);
  }

  function requestIntent(next: ScheduleIntent): void {
    intent = next;
    leaveChart();
  }

  function openSignedIn(session: SessionPayload, mode: ModeKind | null = null) {
    clearDraftsExceptUser(session.user_id);
    sessionUserId = session.user_id;
    sessionUserName = session.user_name;
    sessionHeldAnywhere = session.held_anywhere;
    idleLockMinutes = session.idle_lock_minutes;
    if (mode !== null) sessionMode = mode;
    const route = parseRoute(window.location.hash);
    if (route.chartId !== null) enterChart(route.chartId, false);
    else if (route.view === 'goals') enterGoals(undefined, undefined, false);
    else screen = 'day-book';
    if (route.patientId !== null) void readCurrent(route.patientId, route.chartId);
  }

  $effect(() => {
    if (!signedIn) return;
    const watcher = watchIdle(untrack(() => idleLockMinutes), lockForIdle);
    idleWatcher = watcher;
    return () => {
      watcher.stop();
      if (idleWatcher === watcher) idleWatcher = null;
    };
  });

  $effect(() => {
    idleWatcher?.setMinutes(idleLockMinutes);
  });

  $effect(() => {
    Promise.all([listOffices(), readSession()])
      .then(([, session]) => openSignedIn(session))
      .catch(() => (screen = 'sign-in'));
  });

  let skewNotice = $state<string | null>(clockSkewNotice());
  $effect(() => onServerNoted(() => (skewNotice = clockSkewNotice())));

  $effect(() => {
    const onHash = () => {
      if (screen === 'checking' || screen === 'sign-in') return;
      const route = parseRoute(window.location.hash);
      wantedRead = null;
      if (route.patientId !== null && route.patientId !== current?.patientId) {
        void readCurrent(route.patientId, route.chartId);
      }
      if (route.chartId !== null) {
        enterChart(route.chartId, false);
        return;
      }
      if (route.view === 'goals') {
        enterGoals(undefined, undefined, false);
        return;
      }
      if (screen === 'chart' || screen === 'goals') {
        chartId = null;
        screen = 'day-book';
      }
    };
    window.addEventListener('hashchange', onHash);
    return () => window.removeEventListener('hashchange', onHash);
  });
</script>

{#snippet echoContent()}
  <div class="schedule-bar">
    <div class="menu-echo" data-testid="menu-echo">{menuEcho(menuView, activeRegistry)}</div>
    <div class="schedule-quick-bar">
      <QuickButtonsBar
        inline
        buttons={scheduleButtons}
        armed={scheduleBackslashArmed}
        onpick={runScheduleQuickButton}
        onopensettings={() => openQuickButtonsSettings('schedule')}
      />
    </div>
  </div>
{/snippet}

<svelte:window
  onbeforeunload={(event) => {
    if (!isLeaving() && currentUnsavedWork().length > 0) {
      event.preventDefault();
      event.returnValue = '';
    }
  }}
/>

<div class="app-shell" bind:this={screenRoot} tabindex="-1" class:has-command-bar={barContent !== null} class:chart-open={screen === 'chart'} class:chart-theme={screen === 'chart'}>
{#if screen === 'sign-in'}
  <SignIn onsignedin={openSignedIn} />
{:else if screen === 'chart' && chartId}
  <Chart bind:this={chartScreen} oncommandcontent={setCommandContent} onmenu={setMenu} {chartId} userId={sessionUserId} onback={() => leaveChart(false, true)} onrecall={() => leaveChart(true)} onopenchart={enterChart} onwithheld={bounceChart} onintent={requestIntent} onsignedout={handleScreenSignedOut} onopenperiohistory={(targetChartId, examId, patientName, timeZone) => void openPerioHistory(targetChartId, examId, patientName, timeZone)} {summaryStamp} />
{:else if screen === 'day-book'}
  {#if officeWorkflowAlerts.length > 0}
    <div class="daybook-wf-alerts" role="alert" data-testid="daybook-workflow-alerts">
      {#each officeWorkflowAlerts as alert (alert.id)}
        <div class="daybook-wf-alert-item" data-testid="workflow-alert-banner" data-severity={alert.severity}>
          <span><strong>{alert.title}</strong> — {alert.body}</span>
          {#if alert.allowed_actions.includes('acknowledge')}
            <button
              type="button"
              class="wf-ack-btn"
              data-testid="workflow-alert-ack-btn"
              onclick={() => void acknowledgeActiveWorkflowAlert(alert)}
            >
              Acknowledge
            </button>
          {/if}
        </div>
      {/each}
    </div>
  {/if}
  <DayBook {placedVisit} {recallStamp} {formsStamp} onmenu={setMenu} menuOpen={overlay.type === 'menu'} {recallFirst} {intent} onintentdone={() => { intent = null; void refreshOfficeWorkflowAlerts(); }} onsignedout={handleScreenSignedOut} onopenchart={enterChart} onshowledger={(patient) => void openLedger(patient)} ongoodfaith={(visit) => void openGoodFaith(visit)} onscancard={(visit) => void startScanInsuranceCard(visit)} {reviewCounts} onshowreviews={() => void openReviews()} {exceptionBadge} onshowexceptions={() => void openDailyExceptions()} onresubmitpredetermination={resubmitPredetermination} onshowgoals={() => enterGoals()} initialPlace={schedulePlace} onplace={(place) => (schedulePlace = place)} />
{:else if screen === 'goals'}
  <PracticeGoalsView
    trends={goalsTrends}
    loading={goalsLoading}
    error={goalsError}
    selectedPeriod={goalsPeriod}
    offices={knownOffices}
    selectedOfficeId={goalsOfficeId}
    permissions={sessionHeldAnywhere}
    canEditGoals={canEditExceptionThresholds}
    menuOpen={overlay.type === 'menu'}
    onback={() => leaveGoals()}
    onperiodchange={(nextPeriod) => void loadPracticeGoalsTrends(nextPeriod, goalsOfficeId)}
    onofficechange={(nextOffice) => void loadPracticeGoalsTrends(goalsPeriod, nextOffice)}
    onsavegoals={saveGoalsInline}
    onmenu={() => shell.open()}
    onmenucontribution={setMenu}
  />
{/if}

{#if menuView}
  <Menu
    screen={menuView}
    patient={current !== null && current.name !== null
      ? {
          name: chipLabel(current, privacy),
          birthDate: current.birthDate ?? null,
          chartNumber: current.chartNumber,
        }
      : null}
    onchoose={shell.choose}
    onconfirm={shell.confirm}
    onclose={shell.close}
    onpress={(key) => {
      shell.press(key, false);
    }}
    ontype={typedInput ? shell.type : undefined}
    oninputconfirm={typedInput ? shell.confirm : undefined}
  />
{/if}
{#if overlay.type === 'keys'}
  <KeyList
    groups={keyGroups}
    filter={overlay.filter}
    highlighted={keyHighlight}
    quickButtons={activeKeyListQuickButtons}
    onchoose={shell.choose}
    onpickquickbutton={screen === 'day-book'
      ? (button) => {
          shell.close();
          runScheduleQuickButton(button);
        }
      : undefined}
    onlearn={() => {
      shell.close();
      learnOpen = true;
    }}
    onclose={shell.close}
  />
{/if}
{#if activeKeyHints !== null}
  <KeyHints hints={activeKeyHints} onchoose={chooseKeyHint} onclose={() => (keyHintsOpen = false)} />
{/if}

{#if patientView !== null}
  <PatientCard
    card={patientView.registration}
    forms={patientView.forms}
    reliability={patientView.reliability}
    tasks={patientView.tasks}
    workflowAlerts={patientView.workflowAlerts}
    canWriteTasks={canWriteTasks}
    privacy={privacy}
    timeZone={sessionTimeZone(knownOffices, patientView.registration.home_office_id)}
    onmerge={() => void startPatientMerge()}
    onopenmerged={(targetId) => void openMergedTargetPatient(targetId)}
    onacknowledgealert={(alert) => void acknowledgeActiveWorkflowAlert(alert)}
    onnewtask={() => void startNewTask()}
    oncompletetask={(task) => void startCompleteTask(task)}
    onreassigntask={(task) => void startReassignTask(task)}
    onsnoozetask={(task) => void startSnoozeTask(task)}
    onreopentask={(task) => void startReopenTask(task)}
    onclose={closePatientCard}
  />
{/if}

{#if tasksState.phase !== 'closed'}
  <TasksCard
    state={tasksState}
    officeName={knownOffices.find((office) => office.id === officeId)?.name ?? knownOffices[0]?.name ?? 'Office'}
    privacy={privacy}
    canWrite={canWriteTasks}
    onclose={closeTasks}
    onswitchtab={(tab) => void switchTasksTab(tab)}
    onselect={(taskId) => stepTasks({ type: 'select', taskId })}
    onnew={() => void startNewTask()}
    onopenpatient={(task) => void openTaskPatient(task)}
    oncomplete={(task) => void startCompleteTask(task)}
    onreassign={(task) => void startReassignTask(task)}
    onsnooze={(task) => void startSnoozeTask(task)}
    onreopen={(task) => void startReopenTask(task)}
    oncancel={(task) => void startCancelTask(task)}
  />
{/if}

{#if exceptionsState.phase !== 'closed'}
  <DailyExceptionsCard
    card={exceptionsState}
    officeName={knownOffices.find((office) => office.id === officeId)?.name ?? knownOffices[0]?.name ?? 'Office'}
    privacy={privacy}
    permissions={activeOfficePerms}
    canEditThresholds={canEditExceptionThresholds}
    onclose={closeExceptions}
    onrefresh={() => void refreshDailyExceptions()}
    onfilter={(kindFilter) => stepExceptions({ type: 'set_filter', kindFilter })}
    ontogglesettings={() => stepExceptions({ type: 'toggle_settings' })}
    onselect={(itemKey) => stepExceptions({ type: 'select', itemKey })}
    ontakeaction={(item, action) => void takeExceptionAction(item, action)}
    onsavethresholds={(updates) => void saveDailyExceptionThresholds(updates)}
  />
{/if}

{#if patientMergeView !== null}
  <PatientMergeCard
    preview={patientMergeView.preview}
    privacy={privacy}
    busy={isPosting(patientMergeCard)}
    error={patientMergeView.error}
    onswap={() => void swapPatientMergeDirection()}
    onconfirm={(reason) => void confirmPatientMerge(reason)}
    onclose={closePatientMerge}
  />
{/if}

{#if ledgerView !== null}
  <LedgerCard
    ledger={ledgerView.ledger}
    familyStatement={ledgerView.familyStatement}
    name={chipLabel(ledgerView.patient, privacy)}
    birthDate={ledgerView.patient.birthDate ?? null}
    chartNumber={ledgerView.patient.chartNumber}
    officeName={ledgerView.officeName}
    timeZone={ledgerView.timeZone}
    today={ledgerView.today}
    receipt={ledgerView.receipt}
    highlightedKey={ledgerView.highlightedKey}
    stale={isCardStale(ledgerCard)}
    onclose={closeLedger}
  />
{/if}

{#if claimsView !== null}
  <ClaimsCard
    claims={claimsView.claims}
    name={chipLabel(claimsView.patient, privacy)}
    birthDate={claimsView.patient.birthDate ?? null}
    chartNumber={claimsView.patient.chartNumber}
    highlightedId={claimsView.highlightedId}
    stale={isCardStale(claimsCard)}
    onclose={closeClaims}
  />
{/if}

{#if reviewsView !== null}
  <BreakglassReviewsCard
    rows={reviewRows(reviewsView.reviews, reviewsView.highlightedId, reviewsView.timeZone, privacy)}
    canReview={highlightedUse()?.allowed_actions.includes('review') === true}
    canFlag={highlightedUse()?.allowed_actions.includes('flag') === true}
    canUndo={reviewsView.reviewedHere.length > 0}
    busy={isPosting(reviewsCard)}
    onclose={closeReviews}
  />
{/if}

{#if daySheetView !== null}
  <DaySheetCard sheet={daySheetView.sheet} officeName={daySheetView.officeName} onclose={closeDaySheet} />
{/if}

{#if huddleView !== null}
  <HuddleCard
    huddle={huddleView.huddle}
    onclose={closeHuddle}
    onchangeday={() => void chooseHuddleDay()}
    onopenpatient={(pid) => void openHuddlePatient(pid)}
  />
{/if}

{#if reportView !== null}
  <ReportCard
    report={reportView.report}
    timeZone={reportView.timeZone}
    highlightedKey={reportView.highlightedKey}
    filterable={reportFilterable(reportView)}
    savedWorklist={reportView.savedWorklist ?? null}
    canSaveWorklist={canSaveWorklist}
    canRetireWorklist={reportView.savedWorklist != null && (reportView.savedWorklist.created_by === sessionUserId || (reportView.savedWorklist.shared && canEditExceptionThresholds))}
    canRunBatch={canRunWorklistBatch}
    savingWorklist={savingWorklist}
    onclose={closeReport}
    onexport={() => void exportCurrentReport()}
    onsaveworklist={saveCurrentAsWorklist}
    onretireworklist={() => void retireCurrentSavedWorklist()}
    onopenbatch={() => stepBatch({ type: 'open' })}
  />
  {#if batchDrawerState.phase !== 'closed'}
    <WorklistBatchDrawer
      drawer={batchDrawerState}
      sourceTitle={reportView.report.title}
      privacy={privacy}
      officeId={officeId}
      onclose={() => stepBatch({ type: 'close' })}
      onedit={() => stepBatch({ type: 'edit_config' })}
      onpreview={(action) => void previewCurrentBatch(action)}
      onexecute={(action, hash) => void executeCurrentBatch(action, hash)}
    />
  {/if}
{/if}

{#if estimateView !== null}
  <EstimateCard
    estimate={estimateView.estimate}
    name={chipLabel(estimateView.patient, privacy)}
    birthDate={estimateView.patient.birthDate ?? null}
    chartNumber={estimateView.patient.chartNumber}
    timeZone={estimateView.timeZone}
    onclose={closeEstimate}
  />
{/if}

{#if goodFaithView !== null}
  <GoodFaithEstimateCard
    read={goodFaithView.read}
    name={displayName(goodFaithView.visit.patient_name, privacy)}
    birthDate={goodFaithView.visit.birth_date}
    chartNumber={goodFaithView.visit.chart_number}
    onclose={closeGoodFaith}
  />
{/if}

{#if waitlistView !== null}
  <WaitlistCard
    board={waitlistView.board}
    officeName={waitlistView.officeName}
    highlightedKey={waitlistView.highlightedKey}
    onclose={closeWaitlist}
    onhighlight={highlightWaitlistKey}
    onadd={() => void startAddWaitlist()}
    onaccept={(offer) => void acceptOffer(offer)}
    ondecline={(offer) => void declineOffer(offer)}
    onremove={(entry) => void removeWaitlistItem(entry)}
  />
{/if}

{#if exportView !== null}
  <ExportCard bundle={exportView} ondownload={downloadPracticeDictionary} onclose={closeExport} />
{/if}

{#if recordBundleView !== null}
  <RecordBundleCard
    bundle={recordBundleView.bundle}
    highlightedProcedureId={recordBundleView.highlightedProcedureId}
    onclose={closeRecordBundle}
    onhighlight={highlightRecordBundleProcedure}
    onfocusprocedure={focusRecordBundleProcedure}
    onprint={printRecordBundle}
  />
{/if}

{#if perioHistoryView !== null}
  <PerioHistoryCard
    patientName={perioHistoryView.patientName}
    timeZone={perioHistoryView.timeZone}
    versions={perioHistoryView.versions}
    onclose={closePerioHistory}
  />
{/if}

{#if intakeRequestsView !== null}
  <IntakeRequestsCard
    requests={intakeRequestsView.requests}
    officeName={intakeRequestsView.officeName}
    highlightedId={intakeRequestsView.highlightedId}
    onclose={closeIntakeRequests}
    onhighlight={highlightIntakeId}
    onaccept={(item) => void acceptIntakeItem(item)}
    ondecline={(item) => void declineIntakeItem(item)}
  />
{/if}

{#if apiClientsView !== null}
  <ApiClientsCard
    clients={apiClientsView.clients}
    tls={apiClientsView.tls}
    highlightedId={apiClientsView.highlightedId}
    created={apiClientsView.created}
    onclose={() => {
      if (!isPosting(apiClientsCard)) closeApiClients();
    }}
    onhighlight={highlightApiClient}
    oncreate={() => void startCreateApiClient()}
    oncreateai={() => void startCreateAiAssistant()}
    onrevoke={(client) => void revokeSelectedApiClient(client)}
  />
{/if}

{#if integrationsView !== null}
  <IntegrationsCard
    integrations={integrationsView.integrations}
    outboundMessaging={integrationsView.outboundMessaging}
    highlightedId={integrationsView.highlightedId}
    onclose={() => {
      if (!isPosting(integrationsCard)) closeIntegrations();
    }}
    onhighlight={highlightIntegration}
    onrerun={(item) => void rerunSelectedIntegration(item)}
    ontogglepause={(item) => void togglePauseSelectedIntegration(item)}
    ontoggleoutboundpause={(paused) => void toggleOutboundMessagingPause(paused)}
    onexportdiagnostics={() => void exportSupportDiagnostics()}
  />
{/if}

{#if workflowsView !== null}
  <WorkflowsCard
    officeId={officeId}
    globalStatus={workflowsView.globalStatus}
    rules={workflowsView.rules}
    runs={workflowsView.runs}
    approvals={workflowsView.approvals}
    busy={isPosting(workflowsCard)}
    preview={workflowsView.preview}
    previewError={workflowsView.previewError}
    versionsByRule={workflowsView.versionsByRule}
    exportedPack={workflowsView.exportedPack}
    importPreview={workflowsView.importPreview}
    importResult={workflowsView.importResult}
    onclose={() => {
      if (!isPosting(workflowsCard)) closeWorkflows();
    }}
    ontoggleglobalpause={(paused) =>
      void runWorkflowMutation(
        async () => {
          await setGlobalAutomationPause({
            idempotency_key: newIdempotencyKey(),
            paused,
            reason: paused ? 'Paused from Workflows panel' : null,
          });
        },
        paused ? 'Paused all workflow automations' : 'Resumed workflow automations',
      )}
    onpreview={(spec) => void runPreviewWorkflowRule(spec)}
    oncreatedraft={(draft) =>
      void runWorkflowMutation(
        async () => {
          await createWorkflowRuleDraft({ idempotency_key: newIdempotencyKey(), ...draft });
          return { preview: null, previewError: null };
        },
        `Saved draft rule ${draft.name}`,
      )}
    onactivate={(rule) =>
      void runWorkflowMutation(
        async () => {
          await activateWorkflowRule(rule.id, { idempotency_key: newIdempotencyKey() });
        },
        `Activated rule ${rule.name}`,
      )}
    onpause={(rule) =>
      void runWorkflowMutation(
        async () => {
          await pauseWorkflowRule(rule.id, { idempotency_key: newIdempotencyKey() });
        },
        `Paused rule ${rule.name}`,
      )}
    onresume={(rule) =>
      void runWorkflowMutation(
        async () => {
          await resumeWorkflowRule(rule.id, { idempotency_key: newIdempotencyKey() });
        },
        `Resumed rule ${rule.name}`,
      )}
    onloadversions={(ruleId) => void loadVersionsForRule(ruleId)}
    onrollback={(ruleId, versionNumber) =>
      void runWorkflowMutation(
        async () => {
          await rollbackWorkflowRule(ruleId, {
            idempotency_key: newIdempotencyKey(),
            target_version_number: versionNumber,
          });
        },
        `Rolled back rule to v${versionNumber}`,
      )}
    onresolveapproval={(approval, approve) =>
      void runWorkflowMutation(
        async () => {
          await resolveWorkflowApproval(approval.id, {
            idempotency_key: newIdempotencyKey(),
            approve,
            note: approve ? 'Approved in Workflows panel' : 'Rejected in Workflows panel',
          });
        },
        approve ? 'Approved workflow proposal' : 'Rejected workflow proposal',
      )}
    onexportpack={(packName) =>
      void runWorkflowMutation(async () => {
        const pack = await exportRulePack({ pack_name: packName });
        return { exportedPack: pack };
      }, `Exported rule pack ${packName}`)}
    onpreviewpack={(pack) =>
      void runWorkflowMutation(async () => {
        const result = await previewRulePackImport({ pack });
        return { importPreview: result, importResult: null };
      })}
    onimportpack={(pack) =>
      void runWorkflowMutation(
        async () => {
          const result = await importRulePack({ idempotency_key: newIdempotencyKey(), pack });
          return { importResult: result };
        },
        `Imported rule pack ${pack.pack_name} as drafts`,
      )}
    onrefresh={() => void refreshWorkflowsView()}
  />
{/if}

{#if learnOpen}
  <LearnCard
    onclose={() => {
      learnOpen = false;
      restoreFocus();
    }}
    onrunroute={(route) => {
      learnOpen = false;
      shell.summon(route);
    }}
  />
{/if}

{#if quickButtonsSettingsArea !== null}
  <QuickButtonsSettingsCard
    userId={sessionUserId}
    roleProfile={chartRoleProfile(sessionHeldAnywhere)}
    initialArea={quickButtonsSettingsArea}
    onclose={() => {
      quickButtonsSettingsArea = null;
      restoreFocus();
    }}
  />
{/if}

{#if menuOverlayError !== null}
  <p class="overlay-error" data-testid="menu-overlay-error" role="status">{menuOverlayError}</p>
{/if}

{#if registrationToast !== null}
  <p class="toast" data-testid="registration-toast" role="status">{registrationToast}</p>
{/if}

{#if skewNotice !== null && barContent === null}
  <p class="clock-skew" data-testid="clock-skew" role="status">{skewNotice}</p>
{/if}

{#if barContent !== null}
  <CommandBar patientLabel={chipLabel(current, privacy)} chartNumber={current?.chartNumber ?? null} patientId={current?.patientId ?? null} working={overlay.type === 'working' || heldForLoad.length > 0} notice={skewNotice}>
    {@render barContent()}
  </CommandBar>
{/if}

{#if locked}
  <LockScreen
    userName={sessionUserName}
    mode={sessionMode}
    unsaved={currentUnsavedWork()}
    onunlock={(session) => void unlockWith(session)}
    onswitchuser={leave}
    onsignedout={signedOut}
  />
{/if}
</div>

<style>
  .app-shell {
    --command-bar-offset: 45px;
    min-height: 100vh;
    outline: none;
  }

  .app-shell.has-command-bar {
    padding-bottom: var(--command-bar-offset);
  }

  .app-shell.chart-open {
    padding-bottom: 0;
  }

  .overlay-error {
    position: fixed;
    top: var(--space-2);
    left: 50%;
    z-index: 35;
    transform: translateX(-50%);
    max-width: min(640px, calc(100vw - 32px));
    margin: 0;
    padding: 8px 14px;
    border: 1px solid var(--alert-border);
    border-radius: 8px;
    background: var(--alert-bg);
    color: var(--alert);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .toast {
    position: fixed;
    left: 50%;
    bottom: calc(var(--command-bar-offset) + var(--space-2));
    z-index: 50;
    transform: translateX(-50%);
    max-width: min(560px, calc(100vw - 32px));
    margin: 0;
    padding: 10px 14px;
    border-radius: 8px;
    background: var(--ink);
    color: var(--on-ink);
    font-size: 13px;
  }

  .clock-skew {
    position: fixed;
    z-index: 5;
    left: 50%;
    bottom: 0;
    transform: translateX(-50%);
    margin: 0;
    font-size: 11px;
    line-height: 16px;
    white-space: nowrap;
    color: var(--ink);
  }

  .schedule-bar {
    grid-row: 3;
    grid-column: 2;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .schedule-quick-bar {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: flex-end;
  }

  .menu-echo {
    flex: 0 1 auto;
    min-width: 1px;
    min-height: 36px;
    display: flex;
    align-items: center;
    font-family: var(--font-mono);
    font-size: 14px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
