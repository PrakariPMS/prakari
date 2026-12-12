<script lang="ts">
  import { newIdempotencyKey } from '../idempotency';
  import ProgressTimeline from './ProgressTimeline.svelte';
  import ToothImagesPane from './ToothImagesPane.svelte';
  import { imagesForTeeth } from './toothImages';
  import { chartRoleProfile, railOrderFor } from './railOrder';
  import { failureText } from '../failureText';
  import { regionTargetLabel } from '../labels';
  import { untrack, type Snippet } from 'svelte';
  import {
    ApiError,
    annotatePrescription,
    chartEntries,
    chartHeader,
    chartMedicalHistory,
    chartPrescriptions,
    chartDocuments,
    chartNotes,
    chartPlannedItems,
    chartProcedureCodes,
    chartSummary,
    chartStops,
    checkPrescriptionSafety,
    createOutgoingReferral,
    decideSrpRecommendation,
    exportPerioExam,
    fileSpecialistReport,
    latestPlanVersion,
    listIncomingReferrals,
    listLabs,
    listOffices,
    listOutgoingReferrals,
    listReferralProviders,
    readChartState,
    readChartStateAsOf,
    readCurrentPerio,
    readPerioComparison,
    readPerioExam,
    readPerioExams,
    readPermissions,
    readStagingEvidence,
    recordPerioPrint,
    readTodaysVisit,
    readSession,
    runChartCommand,
    runChartCommands,
    readPerioThresholds,
    sendConsultReport,
    setPerioThresholds,
    listOfficeProviders,
    unregisteredFiles,
    updateOutgoingReferralStatus,
    writePrescription,
  } from '../api/api';
  import type {
    ChartEntryPayload,
    ChartHeaderPayload,
    ChartNotePayload,
    ChartSummaryPayload,
    ChartStatePayload,
    ChartStopPayload,
    ChartVisitPayload,
    CoreCommandPayload,
    DocumentPayload,
    MedicalHistoryPayload,
    OpenPlannedItemPayload,
    PerioComparisonPayload,
    PerioExamPayload,
    PerioExamSummaryPayload,
    PermissionsPayload,
    PrescriptionPayload,
    ProcedureCodePayload,
    UnplacedPayload,
  } from '../api/types';
  import { MenuCancel, menu as commandMenu } from '../menu/controller';
  import {
    canonicalSurfaces,
    chartLeaves,
    chartQuickLine,
    chartRun,
    GRADE_OPTIONS,
    chartRegistry,
    chartTargets,
    RECORD,
    SURFACE_OPTIONS,
  } from '../menu/chart';
  import { blocksLeader, screenKeyClaimed } from '../menu/fields';
  import {
    runAnnotatePrescription,
    runWritePrescription,
    type PrescriptionFlow,
  } from '../menu/prescriptions';
  import {
    runAcknowledge,
    runAllergy,
    runEnded,
    runPremedTaken,
    runRiskFlag,
    runVitals,
    runCorrect as runHistoryCorrect,
    runEnteredInError,
    runMedication,
    runNoKnownAllergies,
    runReviewed,
    type HistoryFlow,
  } from '../menu/history';
  import { NoteRefused, confirm, runCorrect, runSign, runWrite, type NoteFlow } from '../menu/notes';
  import { clearNoteDraft, loadNoteDraft, saveNoteDraft, type NoteDraftRecord } from '../draftRecovery';
  import {
    runAtLabCase,
    runLabInvoice,
    runLabSeatVisit,
    runReceiveLabCase,
    runSendLabCase,
    runShippedLabCase,
    type LabFlow,
  } from '../menu/labCase';
  import {
    runFileSpecialistReport,
    runSendConsultReport,
    runSendReferral,
    runUpdateReferralStatus,
    type ChartReferralFlow,
  } from '../menu/referrals';
  import {
    runAcceptItems,
    runDeclineItem,
    runOfferAlternatives,
    runPhaseTarget,
    runReferItem,
    type PlanFlow,
  } from '../menu/planDecision';
  import { runPerioExamError, runRevisePerio, type PerioCorrectFlow } from '../menu/perioCorrect';
  import { runFinishPerio, type PerioFinishFlow } from '../menu/perioFinish';
  import { runCarryForwardPerio, type PerioCarryFlow } from '../menu/perioCarry';
  import { runStagePerio, type PerioStageFlow } from '../menu/perioStage';
  import { runStagingEvidence, type StagingEvidenceFlow } from '../menu/stagingEvidence';
  import { runSrpRecommendations, type SrpRecommendationFlow } from '../menu/srpRecommendations';
  import { runAttachImage, type ImageFlow } from '../menu/images';
  import { chartHeaderPatient, UNNAMED_PATIENT_LABEL, type ScheduleIntent } from '../menu/currentPatient';
  import type { MenuContext, SelectOption } from '../menu/model';
  import type { MenuContribution, SpaceAction } from '../menu/shell';
  import { useShellState } from '../shellState';
  import { FLAG_PATH, legendRows, stateClass } from './chartStates';
  import { wholeMouthRegions } from './draw';
  import { postedCodeEdition } from './codeEdition';
  import { codeLookup, prophyDentition, type CatalogCode } from './codeLookup';
  import { entryDateOf, ENTRY_DATE_REFUSAL } from './entryDate';
  import { carriedFromLabel, carrySource, defaultExam, describeExam, newExamLabel, splitExams } from './examLabel';
  import { displayName } from '../time';
  import { noChartText } from './noChart';
  import { entryContextRows, perioContextRows, perioUndoCommands, toothContextRows, type ContextRow } from './contextRows';
  import { deleteDecision, allowsEnteredInError } from './deleteDecision';
  import { deletesSelectedEntry, type DeleteKeyTarget } from './deleteKey';
  import { entryRef } from './entryKind';
  import {
    orderToothHistory,
    selectionForGlyph,
    selectionForTooth,
    toothOfGlyph,
  } from './glyphEntry';
  import {
    COMPARE_READ_FAILED,
    EXAM_IN_ERROR_NOTHING_TO_COMPARE,
    NO_EXAM_TO_COMPARE,
    NO_PREVIOUS_EXAM_TO_COMPARE,
    compareBlock,
  } from './perioCompare';
  import { DEFAULT_PERIO_THRESHOLDS, implantTeeth, missingPermanentTeeth, noReadingsReasons, perioAbsentFor, type PendingSite, type PerioOverlaySide, type PerioSiteName, type PerioThresholds, type PerioZoom } from './perioGrid';
  import {
    DEFAULT_PROBE_PREFS,
    loadProbePrefs,
    saveProbePrefs,
    scriptFromPrefs,
    type PerioProbePrefs,
  } from './perioPrefs';
  import {
    FINISHED_EXAM_REFUSAL,
    PAST_EXAM_REFUSAL,
    confirmedPending,
    probeEntry,
    selectedConditionEntries,
    type ProbeCondition,
    type ProbePending,
    type ProbePost,
    type ProbeScript,
    type ProbeSite,
  } from './probePath';
  import { allowedActions, discardConfirmSentence, heldGuardSentence, idleProbeQueue, pendingSites, readingsInFlight, transition, type ProbeAction, type ProbeQueue } from './probeQueue';
  import { offersPrimaryTeeth } from './primaryTeeth';
  import { DEFAULT_UNDO_REASON, parse, type CoreCommand, type PerioEntry, type PerioSite } from './quickLine';
  import { resolveChartProvider } from './visitProvider';
  import ContextMenu from './ContextMenu.svelte';
  import ChartPatterns from './ChartPatterns.svelte';
  import Odontogram from './Odontogram.svelte';
  import ToothCard from './ToothCard.svelte';
  import { ONE_TOOTH_FOR_CARD, toothImageRows } from './toothCard';
  import PerioExams from './PerioExams.svelte';
  import { readOnlyLine } from './historyControl';
  import PerioGrid, { type SiteHistoryRow } from './PerioGrid.svelte';
  import PerioCompareGraph from './PerioCompareGraph.svelte';
  import PerioPatientPrint from './PerioPatientPrint.svelte';
  import PerioReportHead from './PerioReportHead.svelte';
  import { comparisonReportHeader, printRefusal, reportHeader, reportLegend, type ReportContext } from './perioReport';
  import ChartHistory from './ChartHistory.svelte';
  import HistoryCard from './HistoryCard.svelte';
  import PrescriptionsCard from './PrescriptionsCard.svelte';
  import GlanceCard from './GlanceCard.svelte';
  import { atAGlance } from './glance';
  import NotesCard from './NotesCard.svelte';
  import ChartBanner from './ChartBanner.svelte';
  import PlanCard from './PlanCard.svelte';
  import PerioSummaryCard from './PerioSummaryCard.svelte';
  import ToothPanel from './ToothPanel.svelte';
  import { summaryOrNull } from './chartSummary';
  import { RELOAD_FAILED_MESSAGE } from './refusalText';
  import { summaryFigures } from './perioSummary';
  import { MOUTH_TITLE, mouthColumns, mouthPanelDecision, panelTitle, toothPanelColumns } from './toothPanel';
  import { toastHold, type ToastHold } from './toastHold';
  import QuickLine, { type ChartRun, type PerioConflictDetail, type QuickLineLaunch, type QuickLineNotice, type ReloadScope } from './QuickLine.svelte';
  import {
    type ArrowKey,
    type SelectionState,
    clickTooth,
    emptySelection,
    moveSelection,
    pressEscape,
  } from './selection';
  import { stepStop, stopsWithToday, type StepDirection } from './timeline';
  import { menuAriaShortcut, menuKeyLabel, onApplePlatform, undoAriaShortcut, undoKeyLabel, undoRequested } from '../undoKey';

  type Props = {
    oncommandcontent: (content: Snippet | null) => void;
    onmenu: (contribution: MenuContribution | null) => void;
    chartId: string;
    onback: () => void;
    onrecall: () => void;
    onopenchart: (chartId: string) => void;
    onwithheld: (chartId: string) => void;
    onintent: (intent: ScheduleIntent) => void;
    onsignedout: () => void;
    onopenperiohistory: (chartId: string, examId: string, patientName: string, timeZone: string) => void;
    summaryStamp: number;
    userId?: string;
  };

  type CompareRead = { comparison: PerioComparisonPayload | null; refusal: string };

  type ChartUndo = { kind: 'entry' } | { kind: 'primary'; commandId: string };

  type ChartToast =
    | { kind: 'primary'; commandId: string }
    | { kind: 'notice'; message: string }
    | ({ kind: 'recorded' } & QuickLineNotice);

  const TOAST_MS = 6000;

  let { chartId, onback, onrecall, onopenchart, onwithheld, onintent, onsignedout, onopenperiohistory, oncommandcontent, onmenu, summaryStamp, userId = '' }: Props = $props();

  let seenStamp = untrack(() => summaryStamp);

  $effect(() => {
    if (summaryStamp === seenStamp) return;
    seenStamp = summaryStamp;
    const id = chartId;
    void readSummary(id).then((fresh) => {
      if (id === chartId) summary = fresh;
    });
  });

  const shellState = useShellState();

  let payload = $state<ChartStatePayload | null>(null);
  let header = $state<ChartHeaderPayload | null>(null);
  let failure = $state('');
  let reloadFailure = $state('');
  let reloads = $state(0);
  let readsInFlight = 0;
  let reading = $state(false);
  let loads = $state(0);
  let selection = $state<SelectionState>(emptySelection());
  let root = $state<HTMLDivElement | null>(null);
  let stops = $state<ChartStopPayload[]>([]);
  let today = $state<string | null>(null);
  let planVersionId = $state<string | null>(null);
  let entries = $state<ChartEntryPayload[]>([]);
  let codes = $state<ProcedureCodePayload[]>([]);
  let codeEdition = $state('');
  let plannedItems = $state<OpenPlannedItemPayload[]>([]);
  let officeId = $state('');
  let officeZone = $state('UTC');
  let providerId = $state('');
  let providerName = $state('');
  let launch = $state<QuickLineLaunch>({ id: 0, kind: 'focus', digit: '' });
  let entryDateRequest = $state({ id: 0, date: '' });
  let selectedEntryId = $state<string | null>(null);
  let historyListOpen = $state(false);
  let dataFlowOpen = false;
  let toothCard = $state<{ tooth: string; x: number; y: number } | null>(null);
  let cardDocuments = $state<{ state: 'loading' | 'ready' | 'failed'; rows: DocumentPayload[] }>({ state: 'loading', rows: [] });
  let documents = $state<{ state: 'loading' | 'ready' | 'failed'; rows: DocumentPayload[] }>({ state: 'loading', rows: [] });
  let cardSerial = 0;
  let menu = $state<{ x: number; y: number; rows: ContextRow[] } | null>(null);
  let holders = $state<PermissionsPayload['holders']>({});
  let heldAtOffice = $state<string[]>([]);
  let statusLine = $state('');
  let visitBlock = $state('');
  let procedureBlock = $state('');
  let run = $state<ChartRun | null>(null);
  let runSerial = 0;
  let requestSerial = 0;
  let saving = $state(false);
  let saveSerial = 0;
  let toast = $state<ChartToast | null>(null);
  const menuKey = menuKeyLabel();
  const menuShortcut = menuAriaShortcut();
  const undoKey = undoKeyLabel(onApplePlatform());
  const undoShortcut = undoAriaShortcut(onApplePlatform());
  let lastUndo = $state<ChartUndo | null>(null);
  let toastTimer = 0;
  let toastHeld: ToastHold = { pointer: false, focus: false, deadline: null };
  let loadedChart = '';
  let notes = $state<ChartNotePayload[] | null>(null);
  let medicalHistory = $state<MedicalHistoryPayload | null>(null);
  let prescriptions = $state<PrescriptionPayload[] | null>(null);
  let visitAppointmentId = $state<string | null>(null);
  let perioExam = $state<PerioExamPayload | null>(null);
  let showPerioErrors = $state(false);
  let perioSelected = $state<string[]>([]);
  let perioGrid = $state<PerioGrid | null>(null);
  let perioZoom = $state<PerioZoom>('full');
  let perioOverlay = $state(false);
  let perioOverlaySide = $state<PerioOverlaySide>('buccal');
  let perioPatientView = $state(false);
  let perioThresholds = $state<PerioThresholds>(DEFAULT_PERIO_THRESHOLDS);
  let perioThresholdError = $state('');
  let siteHistoryRows = $state<SiteHistoryRow[]>([]);
  let siteHistoryLoading = $state(false);
  let siteHistorySerial = 0;
  const perioExamCache = new Map<string, PerioExamPayload>();
  let perioSummaryDirty = false;
  let perioExams = $state<PerioExamSummaryPayload[]>([]);
  let comparing = $state(false);
  let compareGraphOpen = $state(false);
  let perioComparison = $state<PerioComparisonPayload | null>(null);
  let compareRequest = 0;
  let compareReading = false;
  let printRequest = 0;
  let exportRequest = 0;
  let pickRequest = 0;
  let pickedExamId = $state<string | null>(null);
  let surface = $state<'chart' | 'perio'>('chart');
  let stripMode = $state<'timeline' | 'split'>('timeline');
  let legendOpen = $state(false);
  let wholeMouthOpen = $state(false);
  let summary = $state<ChartSummaryPayload | null>(null);
  let todaysVisit = $state<ChartVisitPayload | null>(null);
  let heldAnywhere = $state<string[]>([]);
  let breakGlassOpen = false;

  let probeUserId = $state('');
  let probePrefs = $state<PerioProbePrefs>(DEFAULT_PROBE_PREFS);
  let probeReversed = $state(false);
  let probeStatusLine = $state('');
  let probeSignedOutBlock = $state('');

  const NO_PENDING_CELLS: ReadonlyMap<string, PendingSite> = new Map();
  let probePending = $state<ProbePending>(new Map());
  let probeQueue = $state<ProbeQueue>(idleProbeQueue());
  let perioConflict = $state<PerioConflictDetail | null>(null);
  let noteDrafting = $state(false);
  let noteDraftEntered = $state(false);
  let preservedNoteDraft = $state<NoteDraftRecord | null>(null);
  let retryingNoteDraft = $state(false);

  $effect(() => {
    const id = chartId;
    const uid = userId;
    preservedNoteDraft = uid !== '' && id !== '' ? loadNoteDraft(uid, id) : null;
  });

  export function unsavedWork(hasOpenInput: boolean): string[] {
    const items: string[] = [];
    const count = probeQueue.entries.length;
    if (count > 0) {
      const name = header?.patient_name ?? '';
      const who = name === '' ? '' : ` for ${name}`;
      items.push(`${count === 1 ? '1 unsaved reading' : `${count} unsaved readings`}${who}`);
    }
    if ((noteDrafting && (noteDraftEntered || hasOpenInput)) || preservedNoteDraft !== null) {
      items.push('a note draft');
    }
    return items;
  }

  const shownStatus = $derived(
    visitBlock !== '' ? visitBlock : statusLine !== '' ? statusLine : probeStatusLine,
  );
  const perioImplants = $derived(payload === null ? [] : implantTeeth(payload.teeth));
  const strip = $derived(today === null ? [] : stopsWithToday(stops, today));
  const perioTakesReadings = $derived(
    perioExam === null || (perioExams.find((exam) => exam.id === perioExam?.id)?.takes_readings ?? false),
  );
  const todayPerioRevision = $derived.by(() => {
    if (today === null) return undefined;
    if (perioExam !== null && perioExam.exam_on === today && perioExam.status !== 'entered_in_error') {
      return perioExam.revision;
    }
    const hasLiveToday = perioExams.some((exam) => exam.exam_on === today && exam.status !== 'entered_in_error');
    return hasLiveToday ? undefined : 0;
  });
  const comparisonShown = $derived(
    comparing && perioComparison !== null && perioComparison.exam_id === perioExam?.id && perioComparison.previous !== null
      ? perioComparison
      : null,
  );
  const compareBleeding = $derived.by(() => {
    if (comparisonShown === null || comparisonShown.previous === null) return undefined;
    const prevId = comparisonShown.previous.exam_id;
    const currId = comparisonShown.exam_id;
    const prevExam = summary?.perio_exams.find((item) => item.id === prevId) ?? perioExamCache.get(prevId);
    const currExam = perioExam?.id === currId ? perioExam : summary?.perio_exams.find((item) => item.id === currId);
    return {
      previousPctTenths: prevExam?.bleeding_pct_tenths ?? null,
      currentPctTenths: currExam?.bleeding_pct_tenths ?? null,
    };
  });
  const printedExam = $derived(surface === 'perio' && printRefusal(perioExam, '', false) === null ? perioExam : null);
  const reportLines = $derived.by(() => {
    if (printedExam === null || payload === null) return [];
    const context = reportContext(payload.as_of, payload.birth_date);
    const previousOn = comparisonShown?.previous?.exam_on;
    if (previousOn === undefined) return reportHeader(printedExam, context);
    return comparisonReportHeader(printedExam, previousOn, context);
  });
  const compareNotice = $derived(comparisonShown?.previous ? compareBlock(comparisonShown.previous.exam_on) : '');
  const examProbeBlock = $derived(
    compareNotice !== ''
      ? compareNotice
      : perioTakesReadings
        ? ''
        : perioExam?.status === 'finished'
          ? FINISHED_EXAM_REFUSAL
          : PAST_EXAM_REFUSAL,
  );
  const pendingCells = $derived(perioTakesReadings ? pendingSites(probeQueue) : NO_PENDING_CELLS);
  const probeBlock = $derived(probeSignedOutBlock !== '' ? probeSignedOutBlock : examProbeBlock);
  const viewingPast = $derived(payload !== null && today !== null && payload.as_of !== today);
  const viewedDay = $derived(viewingPast ? payload?.as_of ?? null : null);
  const offerPrimary = $derived(
    payload !== null &&
      today !== null &&
      offersPrimaryTeeth(payload.birth_date, today, payload.show_primary_teeth),
  );
  const selectedTeeth = $derived(
    selection.selected.flatMap((tooth) => (/^\d+$/.test(tooth) ? [Number(tooth)] : [])),
  );
  const missingTeeth = $derived(payload === null ? [] : missingPermanentTeeth(payload.teeth));
  const perioAbsent = $derived(
    perioAbsentFor(
      perioExam !== null && !perioTakesReadings ? perioExam.absent_teeth : null,
      surface === 'perio',
      payload === null ? [] : payload.teeth,
    ),
  );
  const perioNoReadings = $derived(noReadingsReasons(perioAbsent, payload === null ? [] : payload.teeth));
  const historyDates = $derived(payload?.history_dates ?? []);
  const showMouth = $derived(selection.selected.length === 0 && mouthPanelDecision(historyDates) === 'Mouth panel');
  const toothPanelTitle = $derived(showMouth ? MOUTH_TITLE : panelTitle(selection.selected));
  const toothPanelRows = $derived(
    showMouth
      ? mouthColumns(historyDates)
      : toothPanelColumns({
          teeth: selection.selected,
          entries,
          plannedItems,
          notes: notes ?? [],
          codes,
          timeZone: officeZone,
          viewedDay,
        }),
  );
  const dentition = $derived(
    prophyDentition(
      payload?.show_primary_teeth === true,
      summary?.identity?.birth_date ?? payload?.birth_date ?? null,
      today ?? payload?.as_of ?? '',
    ),
  );
  const wholeMouthChips = $derived(payload === null ? [] : wholeMouthRegions(payload));
  const lastUpdatedDate = $derived.by(() => {
    let latest: string | null = null;
    for (const entry of entries) {
      if (latest === null || entry.date > latest) latest = entry.date;
    }
    if (latest !== null) return latest;
    for (const stop of stops) {
      if (!stop.pinned && (latest === null || stop.date > latest)) latest = stop.date;
    }
    return latest;
  });
  const catalog = $derived(
    codeLookup(
      codes.map(
        (code): CatalogCode => ({
          id: code.id,
          code: code.code,
          label: code.label,
          treatmentArea: code.treatment_area,
          surfaceCount: code.surface_count,
          chartEffect: code.chart_effect,
        }),
      ),
      dentition,
    ),
  );

  function tracked<T>(work: Promise<T>): Promise<T> {
    readsInFlight += 1;
    reading = true;
    return work.finally(() => {
      readsInFlight -= 1;
      reading = readsInFlight > 0;
    });
  }

  function loading(): boolean {
    return reading || (payload === null && failure === '');
  }

  function beginRequest(): number {
    requestSerial += 1;
    return requestSerial;
  }

  function report(error: unknown, reloading = false, signOutOn401 = true) {
    if (error instanceof ApiError && error.status === 401 && signOutOn401) {
      onsignedout();
      return;
    }
    if (reloading) reloadFailure = 'The chart could not be loaded.';
    else failure = 'The chart could not be loaded.';
  }

  async function readNotes(id: string, ungated = breakGlassOpen): Promise<ChartNotePayload[] | null> {
    if (!ungated && !shellState.holds('note.view')) return null;
    try {
      return await chartNotes(id);
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return null;
    }
  }

  async function readMedicalHistory(id: string): Promise<MedicalHistoryPayload | null> {
    try {
      return await chartMedicalHistory(id);
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return null;
    }
  }

  async function readPrescriptions(id: string): Promise<PrescriptionPayload[] | null> {
    try {
      return await chartPrescriptions(id);
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return null;
    }
  }

  async function readDocuments(id: string): Promise<{ state: 'ready' | 'failed'; rows: DocumentPayload[] }> {
    try {
      return { state: 'ready', rows: await chartDocuments(id) };
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return { state: 'failed', rows: [] };
    }
  }

  function readSummary(id: string): Promise<ChartSummaryPayload | null> {
    return summaryOrNull(() => chartSummary(id));
  }

  async function readAllOfficePermissions(
    offices: { id: string }[],
  ): Promise<{ held: string[]; breakGlassPatients: string[]; byOffice: Map<string, PermissionsPayload> }> {
    const entries = await Promise.all(
      offices.map((office) =>
        readPermissions(office.id).then(
          (rows) => ({ officeId: office.id, rows }),
          (error: unknown) => {
            if (error instanceof ApiError && error.status === 401) throw error;
            return { officeId: office.id, rows: null as PermissionsPayload | null };
          },
        ),
      ),
    );
    const byOffice = new Map<string, PermissionsPayload>();
    const held: string[] = [];
    let breakGlassPatients: string[] = [];
    for (const entry of entries) {
      if (entry.rows === null) continue;
      byOffice.set(entry.officeId, entry.rows);
      held.push(...entry.rows.held);
      if (breakGlassPatients.length === 0 && entry.rows.break_glass_patients.length > 0) {
        breakGlassPatients = entry.rows.break_glass_patients;
      }
    }
    return { held: [...new Set(held)], breakGlassPatients, byOffice };
  }

  async function readOfficePermissions(office: string): Promise<PermissionsPayload | null> {
    if (office === '') return null;
    try {
      return await readPermissions(office);
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return null;
    }
  }

  async function readVisit(id: string, ungated = breakGlassOpen): Promise<{ visit: ChartVisitPayload | null; error: string }> {
    if (!ungated && !shellState.holds('schedule.view')) return { visit: null, error: '' };
    try {
      return { visit: await readTodaysVisit(id), error: '' };
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return { visit: null, error: failureText(error) };
    }
  }

  async function load(id: string, serial: number): Promise<void> {
    const needsProbe = !shellState.holds('chart.view');
    const visitReadInRound1 = needsProbe || shellState.holds('schedule.view');
    const notesReadInRound1 = needsProbe || shellState.holds('note.view');
    let probedHeader: ChartHeaderPayload | null = null;
    if (needsProbe) {
      try {
        probedHeader = await chartHeader(id);
      } catch (error: unknown) {
        if (serial !== requestSerial) return;
        if (error instanceof ApiError && error.status === 403) {
          onwithheld(id);
          return;
        }
        throw error;
      }
      if (serial !== requestSerial) return;
    }
    const [listed, plan, entryRows, catalog, plannedRows, offices, session, outcome, headerRow, noteRows, historyRow, prescriptionRows, summaryRow, documentRows] =
      await Promise.all([
        chartStops(id),
        latestPlanVersion(id),
        chartEntries(id),
        chartProcedureCodes(id),
        chartPlannedItems(id),
        listOffices(),
        readSession(),
        readVisit(id, visitReadInRound1),
        probedHeader === null ? chartHeader(id) : Promise.resolve(probedHeader),
        readNotes(id, notesReadInRound1),
        readMedicalHistory(id),
        readPrescriptions(id),
        readSummary(id),
        readDocuments(id),
      ]);
    if (serial !== requestSerial) return;
    const visitFailed = outcome.error !== '';
    const visit = outcome.visit;
    const office = visitFailed ? '' : visit?.office_id || offices[0]?.id || '';
    const pinnedStop = listed.find((stop) => stop.pinned)?.date ?? null;
    const statePromise = readChartState(id, plan.version_id);
    const officeInList = office !== '' && offices.some((entry) => entry.id === office);
    const [state, examRows, extraOfficePermissions, anyOffice] = await Promise.all([
      statePromise,
      pinnedStop === null
        ? statePromise.then((loaded) => readPerioExams(id, loaded.as_of))
        : readPerioExams(id, pinnedStop),
      office !== '' && !officeInList ? readOfficePermissions(office) : Promise.resolve(null),
      readAllOfficePermissions(offices),
    ]);
    if (serial !== requestSerial) return;
    const permissionRows = extraOfficePermissions ?? anyOffice.byOffice.get(office) ?? null;
    const windowOpen = (permissionRows?.break_glass_patients ?? anyOffice.breakGlassPatients).includes(headerRow.patient_id);
    const pinned = pinnedStop ?? state.as_of;
    const shownExamId = pickedExamId ?? defaultExam(examRows, pinned)?.id ?? null;
    const [exam, finalOutcome, finalNotes] = await Promise.all([
      shownExamId === null ? Promise.resolve(null) : readPerioExam(id, shownExamId),
      windowOpen && !visitReadInRound1 ? readVisit(id, true) : Promise.resolve(outcome),
      windowOpen && !notesReadInRound1 ? readNotes(id, true) : Promise.resolve(noteRows),
    ]);
    if (serial !== requestSerial) return;
    const comparedExam = comparing ? await compareRead(id, exam) : null;
    if (serial !== requestSerial) return;
    const finalVisitFailed = finalOutcome.error !== '';
    const finalVisit = finalOutcome.visit;
    const finalOffice = finalVisitFailed ? '' : finalVisit?.office_id || offices[0]?.id || '';
    const finalPermissions = finalVisitFailed
      ? null
      : finalOffice === office
        ? permissionRows
        : (anyOffice.byOffice.get(finalOffice) ?? null);
    const visits = finalVisitFailed || finalVisit === null ? [] : [finalVisit];
    const signedIn =
      !finalVisitFailed && session.provider_id && session.provider_name
        ? { id: session.provider_id, name: session.provider_name }
        : null;
    const provider = resolveChartProvider(visits, id, signedIn).provider ?? { id: '', name: '' };
    if (session.user_id !== probeUserId) {
      probeUserId = session.user_id;
      probePrefs = loadProbePrefs(session.user_id);
    }
    void readPerioThresholds()
      .then((res) => {
        if (serial !== requestSerial) return;
        perioThresholds = { warnMm: res.perio_warn_mm, alertMm: res.perio_alert_mm };
      })
      .catch(() => undefined);
    breakGlassOpen = windowOpen;
    header = headerRow;
    summary = summaryRow;
    heldAnywhere = anyOffice.held;
    todaysVisit = finalVisitFailed ? null : finalVisit;
    notes = finalNotes;
    medicalHistory = historyRow;
    prescriptions = prescriptionRows;
    documents = documentRows;
    visitAppointmentId = finalVisit?.appointment_id ?? null;
    stops = listed;
    planVersionId = plan.version_id;
    today = pinned;
    entries = entryRows;
    if (selectedEntryId !== null && !entryRows.some((entry) => entry.id === selectedEntryId)) {
      selectedEntryId = null;
    }
    codes = catalog.codes;
    codeEdition = postedCodeEdition(catalog.code_edition);
    plannedItems = plannedRows;
    officeId = finalOffice;
    officeZone = offices.find((item) => item.id === finalOffice)?.timezone ?? 'UTC';
    if (!finalVisitFailed && finalVisit !== null) shellState.setOfficeId(finalVisit.office_id);
    providerId = provider.id;
    providerName = provider.name;
    holders = finalPermissions?.holders ?? {};
    heldAtOffice = finalPermissions?.held ?? [];
    perioExam = exam;
    if (exam !== null) perioExamCache.set(exam.id, exam);
    perioExams = examRows;
    perioSummaryDirty = false;
    settleComparison(comparedExam);
    visitBlock = finalOutcome.error;
    procedureBlock = finalOutcome.error;
    failure = '';
    reloadFailure = '';
    payload = state;
    menu = null;
    if (dataFlowOpen) commandMenu.close();
    reloads += 1;
    loads += 1;
  }

  async function compareRead(id: string, exam: PerioExamPayload | null): Promise<CompareRead> {
    if (exam === null) return { comparison: null, refusal: NO_EXAM_TO_COMPARE };
    if (exam.status === 'entered_in_error') return { comparison: null, refusal: EXAM_IN_ERROR_NOTHING_TO_COMPARE };
    try {
      const read = await readPerioComparison(id, exam.id);
      if (read.previous === null) return { comparison: null, refusal: NO_PREVIOUS_EXAM_TO_COMPARE };
      return { comparison: read, refusal: '' };
    } catch (error: unknown) {
      if (error instanceof ApiError && error.status === 401) throw error;
      return { comparison: null, refusal: COMPARE_READ_FAILED };
    }
  }

  function settleComparison(read: CompareRead | null) {
    if (!comparing) return;
    if (read?.comparison) {
      perioComparison = read.comparison;
      return;
    }
    comparing = false;
    compareGraphOpen = false;
    perioComparison = null;
    if (read !== null) statusLine = read.refusal;
  }

  function endComparison() {
    compareRequest += 1;
    compareReading = false;
    comparing = false;
    compareGraphOpen = false;
    perioComparison = null;
  }

  async function toggleCompareGraph(): Promise<void> {
    if (compareGraphOpen) {
      compareGraphOpen = false;
      return;
    }
    if (comparisonShown !== null) {
      compareGraphOpen = true;
      return;
    }
    await toggleCompare();
    if (comparisonShown !== null) compareGraphOpen = true;
  }

  function downloadJson(data: unknown, filename: string): void {
    const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
    URL.revokeObjectURL(url);
  }

  function showNoticeToast(message: string): void {
    toast = { kind: 'notice', message };
    toastHeld = { ...toastHeld, deadline: toastHeld.pointer || toastHeld.focus ? null : performance.now() + TOAST_MS };
    scheduleToast();
  }

  async function downloadPerioExport(): Promise<void> {
    if (perioExam === null) {
      statusLine = 'No perio exam to export.';
      return;
    }
    statusLine = '';
    const id = chartId;
    const exam = perioExam;
    const serial = requestSerial;
    exportRequest += 1;
    const request = exportRequest;
    try {
      const exported = await exportPerioExam(id, exam.id);
      if (request !== exportRequest || serial !== requestSerial || chartId !== id || perioExam !== exam) return;
      downloadJson(exported, `perio-exam-${exported.exam_on}.json`);
      const name = header?.patient_name ?? 'patient';
      showNoticeToast(`Exported perio exam JSON for ${name}.`);
    } catch (error: unknown) {
      if (request !== exportRequest || serial !== requestSerial || chartId !== id || perioExam !== exam) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = failureText(error);
    }
  }

  async function toggleCompare(): Promise<void> {
    if (compareReading) {
      compareRequest += 1;
      compareReading = false;
      return;
    }
    if (comparing) {
      endComparison();
      return;
    }
    statusLine = '';
    const exam = perioExam;
    compareRequest += 1;
    const request = compareRequest;
    compareReading = true;
    let read: CompareRead;
    try {
      read = await compareRead(chartId, exam);
    } catch (error: unknown) {
      if (request === compareRequest) compareReading = false;
      report(error);
      return;
    }
    if (request !== compareRequest) return;
    compareReading = false;
    if (perioExam !== exam) {
      await toggleCompare();
      return;
    }
    if (read.comparison === null) {
      statusLine = read.refusal;
      return;
    }
    perioComparison = read.comparison;
    comparing = true;
  }

  async function printExam(): Promise<void> {
    const refusal = printRefusal(perioExam, heldGuardSentence(probeQueue), readingsInFlight(probeQueue));
    if (refusal !== null) {
      statusLine = refusal;
      return;
    }
    statusLine = '';
    const id = chartId;
    const exam = perioExam;
    const serial = requestSerial;
    printRequest += 1;
    const request = printRequest;
    try {
      await recordPerioPrint(id);
    } catch (error: unknown) {
      if (request !== printRequest || serial !== requestSerial || chartId !== id || perioExam !== exam) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = failureText(error);
      return;
    }
    if (request !== printRequest || serial !== requestSerial || chartId !== id || perioExam !== exam || surface !== 'perio') return;
    window.print();
  }

  function reportContext(asOf: string, birthDate: string | null): ReportContext {
    return {
      patientName: header?.patient_name ?? '',
      birthDate,
      chartNumber: header?.chart_number ?? null,
      today: today ?? asOf,
      timeZone: officeZone,
    };
  }

  async function pickPerioExam(examId: string | null): Promise<void> {
    const takingId = defaultExam(perioExams, today)?.id ?? null;
    pickedExamId = examId === takingId ? null : examId;
    perioSelected = [];
    const shownId = pickedExamId ?? takingId;
    pickRequest += 1;
    const request = pickRequest;
    try {
      const next = shownId === null ? null : await readPerioExam(chartId, shownId);
      const comparedExam = comparing ? await compareRead(chartId, next) : null;
      if (request !== pickRequest) return;
      perioExam = next;
      settleComparison(comparedExam);
    } catch (error) {
      if (request !== pickRequest) return;
      report(error);
    }
  }

  type PerioReloadOptions = {
    examId?: string | null;
    refreshList?: boolean;
    refreshSummary?: boolean;
  };

  async function loadPerio(id: string, serial: number, options: PerioReloadOptions = {}): Promise<void> {
    if (payload === null || today === null) {
      return load(id, serial);
    }
    const asOf = today;
    const explicitExamId = options.examId !== undefined ? options.examId : undefined;
    const knownExamId =
      explicitExamId !== undefined
        ? explicitExamId
        : (perioExam?.id ?? pickedExamId ?? defaultExam(perioExams, asOf)?.id ?? null);
    if (knownExamId !== null) perioExamCache.delete(knownExamId);
    if (perioExam !== null) perioExamCache.delete(perioExam.id);
    const isNewExam = knownExamId !== null && !perioExams.some((item) => item.id === knownExamId);
    const needList = options.refreshList === true || knownExamId === null || isNewExam;
    const needSummary = options.refreshSummary === true || isNewExam || surface !== 'perio';
    if (!needList && !needSummary && knownExamId !== null) {
      const exam = await readPerioExam(id, knownExamId);
      if (serial !== requestSerial) return;
      const comparedExam = comparing ? await compareRead(id, exam) : null;
      if (serial !== requestSerial) return;
      perioExamCache.set(exam.id, exam);
      perioExam = exam;
      perioSummaryDirty = true;
      settleComparison(comparedExam);
      failure = '';
      reloadFailure = '';
      menu = null;
      if (dataFlowOpen) commandMenu.close();
      reloads += 1;
      return;
    }
    const needStops = isNewExam && !stops.some((stop) => stop.date === asOf);
    const fetchKnownInRound1 = knownExamId !== null && options.refreshList !== true;
    const [examRows, summaryRow, stopRows, round1Exam] = await Promise.all([
      needList ? readPerioExams(id, asOf) : Promise.resolve(perioExams),
      needSummary ? readSummary(id) : Promise.resolve(summary),
      needStops ? chartStops(id) : Promise.resolve(stops),
      fetchKnownInRound1 ? readPerioExam(id, knownExamId) : Promise.resolve(null),
    ]);
    if (serial !== requestSerial) return;
    let exam = round1Exam;
    if (!fetchKnownInRound1) {
      const shownExamId =
        explicitExamId !== undefined && explicitExamId !== null
          ? explicitExamId
          : (pickedExamId ?? defaultExam(examRows, asOf)?.id ?? null);
      exam = shownExamId === null ? null : await readPerioExam(id, shownExamId);
      if (serial !== requestSerial) return;
    }
    const comparedExam = comparing ? await compareRead(id, exam) : null;
    if (serial !== requestSerial) return;
    if (exam !== null) perioExamCache.set(exam.id, exam);
    perioExam = exam;
    perioExams = examRows;
    if (needSummary) {
      summary = summaryRow;
      perioSummaryDirty = false;
    } else {
      perioSummaryDirty = true;
    }
    if (needStops) stops = stopRows;
    settleComparison(comparedExam);
    failure = '';
    reloadFailure = '';
    menu = null;
    if (dataFlowOpen) commandMenu.close();
    reloads += 1;
  }

  async function loadClinical(id: string, serial: number): Promise<void> {
    if (payload === null) {
      return load(id, serial);
    }
    const [listed, plan, entryRows, plannedRows, summaryRow] = await Promise.all([
      chartStops(id),
      latestPlanVersion(id),
      chartEntries(id),
      chartPlannedItems(id),
      readSummary(id),
    ]);
    if (serial !== requestSerial) return;
    const state = await readChartState(id, plan.version_id);
    if (serial !== requestSerial) return;
    const pinned = listed.find((stop) => stop.pinned)?.date ?? state.as_of;
    summary = summaryRow;
    perioSummaryDirty = false;
    stops = listed;
    planVersionId = plan.version_id;
    today = pinned;
    entries = entryRows;
    if (selectedEntryId !== null && !entryRows.some((entry) => entry.id === selectedEntryId)) {
      selectedEntryId = null;
    }
    plannedItems = plannedRows;
    failure = '';
    reloadFailure = '';
    payload = state;
    menu = null;
    if (dataFlowOpen) commandMenu.close();
    reloads += 1;
  }

  export function reloadChart(signOutOn401 = true): Promise<void> {
    const serial = beginRequest();
    return tracked(load(chartId, serial)).catch((error: unknown) => {
      if (serial !== requestSerial) return;
      report(error, true, signOutOn401);
      throw error;
    });
  }

  function reloadPerio(options: PerioReloadOptions = {}, signOutOn401 = true): Promise<void> {
    const serial = beginRequest();
    return tracked(loadPerio(chartId, serial, options)).catch((error: unknown) => {
      if (serial !== requestSerial) return;
      report(error, true, signOutOn401);
      throw error;
    });
  }

  function reloadClinical(signOutOn401 = true): Promise<void> {
    const serial = beginRequest();
    return tracked(loadClinical(chartId, serial)).catch((error: unknown) => {
      if (serial !== requestSerial) return;
      report(error, true, signOutOn401);
      throw error;
    });
  }

  function reloadFromQuickLine(scope?: ReloadScope): Promise<void> {
    if (scope?.kind === 'perio') {
      return reloadPerio(
        {
          examId: scope.examId,
          refreshList: scope.refreshList,
          refreshSummary: scope.refreshSummary,
        },
        false,
      );
    }
    if (scope?.kind === 'clinical') {
      return reloadClinical(false);
    }
    return reloadChart(false);
  }

  $effect(() => {
    const id = chartId;
    const serial = beginRequest();
    payload = null;
    header = null;
    summary = null;
    todaysVisit = null;
    heldAnywhere = [];
    breakGlassOpen = false;
    notes = null;
    medicalHistory = null;
    prescriptions = null;
    visitAppointmentId = null;
    failure = '';
    reloadFailure = '';
    stops = [];
    today = null;
    planVersionId = null;
    entries = [];
    codes = [];
    codeEdition = '';
    plannedItems = [];
    officeId = '';
    providerId = '';
    providerName = '';
    holders = {};
    heldAtOffice = [];
    perioExam = null;
    perioExams = [];
    perioExamCache.clear();
    perioSummaryDirty = false;
    perioConflict = null;
    endComparison();
    showPerioErrors = false;
    perioPatientView = false;
    perioSelected = [];
    pickedExamId = null;
    pickRequest += 1;
    printRequest += 1;
    exportRequest += 1;
    surface = 'chart';
    selection = emptySelection();
    selectedEntryId = null;
    toothCard = null;
    menu = null;
    historyListOpen = false;
    commandMenu.close();
    statusLine = '';
    visitBlock = '';
    procedureBlock = '';
    run = null;
    launch = { id: 0, kind: 'focus', digit: '' };
    dismissToast();
    lastUndo = null;
    saving = false;
    saveSerial += 1;
    tracked(load(id, serial)).catch((error: unknown) => {
      if (serial !== requestSerial) return;
      report(error);
    });
    return () => {
      requestSerial += 1;
    };
  });

  async function refresh(serial: number, asOf: string): Promise<boolean> {
    const onToday = today !== null && asOf === today;
    const state = await tracked(onToday ? readChartState(chartId, planVersionId) : readChartStateAsOf(chartId, asOf));
    if (serial !== requestSerial) return false;
    failure = '';
    reloadFailure = '';
    payload = state;
    reloads += 1;
    return true;
  }

  async function setPrimary(show: boolean) {
    if (payload === null || saving) return;
    const asOf = payload.as_of;
    const serial = beginRequest();
    saving = true;
    saveSerial += 1;
    const save = saveSerial;
    failure = '';
    try {
      const result = await runChartCommand(chartId, newIdempotencyKey(), {
        command: 'set_show_primary_teeth',
        show,
      });
      if (serial !== requestSerial) return;
      if (!(await refresh(serial, asOf))) return;
      if (result.undoable) lastUndo = { kind: 'primary', commandId: result.command_id };
      dismissToast();
      if (result.undoable) toast = { kind: 'primary', commandId: result.command_id };
    } catch (error) {
      if (serial !== requestSerial) return;
      report(error);
      await refresh(serial, asOf).catch(() => undefined);
    } finally {
      if (save === saveSerial) saving = false;
    }
  }

  $effect(() => () => window.clearTimeout(toastTimer));

  function scheduleToast() {
    window.clearTimeout(toastTimer);
    if (toastHeld.deadline === null) return;
    toastTimer = window.setTimeout(() => {
      toast = null;
    }, Math.max(0, toastHeld.deadline - performance.now()));
  }

  function dismissToast() {
    toast = null;
    toastHeld = { pointer: false, focus: false, deadline: null };
    window.clearTimeout(toastTimer);
  }

  function holdToast(source: 'pointer' | 'focus', held: boolean) {
    toastHeld = toastHold(toastHeld, source, held, performance.now(), TOAST_MS);
    scheduleToast();
  }

  function onQuickNotice(notice: QuickLineNotice) {
    if (notice.undo) lastUndo = { kind: 'entry' };
    toast = { kind: 'recorded', ...notice };
    toastHeld = { ...toastHeld, deadline: toastHeld.pointer || toastHeld.focus ? null : performance.now() + TOAST_MS };
    scheduleToast();
  }

  async function undoPrimary(commandId: string) {
    if (payload === null || saving) return;
    const asOf = payload.as_of;
    const serial = beginRequest();
    saving = true;
    saveSerial += 1;
    const save = saveSerial;
    failure = '';
    try {
      await runChartCommand(chartId, newIdempotencyKey(), {
        command: 'undo_show_primary_teeth',
        undone_command_id: commandId,
      });
      if (serial !== requestSerial) return;
      if (!(await refresh(serial, asOf))) return;
      if (toast?.kind === 'primary') toast = null;
      lastUndo = null;
    } catch (error) {
      if (serial !== requestSerial) return;
      report(error);
    } finally {
      if (save === saveSerial) saving = false;
    }
  }

  function showDate(date: string) {
    if (payload?.as_of === date) return;
    const id = chartId;
    const serial = beginRequest();
    const onToday = today !== null && date === today;
    const pending = tracked(onToday ? readChartState(id, planVersionId) : readChartStateAsOf(id, date));
    pending
      .then((state) => {
        if (serial !== requestSerial) return;
        failure = '';
        reloadFailure = '';
        payload = state;
        reloads += 1;
      })
      .catch((error: unknown) => {
        if (serial !== requestSerial) return;
        report(error);
      });
  }

  function step(direction: StepDirection) {
    if (payload === null || today === null) return;
    showDate(stepStop(strip.map((stop) => stop.date), payload.as_of, direction));
  }

  function isTextField(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target.isContentEditable) return true;
    if (target instanceof HTMLTextAreaElement) return true;
    if (target instanceof HTMLInputElement) {
      const type = target.type.toLowerCase();
      return type !== 'button' && type !== 'submit' && type !== 'reset' && type !== 'checkbox' && type !== 'radio';
    }
    return false;
  }

  function deleteKeyTarget(target: EventTarget | null): DeleteKeyTarget {
    if (!(target instanceof Element)) {
      return { tagName: '', inputType: null, contentEditable: false };
    }
    return {
      tagName: target.tagName,
      inputType: target instanceof HTMLInputElement ? target.type : null,
      contentEditable: target instanceof HTMLElement ? target.isContentEditable : false,
    };
  }

  function targetInContextMenu(target: EventTarget | null): boolean {
    return target instanceof Element && target.closest('[data-testid="chart-context-menu"]') !== null;
  }

  $effect(() => {
    if (payload && loadedChart !== chartId) {
      loadedChart = chartId;
      legendOpen = false;
      wholeMouthOpen = false;
      root?.focus();
    }
  });

  function focusChart(event: PointerEvent) {
    if (event.target instanceof Element) {
      if (wholeMouthOpen && !event.target.closest('.wm-trigger-wrap')) wholeMouthOpen = false;
      if (legendOpen && !event.target.closest('.legend-trigger-wrap')) legendOpen = false;
    }
    if (event.target instanceof HTMLButtonElement) return;
    if (isTextField(event.target)) return;
    root?.focus();
  }

  function arm(kind: QuickLineLaunch['kind'], digit = '') {
    launch = { id: launch.id + 1, kind, digit };
  }

  const cardRows = $derived(toothCard === null ? [] : orderToothHistory(entries, toothCard.tooth));
  const cardImages = $derived(toothCard === null ? [] : toothImageRows(cardDocuments.rows, toothCard.tooth, today ?? ''));
  const selectedToothImages = $derived(imagesForTeeth(documents.rows, selection.selected, today ?? ''));

  async function openToothCard(tooth: string, origin: { x: number; y: number }) {
    menu = null;
    cardSerial += 1;
    const serial = cardSerial;
    cardDocuments = { state: 'loading', rows: [] };
    toothCard = { tooth, ...origin };
    let next: typeof cardDocuments;
    try {
      next = { state: 'ready', rows: await chartDocuments(chartId) };
    } catch {
      next = { state: 'failed', rows: [] };
    }
    if (serial === cardSerial) cardDocuments = next;
  }

  function openToothCardByKey() {
    if (selectedTeeth.length !== 1) {
      statusLine = ONE_TOOTH_FOR_CARD;
      return;
    }
    const tooth = String(selectedTeeth[0]);
    const anchor = root?.querySelector(`[data-testid="tooth-number-${tooth}"]`)?.getBoundingClientRect();
    statusLine = '';
    void openToothCard(tooth, { x: anchor?.left ?? 0, y: anchor?.bottom ?? 0 });
  }

  function closeToothCard() {
    toothCard = null;
    root?.focus();
  }

  $effect(() => {
    if (surface !== 'perio') endComparison();
    if (surface === 'chart' && perioSummaryDirty && chartId !== '') {
      perioSummaryDirty = false;
      const id = chartId;
      void rereadSummary(id).catch(() => undefined);
    }
  });

  function openPerio() {
    toothCard = null;
    surface = 'perio';
  }

  function choosePanelEntry(id: string) {
    selectedEntryId = id;
    toothCard = null;
    menu = null;
    root?.focus();
  }

  function chooseCardEntry(id: string) {
    selectedEntryId = id;
    toothCard = null;
    root?.focus();
  }

  function onTooth(tooth: string, event: MouseEvent | KeyboardEvent) {
    selection = clickTooth(selection, tooth, {
      shift: event.shiftKey,
      toggle: event.metaKey || event.ctrlKey,
    });
    if (event.shiftKey || event.metaKey || event.ctrlKey) {
      toothCard = null;
      return;
    }
    const picked = selectionForTooth(entries, tooth);
    if (picked.action === 'choose' && event instanceof MouseEvent) {
      selectedEntryId = null;
      openToothCard(tooth, menuOrigin(event));
      return;
    }
    selectedEntryId = null;
    toothCard = null;
  }

  function onGlyph(glyphId: string, event: MouseEvent) {
    const tooth = toothOfGlyph(glyphId);
    if (tooth) {
      selection = clickTooth(selection, tooth, {
        shift: event.shiftKey,
        toggle: event.metaKey || event.ctrlKey,
      });
    }
    if (payload === null) return;
    const picked = selectionForGlyph(payload, entries, glyphId);
    if (picked.action === 'select') {
      selectedEntryId = picked.entryId;
      toothCard = null;
      root?.focus();
      return;
    }
    if (picked.action === 'choose') {
      selectedEntryId = null;
      openToothCard(picked.tooth, menuOrigin(event));
      return;
    }
    selectedEntryId = null;
    toothCard = null;
  }

  function onGlyphContext(glyphId: string, event: MouseEvent) {
    const tooth = toothOfGlyph(glyphId);
    if (tooth) selection = clickTooth(selection, tooth, { shift: false, toggle: false });
    if (payload === null) return;
    const picked = selectionForGlyph(payload, entries, glyphId);
    if (picked.action === 'choose') {
      selectedEntryId = null;
      openToothCard(picked.tooth, menuOrigin(event));
      return;
    }
    if (picked.action !== 'select') {
      if (tooth) onToothContext(tooth, event);
      return;
    }
    const entry = entries.find((item) => item.id === picked.entryId);
    if (!entry) return;
    selectedEntryId = entry.id;
    toothCard = null;
    root?.focus();
    const rows = entryContextRows(entry);
    if (rows.length === 0) {
      menu = null;
      const decision = deleteDecision(entry);
      if (decision.action === 'none') statusLine = decision.reason;
      return;
    }
    menu = { ...menuOrigin(event), rows };
  }

  function entryCaption(entry: ChartEntryPayload): string {
    const place = entry.tooth ? `#${entry.tooth}` : '';
    const name =
      entry.label !== '' ? entry.label : [entry.material ?? '', entry.kind].filter((part) => part !== '').join(' ');
    return [name, entry.surfaces ?? '', place].filter((part) => part !== '').join(' ');
  }

  function readOnlyStatus(): string {
    return payload ? readOnlyLine(payload.as_of) : '';
  }

  function blockedReason(entry: ChartEntryPayload): string {
    const decision = deleteDecision(entry);
    if (decision.action === 'none') return decision.reason;
    return entry.enter_in_error_refusal ?? 'This entry cannot be removed.';
  }

  function selectedEntry(): ChartEntryPayload | null {
    return entries.find((entry) => entry.id === selectedEntryId) ?? null;
  }

  function lineAllowed(line: string): boolean {
    if (payload === null || today === null) return false;
    return parse(line, {
      selection: selectedTeeth,
      perioTab: false,
      chartId,
      today,
      providerId,
      officeId,
      codeEdition,
      codes: catalog,
      plannedItems: plannedItems.map((item) => ({
        planItemId: item.plan_item_id,
        procedureCodeId: item.procedure_code_id,
        target: item.target,
        label: item.label,
      })),
      entries: entries.map(entryRef),
    }).ok;
  }

  function menuOrigin(event: MouseEvent): { x: number; y: number } {
    const pad = 8;
    const maxX = Math.max(pad, window.innerWidth - 240);
    const maxY = Math.max(pad, window.innerHeight - 320);
    return {
      x: Math.min(Math.max(event.clientX, pad), maxX),
      y: Math.min(Math.max(event.clientY, pad), maxY),
    };
  }

  function closeMenu() {
    menu = null;
    root?.focus();
  }

  function postLine(line: string) {
    runSerial += 1;
    run = { id: runSerial, kind: 'line', line };
  }

  function postCommands(preview: string, commands: CoreCommand[]) {
    runSerial += 1;
    run = { id: runSerial, kind: 'commands', preview, commands };
  }

  function undoCommand(commandId: string): CoreCommand {
    return { command: 'undo', undone_command_id: commandId, reason: DEFAULT_UNDO_REASON };
  }

  function errorCommand(entry: ChartEntryPayload, reason: string): CoreCommand {
    const stream = entry.stream === 'procedure' ? { procedure: entry.id } : { finding: entry.id };
    return { command: 'enter_in_error', stream, reason };
  }

  function onToothContext(tooth: string, event: MouseEvent) {
    selection = clickTooth(selection, tooth, { shift: false, toggle: false });
    selectedEntryId = null;
    toothCard = null;
    const rows = toothContextRows(tooth, heldAnywhere, lineAllowed);
    if (rows.length === 0) {
      menu = null;
      return;
    }
    menu = { ...menuOrigin(event), rows };
  }

  const toothOptions: SelectOption[] = [];
  for (let tooth = 1; tooth <= 32; tooth += 1) {
    const id = String(tooth);
    toothOptions.push({ id, label: `#${id}` });
  }

  const NEW_EXAM = 'new';

  async function chooseExam(): Promise<void> {
    const options: SelectOption[] = splitExams(perioExams, showPerioErrors).visible.map((exam, index) => ({
      id: exam.id,
      label: describeExam(exam),
      key: index < 9 ? String(index + 1) : undefined,
      glyph: 'rows',
    }));
    if (today !== null && defaultExam(perioExams, today) === undefined) {
      options.unshift({ id: NEW_EXAM, label: newExamLabel(today), glyph: 'rows' });
    }
    const errorCount = splitExams(perioExams, showPerioErrors).errorCount;
    if (errorCount > 0) {
      options.push({ id: 'toggle-errors', label: `${errorCount} entered in error`, key: 'e', glyph: 'rows' });
    }
    try {
      const picked = await commandMenu.select(options, { prompt: 'Perio exam' });
      if (picked === 'toggle-errors') {
        showPerioErrors = !showPerioErrors;
        await chooseExam();
        return;
      }
      if (typeof picked !== 'string') return;
      await pickPerioExam(picked === NEW_EXAM ? null : picked);
    } catch (error) {
      if (error instanceof MenuCancel) return;
      throw error;
    }
  }

  async function chooseEntryDate(): Promise<void> {
    let text = '';
    try {
      text = await commandMenu.input('Entry date');
    } catch (error) {
      if (error instanceof MenuCancel) return;
      throw error;
    }
    const date = entryDateOf(text);
    if (date === null) {
      statusLine = ENTRY_DATE_REFUSAL;
      return;
    }
    statusLine = '';
    entryDateRequest = { id: entryDateRequest.id + 1, date };
  }

  const menuRun = chartRun({
    record_chart: (ctx) => {
      if (ctx.route === undefined || ctx.route === '') return;
      void finishChartRoute(ctx.route);
    },
    goto_schedule: () => onback(),
    goto_recall: () => onrecall(),
    open_patient_chart: (ctx) => {
      const patient = ctx.current;
      if (patient == null) return;
      if (patient.chartId === null) {
        statusLine = noChartText(displayName(patient.name ?? UNNAMED_PATIENT_LABEL, ctx.privacy === true));
        return;
      }
      statusLine = '';
      if (patient.chartId === chartId) void reloadChart().catch(() => undefined);
      onopenchart(patient.chartId);
    },
    book_appointment: () => onintent({ type: 'book' }),
    book_from_plan: () => onintent({ type: 'book_plan' }),
    show_next_visit: (ctx) => {
      const visit = ctx.current?.nextVisit;
      if (visit != null) onintent({ type: 'next_visit', visit });
    },
    undo_last: () => {
      if (lastUndo?.kind === 'primary') void undoPrimary(lastUndo.commandId);
      else if (lastUndo?.kind === 'entry') {
        runSerial += 1;
        run = { id: runSerial, kind: 'undo' };
      }
    },
    view_primary: () => {
      if (payload !== null) void setPrimary(!payload.show_primary_teeth);
    },
    view_exam: () => {
      void chooseExam();
    },
    view_compare: () => void toggleCompare(),
    view_compare_graph: () => void toggleCompareGraph(),
    view_export_perio: () => void downloadPerioExport(),
    view_print_exam: () => void printExam(),
    view_exam_versions: () => {
      if (perioExam === null) {
        statusLine = 'No perio exam to inspect.';
        return;
      }
      statusLine = '';
      onopenperiohistory(chartId, perioExam.id, header?.patient_name ?? '', officeZone);
    },
    view_entry_date: () => {
      void chooseEntryDate();
    },
    view_tooth: () => openToothCardByKey(),
    view_staging_evidence: () => void runStagingEvidencePanel(),
    view_srp_recommendations: () => void runSrpRecommendationsPanel(),
    view_skip_implants: () => setProbePrefs({ ...probePrefs, skipImplants: !probePrefs.skipImplants }),
    view_alternate_recession: () =>
      setProbePrefs({ ...probePrefs, alternateRecession: !probePrefs.alternateRecession }),
    note_write: () => void runNote(runWrite),
    note_sign: () => void runNote(runSign),
    note_correct: () => void runNote(runCorrect),
    history_allergy: () => void runHistory(runAllergy),
    history_medication: () => void runHistory(runMedication),
    history_no_known_allergies: () => void runHistory(runNoKnownAllergies),
    history_reviewed: () => void runHistory(runReviewed),
    history_acknowledge: () => void runHistory(runAcknowledge),
    history_vitals: () => void runHistory(runVitals),
    history_risk_flag: () => void runHistory(runRiskFlag),
    history_premed_taken: () => void runHistory(runPremedTaken),
    history_ended: () => void runHistory(runEnded),
    history_correct: () => void runHistory(runHistoryCorrect),
    history_entered_in_error: () => void runHistory(runEnteredInError),
    plan_accept: () => void runPlan(runAcceptItems),
    plan_decline: () => void runPlan(runDeclineItem),
    plan_refer: () => void runPlan(runReferItem),
    plan_phase_target: () => void runPlan(runPhaseTarget),
    plan_alternatives: () => void runPlan(runOfferAlternatives),
    lab_send: () => void runLab(runSendLabCase),
    lab_at_lab: () => void runLab(runAtLabCase),
    lab_shipped: () => void runLab(runShippedLabCase),
    lab_receive: () => void runLab(runReceiveLabCase),
    lab_invoice: () => void runLab(runLabInvoice),
    lab_seat_visit: () => void runLab(runLabSeatVisit),
    referral_send: () => void runReferral(runSendReferral, 'summary'),
    referral_status: () => void runReferral(runUpdateReferralStatus, 'summary'),
    referral_report: () => void runReferral(runFileSpecialistReport, 'chart'),
    referral_consult_report: () => void runReferral(runSendConsultReport, 'none'),
    perio_stage: () => void runPerioStage(),
    perio_finish: () => void runPerioFinish(),
    perio_carry: () => void runPerioCarry(),
    perio_revise: () => void runPerioCorrection(runRevisePerio),
    perio_exam_error: () => void runPerioCorrection(runPerioExamError),
    image_attach: () => void runImage(),
    prescription_write: () => void runPrescription(runWritePrescription),
    prescription_annotate: () => void runPrescription(runAnnotatePrescription),
    probe_send: () => {
      if (!probeActionAllowed('retry')) return;
      runSerial += 1;
      run = { id: runSerial, kind: 'probe_send' };
    },
    probe_discard: () => void discardUnsaved(),
    probe_sign_in: () => {
      if (probeActionAllowed('sign_in')) onsignedout();
    },
  });

  const PROMPT_DISCARD_UNSAVED = 'Discard readings';

  function probeActionAllowed(action: ProbeAction): boolean {
    return allowedActions(probeQueue).includes(action);
  }

  function dropUnsaved(): boolean {
    const step = transition(probeQueue, { type: 'discard' });
    if (step === null) return false;
    probeQueue = step.queue;
    probePending = new Map();
    return true;
  }

  async function discardUnsaved(): Promise<void> {
    if (!probeActionAllowed('discard')) return;
    try {
      await confirm({ menu: commandMenu }, PROMPT_DISCARD_UNSAVED, discardConfirmSentence(probeQueue.entries.length, header?.patient_name ?? ''));
    } catch (error) {
      if (error instanceof MenuCancel) return;
      throw error;
    }
    if (!dropUnsaved()) return;
    await reloadPerio({ refreshList: true, refreshSummary: false }).catch(() => undefined);
  }

  function heldRefusal(): boolean {
    const sentence = heldGuardSentence(probeQueue);
    if (sentence === '') return false;
    statusLine = sentence;
    return true;
  }

  function setProbePrefs(prefs: PerioProbePrefs) {
    probePrefs = prefs;
    if (probeUserId !== '') saveProbePrefs(probeUserId, prefs);
  }

  function onProbeScriptChange(script: ProbeScript) {
    setProbePrefs({
      ...probePrefs,
      scriptId: script.id,
      customPasses:
        script.id === 'custom' && script.customPasses && script.customPasses.length > 0
          ? script.customPasses.map((pass) => ({ ...pass }))
          : probePrefs.customPasses,
    });
  }

  async function onPerioThresholdsChange(next: PerioThresholds) {
    perioThresholdError = '';
    try {
      const saved = await setPerioThresholds({
        idempotency_key: crypto.randomUUID(),
        perio_warn_mm: next.warnMm,
        perio_alert_mm: next.alertMm,
      });
      perioThresholds = { warnMm: saved.perio_warn_mm, alertMm: saved.perio_alert_mm };
    } catch (error) {
      perioThresholdError = error instanceof Error ? error.message : 'Unable to save thresholds.';
    }
  }

  async function onInspectPerioSite(site: ProbeSite | null) {
    siteHistorySerial += 1;
    const serial = siteHistorySerial;
    if (site === null || chartId === '') {
      siteHistoryRows = [];
      siteHistoryLoading = false;
      return;
    }
    const candidates = perioExams
      .filter((exam) => exam.status !== 'entered_in_error')
      .slice(0, 6);
    if (candidates.length === 0) {
      siteHistoryRows = [];
      siteHistoryLoading = false;
      return;
    }
    if (perioExam !== null) perioExamCache.set(perioExam.id, perioExam);
    siteHistoryLoading = true;
    try {
      const loaded = await Promise.all(
        candidates.map(async (exam) => {
          if (perioExam !== null && perioExam.id === exam.id) return perioExam;
          const cached = perioExamCache.get(exam.id);
          if (cached) return cached;
          const fetched = await readPerioExam(chartId, exam.id);
          perioExamCache.set(exam.id, fetched);
          return fetched;
        }),
      );
      if (serial !== siteHistorySerial) return;
      siteHistoryRows = loaded.map((exam) => {
        const match = exam.sites.find((row) => row.tooth === site.tooth && row.site === site.site);
        return {
          examId: exam.id,
          examOn: exam.exam_on,
          depthMm: match?.depth_mm ?? null,
          underThreshold: match?.under_threshold ?? false,
          recessionMm: match?.recession_mm ?? null,
          calMm: match?.cal_mm ?? null,
          bleeding: match?.bleeding ?? false,
          plaque: match?.plaque ?? false,
          calculus: match?.calculus ?? false,
        };
      });
    } catch {
      if (serial === siteHistorySerial) siteHistoryRows = [];
    } finally {
      if (serial === siteHistorySerial) siteHistoryLoading = false;
    }
  }

  function chartMenuContext(): MenuContext {
    return {
      permissions: heldAnywhere,
      officePermissions: heldAtOffice,
      holders,
      screen: surface === 'perio' ? 'perio' : 'chart',
      teeth: selectedTeeth,
      selection: selectedTeeth.join(' '),
      primaryOffered: offerPrimary,
      primaryShown: payload?.show_primary_teeth === true,
      undoAvailable: lastUndo !== null,
      hasPerioExam: (summary?.perio_exams.length ?? 0) > 0,
      perioNewExam: perioExam === null,
      perioCarryable: carrySource(perioExams) !== undefined,
      perioComparing: comparing,
      perioCompareGraph: compareGraphOpen,
      perioSkipImplants: probePrefs.skipImplants,
      perioAlternateRecession: probePrefs.alternateRecession,
      probeActions: allowedActions(probeQueue),
      planItemActions: (summary?.plan?.items ?? []).map((item) => item.allowed_actions),
    };
  }

  function toggleCommandMenu() {
    menu = null;
    commandMenu.toggle(RECORD);
  }

  function noteNotice(command: CoreCommandPayload): string {
    if (command.command === 'sign_note') return 'Note signed';
    if (command.command === 'add_note_revision' && command.note_id !== undefined) return 'Note corrected';
    return 'Note saved';
  }

  function noteFlow(serial: number): NoteFlow {
    const id = chartId;
    const uid = userId;
    const existing = uid !== '' ? loadNoteDraft(uid, id) : null;
    const draftKey = existing?.idempotencyKey ?? newIdempotencyKey();
    let latestSections: Record<string, string> = existing ? { ...existing.sections } : {};
    let latestBody = existing?.body ?? '';
    const teethSnapshot = selectedTeeth.map(String);
    const apptSnapshot = visitAppointmentId;
    async function refreshNotes() {
      const rows = await readNotes(id);
      if (serial !== requestSerial) throw new MenuCancel();
      notes = rows;
    }
    return {
      menu: {
        select: (options, opts) => commandMenu.select(options, opts),
        input: async (prompt, opts) => {
          const text = await commandMenu.input(prompt, opts);
          if (text.trim() !== '') noteDraftEntered = true;
          return text;
        },
        wait: (read) => commandMenu.wait(read),
      },
      readNotes: () => chartNotes(id),
      initialSections: existing?.sections,
      onDraftChange: (sections, body) => {
        latestSections = { ...sections };
        latestBody = body;
        if (uid !== '' && body.trim() !== '') {
          const record: NoteDraftRecord = {
            userId: uid,
            chartId: id,
            kind: 'note',
            sections: latestSections,
            body: latestBody,
            teeth: teethSnapshot,
            appointmentId: apptSnapshot,
            idempotencyKey: draftKey,
            failedError: null,
            updatedAt: Date.now(),
          };
          saveNoteDraft(record);
          preservedNoteDraft = record;
        }
      },
      post: async (command) => {
        if (serial !== requestSerial) throw new MenuCancel();
        const keyToUse = command.command === 'add_note_revision' && !('note_id' in command) ? draftKey : newIdempotencyKey();
        try {
          await runChartCommand(id, keyToUse, command);
        } catch (error) {
          if (serial !== requestSerial) throw new MenuCancel();
          if (command.command === 'sign_note' && error instanceof ApiError && error.status === 409) {
            await refreshNotes();
          }
          if (
            command.command === 'add_note_revision' &&
            !('note_id' in command) &&
            !(error instanceof ApiError && error.status === 401)
          ) {
            const record: NoteDraftRecord = {
              userId: uid,
              chartId: id,
              kind: 'note',
              sections: latestSections,
              body: command.body,
              teeth: command.teeth ?? teethSnapshot,
              appointmentId: command.appointment_id ?? apptSnapshot,
              idempotencyKey: keyToUse,
              failedError: failureText(error),
              updatedAt: Date.now(),
            };
            saveNoteDraft(record);
            preservedNoteDraft = record;
          }
          throw error;
        }
        if (command.command === 'add_note_revision' && !('note_id' in command)) {
          clearNoteDraft(uid, id);
          preservedNoteDraft = null;
        }
        await refreshNotes();
        onQuickNotice({ preview: noteNotice(command) });
      },
      appointmentId: apptSnapshot,
      teeth: teethSnapshot,
      patientName: header?.patient_name ?? '',
      providerName,
      today: today ?? '',
      timeZone: officeZone,
      canSign: heldAnywhere.includes('note.sign'),
    };
  }

  async function retryPreservedNoteDraft(): Promise<void> {
    const draft = preservedNoteDraft;
    if (draft === null || retryingNoteDraft) return;
    if (draft.body.trim() === '') {
      void runNote(runWrite);
      return;
    }
    retryingNoteDraft = true;
    statusLine = '';
    const serial = requestSerial;
    const command: CoreCommandPayload = {
      command: 'add_note_revision',
      body: draft.body,
      teeth: [...draft.teeth],
      ...(draft.appointmentId !== null ? { appointment_id: draft.appointmentId } : {}),
    };
    try {
      await runChartCommand(draft.chartId, draft.idempotencyKey, command);
      if (serial !== requestSerial) return;
      clearNoteDraft(draft.userId, draft.chartId);
      preservedNoteDraft = null;
      const rows = await readNotes(draft.chartId);
      if (serial === requestSerial) notes = rows;
      onQuickNotice({ preview: noteNotice(command) });
    } catch (error) {
      if (serial !== requestSerial) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      const next: NoteDraftRecord = {
        ...draft,
        failedError: failureText(error),
        updatedAt: Date.now(),
      };
      saveNoteDraft(next);
      preservedNoteDraft = next;
      statusLine = next.failedError ?? failureText(error);
    } finally {
      retryingNoteDraft = false;
    }
  }

  function discardPreservedNoteDraft(): void {
    const draft = preservedNoteDraft;
    if (draft === null) return;
    clearNoteDraft(draft.userId, draft.chartId);
    preservedNoteDraft = null;
    statusLine = '';
  }

  function historyNotice(command: CoreCommandPayload): string {
    if (command.command === 'revise_history') return 'History corrected';
    if (command.command === 'history_entered_in_error') return 'History entry marked in error';
    if (command.command === 'review_history') return 'History reviewed';
    if (command.command === 'acknowledge_history') return 'Patient acknowledgment recorded';
    if (command.command === 'history_inactivated') return 'History entry ended';
    if (command.command === 'premed_taken') return 'Premed taken';
    if (command.command === 'no_known_allergies') return 'No known allergies recorded';
    return 'History saved';
  }

  function historyFlow(): HistoryFlow {
    return {
      menu: commandMenu,
      readHistory: () => chartMedicalHistory(chartId),
      post: async (command) => {
        await runChartCommand(chartId, newIdempotencyKey(), command);
        [medicalHistory, header] = await Promise.all([readMedicalHistory(chartId), chartHeader(chartId)]);
        onQuickNotice({ preview: historyNotice(command) });
      },
      patientName: header?.patient_name ?? '',
      appointmentId: visitAppointmentId,
    };
  }

  function withReloadFailed(notice: string): string {
    return notice.endsWith('.') ? `${notice} ${RELOAD_FAILED_MESSAGE}` : `${notice}. ${RELOAD_FAILED_MESSAGE}`;
  }

  async function rereadSummary(id: string): Promise<void> {
    const fresh = await readSummary(id);
    if (id === chartId) summary = fresh;
  }

  async function refreshAfterPost(landed: boolean, read: () => Promise<void>): Promise<boolean> {
    try {
      await read();
      return true;
    } catch (error) {
      if (!landed && error instanceof ApiError && error.status === 401) throw error;
      return false;
    }
  }

  function planFlow(): PlanFlow {
    return {
      menu: commandMenu,
      readItems: async (deciding) => (await chartSummary(chartId, deciding)).plan?.items ?? [],
      readPhases: async () => (await chartSummary(chartId)).plan?.phases ?? [],
      post: async (commands, notice) => {
        const id = chartId;
        try {
          await runChartCommands(id, newIdempotencyKey(), commands);
        } catch (error) {
          await refreshAfterPost(false, () => rereadSummary(id));
          throw error;
        }
        let ok = await refreshAfterPost(true, () => rereadSummary(id));
        if (commands.some((command) => command.command === 'set_plan_item_referred')) {
          ok = (await refreshAfterPost(true, () => reloadClinical(false))) && ok;
        }
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
      patientName: header?.patient_name ?? '',
    };
  }

  function labFlow(): LabFlow {
    return {
      menu: commandMenu,
      read: async () => {
        const fresh = await chartSummary(chartId);
        return {
          items: fresh.plan?.items ?? [],
          cases: fresh.lab_cases,
          providerOfRecord: fresh.identity.provider_of_record,
          nextVisit: fresh.next_visit,
          nextVisitWithheld: fresh.next_visit_withheld,
        };
      },
      readLabs: () => listLabs(),
      readProviders: () => listOfficeProviders(officeId),
      today: () => today ?? '',
      post: async (commands, notice) => {
        const id = chartId;
        try {
          await runChartCommands(id, newIdempotencyKey(), commands);
        } catch (error) {
          await refreshAfterPost(false, () => rereadSummary(id));
          throw error;
        }
        const ok = await refreshAfterPost(true, () => rereadSummary(id));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
      patientName: header?.patient_name ?? '',
    };
  }

  function referralFlow(): ChartReferralFlow {
    const id = chartId;
    const patientId = header?.patient_id ?? '';
    return {
      menu: commandMenu,
      patientName: header?.patient_name ?? '',
      today: () => today ?? '',
      canViewNotes: breakGlassOpen || heldAnywhere.includes('note.view'),
      canViewPatient: breakGlassOpen || heldAnywhere.includes('patient.view'),
      readSummary: () => chartSummary(id),
      readProviders: () => listReferralProviders(),
      readDentists: () => listOfficeProviders(officeId),
      readDocuments: () => chartDocuments(id),
      readNotes: () => chartNotes(id),
      readOutgoing: () => listOutgoingReferrals(id),
      readIncoming: () => (patientId === '' ? Promise.resolve([]) : listIncomingReferrals(patientId)),
      createOutgoing: async (body) => {
        try {
          await createOutgoingReferral(id, { idempotency_key: newIdempotencyKey(), ...body });
        } catch (error) {
          await refreshAfterPost(false, () => rereadSummary(id));
          throw error;
        }
      },
      updateStatus: async (referralId, body) => {
        try {
          await updateOutgoingReferralStatus(id, referralId, { idempotency_key: newIdempotencyKey(), ...body });
        } catch (error) {
          await refreshAfterPost(false, () => rereadSummary(id));
          throw error;
        }
      },
      fileReport: async (referralId, body) => {
        try {
          await fileSpecialistReport(id, referralId, { idempotency_key: newIdempotencyKey(), ...body });
        } catch (error) {
          await refreshAfterPost(false, () => reloadChart(false));
          throw error;
        }
      },
      sendConsult: async (incomingId, body) => {
        if (patientId === '') throw new MenuCancel();
        await sendConsultReport(patientId, incomingId, { idempotency_key: newIdempotencyKey(), ...body });
      },
    };
  }

  function perioStageFlow(): PerioStageFlow {
    return {
      menu: commandMenu,
      exams: () => summary?.perio_exams ?? [],
      today: () => today ?? '',
      post: async (command, notice) => {
        const id = chartId;
        const request = pickRequest;
        const refresh = async (landed: boolean): Promise<boolean> => {
          const summaryOk = await refreshAfterPost(landed, () => rereadSummary(id));
          if (request !== pickRequest || perioExam === null) return summaryOk;
          const examId = perioExam.id;
          perioExamCache.delete(examId);
          const examOk = await refreshAfterPost(landed, async () => {
            const exam = await readPerioExam(id, examId);
            perioExamCache.set(exam.id, exam);
            if (request === pickRequest) perioExam = exam;
          });
          return summaryOk && examOk;
        };
        try {
          await runChartCommand(id, newIdempotencyKey(), command);
        } catch (error) {
          await refresh(false);
          throw error;
        }
        const ok = await refresh(true);
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
      patientName: header?.patient_name ?? '',
    };
  }

  function stagingEvidenceFlow(): StagingEvidenceFlow {
    return {
      menu: commandMenu,
      evidence: () => readStagingEvidence(chartId),
      permissions: () => heldAnywhere,
      today: () => today ?? '',
      patientName: header?.patient_name ?? '',
      post: async (command, notice) => {
        if (viewingPast) throw new NoteRefused(readOnlyStatus());
        try {
          await runChartCommand(chartId, newIdempotencyKey(), command);
        } catch (error) {
          await refreshAfterPost(false, () => reloadChart(false));
          throw error;
        }
        const ok = await refreshAfterPost(true, () => reloadChart(false));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
      recordRiskFlag: (flag) => runHistory((history) => runRiskFlag(history, flag)),
      stage: () => runPerioStage(),
    };
  }

  function perioFinishFlow(): PerioFinishFlow {
    return {
      menu: commandMenu,
      exam: () => perioExam,
      exams: () => perioExams,
      today: () => today ?? '',
      post: async (command, notice) => {
        try {
          await runChartCommand(chartId, newIdempotencyKey(), command);
        } catch (error) {
          perioSelected = [];
          await refreshAfterPost(false, () => reloadPerio({ refreshList: true, refreshSummary: true }, false));
          throw error;
        }
        perioSelected = [];
        const ok = await refreshAfterPost(true, () => reloadPerio({ refreshList: true, refreshSummary: true }, false));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
      patientName: header?.patient_name ?? '',
    };
  }

  function perioCarryFlow(): PerioCarryFlow {
    return {
      menu: commandMenu,
      chartId,
      exams: () => perioExams,
      today: () => today ?? '',
      post: (command, notice) => postCommands(notice, [command]),
    };
  }

  async function runPerioCarry(): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    if (heldRefusal()) return;
    statusLine = '';
    try {
      await runCarryForwardPerio(perioCarryFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  function perioEntriesOf(line: string): ReturnType<PerioCorrectFlow['entriesOf']> {
    const result = parse(line, {
      selection: [],
      perioTab: true,
      chartId,
      today: today ?? '',
      providerId,
      officeId,
      codeEdition,
      codes: catalog,
    });
    if (!result.ok) return { error: result.errors[0]?.message ?? 'Those values were not understood.' };
    const command = result.commands[0];
    if (command?.command !== 'record_perio_readings') return { error: 'Those values were not understood.' };
    return { entries: command.input.entries };
  }

  function perioSelectedSites(): { tooth: number; site: string }[] {
    return perioSelected.map((key) => {
      const [tooth, site] = key.split(':');
      return { tooth: Number(tooth), site: site ?? '' };
    });
  }

  function perioCorrectFlow(): PerioCorrectFlow {
    return {
      menu: commandMenu,
      exam: () => perioExam,
      selected: perioSelectedSites,
      entriesOf: perioEntriesOf,
      today: () => today ?? '',
      post: async (command, notice) => {
        try {
          await runChartCommand(chartId, newIdempotencyKey(), command);
        } catch (error) {
          perioSelected = [];
          await refreshAfterPost(false, () => reloadPerio({ refreshList: true, refreshSummary: true }, false));
          throw error;
        }
        perioSelected = [];
        const ok = await refreshAfterPost(true, () => reloadPerio({ refreshList: true, refreshSummary: true }, false));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
      patientName: header?.patient_name ?? '',
    };
  }

  async function runPerioCorrection(flow: (flow: PerioCorrectFlow) => Promise<void>): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    if (heldRefusal()) return;
    statusLine = '';
    try {
      await flow(perioCorrectFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  function postProbe(preview: string, entries: PerioEntry[]) {
    runSerial += 1;
    const input = { chart_id: chartId, exam_on: today ?? '', entries };
    run = { id: runSerial, kind: 'probe', preview, commands: [{ command: 'record_perio_readings', input }] };
  }

  function onProbePost(post: ProbePost) {
    const posted = probeEntry(post, perioExam?.sites ?? [], probePending);
    probePending = new Map([...probePending, ...posted.posted]);
    postProbe(posted.preview, posted.entries);
  }

  function onProbeCondition(condition: ProbeCondition) {
    const cells = perioSelected.map((key): ProbeSite => {
      const [tooth, site] = key.split(':');
      return { tooth: Number(tooth), site: site as PerioSiteName };
    });
    perioSelected = [];
    const posted = selectedConditionEntries(condition, cells);
    probePending = new Map([...probePending, ...posted.posted]);
    postProbe(posted.preview, posted.entries);
  }

  $effect(() => {
    const sites = perioExam?.sites ?? [];
    probePending = confirmedPending(untrack(() => probePending), sites);
  });

  function onProbeStatus(text: string) {
    probeStatusLine = text;
    if (text !== '') statusLine = '';
  }

  function onProbeJump(tooth: number, site: PerioSite) {
    if (!perioGrid?.probeAt(tooth, site)) statusLine = perioNoReadings[tooth] ?? '';
  }

  function onPerioConflict(detail: PerioConflictDetail) {
    perioConflict = detail;
    statusLine = '';
    root?.focus();
    void reloadPerio({ refreshList: true, refreshSummary: false }).catch(() => undefined);
  }

  function keepCommittedPerio() {
    perioConflict = null;
    root?.focus();
    void reloadPerio({ refreshList: true, refreshSummary: false }).catch(() => undefined);
  }

  function overwritePerioConflict() {
    const active = perioConflict;
    if (active === null) return;
    perioConflict = null;
    const resolved: CoreCommand[] = active.commands.map((command) =>
      command.command === 'record_perio_readings'
        ? {
            command: 'record_perio_readings',
            input: {
              ...command.input,
              expected_revision: active.conflict.current_revision,
              resolve_conflict: true,
            },
          }
        : command,
    );
    postCommands(active.preview, resolved);
    root?.focus();
  }

  function selectPerioSite(tooth: number, site: string) {
    const key = `${tooth}:${site}`;
    perioSelected = perioSelected.includes(key) ? perioSelected.filter((item) => item !== key) : [...perioSelected, key];
  }

  const NO_PERIO_READING_TO_UNDO = 'There is no reading at that site to undo.';

  function perioSelectedReadings() {
    return perioSelected.map((key) => {
      const reading = perioExam?.sites.find((item) => `${item.tooth}:${item.site}` === key);
      return reading ?? { undoable_by_reader: false, undo_command_id: null, undo_refusal: NO_PERIO_READING_TO_UNDO };
    });
  }

  function onPerioContext(tooth: number, site: string, event: MouseEvent) {
    const key = `${tooth}:${site}`;
    if (!perioSelected.includes(key)) perioSelected = [key];
    root?.focus();
    menu = { ...menuOrigin(event), rows: perioContextRows(perioSelectedReadings(), chartMenuContext()) };
  }

  function removePerioSelection() {
    if (compareNotice !== '') {
      statusLine = compareNotice;
      return;
    }
    if (perioSelected.some((key) => pendingCells.has(key)) && heldRefusal()) return;
    const readings = perioSelectedReadings();
    if (readings.length === 0) return;
    const commandIds = perioUndoCommands(readings);
    if (commandIds === null) {
      const blocked = readings.find((reading) => !reading.undoable_by_reader);
      statusLine = (blocked && 'undo_refusal' in blocked ? blocked.undo_refusal : null) ?? NO_PERIO_READING_TO_UNDO;
      return;
    }
    if (heldRefusal()) return;
    statusLine = '';
    perioSelected = [];
    postCommands('Undo perio entry', commandIds.map(undoCommand));
  }

  function imageFlow(): ImageFlow {
    return {
      menu: commandMenu,
      files: () => unregisteredFiles(chartId),
      providers: () => listOfficeProviders(officeId),
      entries: () => entries,
      teeth: selectedTeeth,
      providerId,
      today: () => today ?? '',
      post: async (command, notice) => {
        await runChartCommand(chartId, newIdempotencyKey(), command);
        onQuickNotice({ preview: notice });
      },
      patientName: header?.patient_name ?? '',
    };
  }

  async function runImage(): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    try {
      await runAttachImage(imageFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  async function runPerioFinish(): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    if (heldRefusal()) return;
    statusLine = '';
    try {
      await runFinishPerio(perioFinishFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  function srpRecommendationFlow(): SrpRecommendationFlow {
    return {
      menu: commandMenu,
      exam: () => readCurrentPerio(chartId),
      permissions: () => heldAnywhere,
      today: () => today ?? '',
      patientName: header?.patient_name ?? '',
      decide: async (examId, quadrant, decision, overrideReason, notice) => {
        if (viewingPast) throw new NoteRefused(readOnlyStatus());
        try {
          await decideSrpRecommendation(chartId, examId, {
            idempotency_key: newIdempotencyKey(),
            quadrant,
            decision,
            override_reason: overrideReason,
          });
        } catch (error) {
          await refreshAfterPost(false, () => reloadChart(false));
          throw error;
        }
        const ok = await refreshAfterPost(true, () => reloadChart(false));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      },
    };
  }

  async function runSrpRecommendationsPanel(): Promise<void> {
    statusLine = '';
    try {
      await runSrpRecommendations(srpRecommendationFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  async function runStagingEvidencePanel(): Promise<void> {
    statusLine = '';
    try {
      await runStagingEvidence(stagingEvidenceFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  async function runPerioStage(): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    try {
      await runStagePerio(perioStageFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  async function runLab(flow: (flow: LabFlow) => Promise<void>): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    dataFlowOpen = true;
    try {
      await flow(labFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    } finally {
      dataFlowOpen = false;
    }
  }

  async function runReferral(
    flow: (flow: ChartReferralFlow) => Promise<string>,
    refresh: 'summary' | 'chart' | 'none',
  ): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    const id = chartId;
    statusLine = '';
    dataFlowOpen = true;
    try {
      const notice = await flow(referralFlow());
      if (refresh === 'chart') {
        const ok = await refreshAfterPost(true, () => reloadChart(false));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      } else if (refresh === 'summary') {
        const ok = await refreshAfterPost(true, () => rereadSummary(id));
        onQuickNotice({ preview: ok ? notice : withReloadFailed(notice) });
      } else {
        onQuickNotice({ preview: notice });
      }
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    } finally {
      dataFlowOpen = false;
    }
  }

  async function runPlan(flow: (flow: PlanFlow) => Promise<void>): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    dataFlowOpen = true;
    try {
      await flow(planFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    } finally {
      dataFlowOpen = false;
    }
  }

  async function runHistory(flow: (flow: HistoryFlow) => Promise<void>): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    try {
      await flow(historyFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  function prescriptionFlow(): PrescriptionFlow {
    const id = chartId;
    return {
      menu: commandMenu,
      patientName: header?.patient_name ?? '',
      checkSafety: (drugName) =>
        checkPrescriptionSafety(id, {
          drug_name: drugName,
          pregnancy_category: null,
          dea_schedule: null,
        }),
      write: async (input) => {
        await writePrescription(id, {
          idempotency_key: newIdempotencyKey(),
          ...input,
        });
        const fresh = await readPrescriptions(id);
        if (id === chartId && fresh !== null) prescriptions = fresh;
        onQuickNotice({ preview: 'Prescription signed and transmitted' });
      },
      readPrescriptions: () => chartPrescriptions(id),
      annotate: async (prescriptionId, note) => {
        await annotatePrescription(id, prescriptionId, {
          idempotency_key: newIdempotencyKey(),
          note,
        });
        const fresh = await readPrescriptions(id);
        if (id === chartId && fresh !== null) prescriptions = fresh;
        onQuickNotice({ preview: 'Prescription annotated' });
      },
    };
  }

  async function runPrescription(flow: (flow: PrescriptionFlow) => Promise<void>): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    try {
      await flow(prescriptionFlow());
    } catch (error) {
      if (error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    }
  }

  async function runNote(flow: (flow: NoteFlow) => Promise<void>): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    statusLine = '';
    const serial = requestSerial;
    const drafting = flow === runWrite || flow === runCorrect;
    if (drafting) {
      noteDrafting = true;
      noteDraftEntered = false;
    }
    try {
      await flow(noteFlow(serial));
    } catch (error) {
      if (serial !== requestSerial || error instanceof MenuCancel) return;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      statusLine = error instanceof NoteRefused ? error.message : failureText(error);
    } finally {
      if (drafting) {
        noteDrafting = false;
        noteDraftEntered = false;
      }
    }
  }

  async function finishChartRoute(route: string): Promise<void> {
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    let surfaces = '';
    let teeth = selectedTeeth;
    let grade = '';
    try {
      const targets = chartTargets(route, teeth);
      if (targets.includes('surfaces')) {
        const picked = await commandMenu.select(SURFACE_OPTIONS, { multiple: true, prompt: 'Surfaces' });
        const ids = typeof picked === 'string' ? [picked] : [...picked];
        surfaces = canonicalSurfaces(ids);
      }
      if (targets.includes('grade')) {
        const picked = await commandMenu.select(GRADE_OPTIONS, { prompt: chartLeaves[route]?.grade ?? 'Grade' });
        grade = typeof picked === 'string' ? picked : (picked[0] ?? '');
      }
      if (targets.includes('tooth')) {
        const picked = await commandMenu.select(toothOptions, { multiple: true, prompt: 'Tooth' });
        const ids = typeof picked === 'string' ? [picked] : [...picked];
        teeth = ids.map((id) => Number(id)).filter((tooth) => Number.isInteger(tooth));
      }
    } catch (error) {
      if (error instanceof MenuCancel) return;
      throw error;
    }
    const built = chartQuickLine(route, teeth, surfaces, grade);
    if ('reason' in built) {
      statusLine = built.reason;
      return;
    }
    statusLine = '';
    postLine(built.line);
  }

  async function askReason(entry: ChartEntryPayload): Promise<void> {
    let text = '';
    try {
      text = await commandMenu.input(`Mark ${entryCaption(entry)} entered in error`);
    } catch (error) {
      if (error instanceof MenuCancel) return;
      throw error;
    }
    const reason = text.trim();
    if (reason === '') return;
    const current = entries.find((item) => item.id === entry.id);
    if (!current) return;
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    if (!allowsEnteredInError(current.allowed_actions)) {
      statusLine = blockedReason(current);
      return;
    }
    postCommands(`Mark entered in error: ${entryCaption(current)}`, [errorCommand(current, reason)]);
  }

  function chooseRow(row: ContextRow) {
    menu = null;
    root?.focus();
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    if (row.kind === 'line') {
      const entry = chartRegistry[row.id];
      if (entry?.permission !== undefined && !heldAnywhere.includes(entry.permission)) {
        commandMenu.summon(row.id, RECORD);
        return;
      }
      postLine(row.line);
      return;
    }
    if (row.kind === 'menu') {
      commandMenu.summon(row.route, RECORD);
      return;
    }
    if (row.kind === 'perio_undo') {
      if (compareNotice !== '') {
        statusLine = compareNotice;
        return;
      }
      if (heldRefusal()) return;
      perioSelected = [];
      postCommands('Undo perio entry', row.commandIds.map(undoCommand));
      return;
    }
    const entry = selectedEntry();
    if (row.kind === 'undo') {
      const named = entries.find((item) => item.undo_command_id === row.commandId);
      const caption = named === undefined ? '' : `: ${entryCaption(named)}`;
      postCommands(`Undo your last entry${caption}`, [undoCommand(row.commandId)]);
      return;
    }
    if (!entry) return;
    void askReason(entry);
  }

  function removeSelectedEntry() {
    menu = null;
    if (viewingPast) {
      statusLine = readOnlyStatus();
      return;
    }
    if (surface === 'perio') {
      removePerioSelection();
      return;
    }
    const entry = selectedEntry();
    if (!entry) return;
    const decision = deleteDecision(entry);
    if (decision.action === 'undo') {
      postCommands(`Undo your last entry: ${entryCaption(entry)}`, [undoCommand(decision.commandId)]);
      return;
    }
    if (decision.action === 'enter_in_error') {
      void askReason(entry);
      return;
    }
    statusLine = decision.reason;
  }

  function targetInQuickLine(target: EventTarget | null): target is HTMLInputElement {
    return target instanceof HTMLInputElement && target.dataset.testid === 'quick-line';
  }

  function targetKeepsSpace(target: EventTarget | null): boolean {
    return (
      target instanceof Element &&
      target.closest(
        '[data-testid="chart-context-menu"], [data-testid="tooth-card"], [data-testid="chart-history"], [data-testid="chart-history-menu"], [data-testid="chart-back-to-today"]',
      ) !== null
    );
  }

  function space(target: EventTarget | null): SpaceAction {
    if (targetInQuickLine(target)) return target.value === '' ? 'handled' : 'pass';
    if (target instanceof Element && target.closest('[data-perio-cell]') !== null) return 'pass';
    if (blocksLeader(target) || targetKeepsSpace(target) || payload === null) return 'pass';
    menu = null;
    arm('focus');
    return 'handled';
  }

  function onKeyDown(event: KeyboardEvent) {
    if (shellState.locked()) return;
    if (perioConflict !== null && !commandMenu.isOpen()) {
      if (event.isComposing || event.altKey || event.metaKey || event.ctrlKey) return;
      if (event.key === 'k' || event.key === 'K' || event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        keepCommittedPerio();
        return;
      }
      if (event.key === 'o' || event.key === 'O') {
        event.preventDefault();
        event.stopPropagation();
        overwritePerioConflict();
        return;
      }
    }
    if (undoRequested(event, commandMenu.isOpen() || toothCard !== null || historyListOpen || menu !== null || perioConflict !== null, isTextField(event.target))) {
      event.preventDefault();
      commandMenu.summon('undo');
      return;
    }
    if (screenKeyClaimed(event, commandMenu.isOpen() || toothCard !== null || perioConflict !== null || shellState.locked())) return;
    if (deletesSelectedEntry(event.key, deleteKeyTarget(event.target))) {
      event.preventDefault();
      removeSelectedEntry();
      return;
    }
    if (isTextField(event.target)) return;
    if (event.key === 'Escape' && wholeMouthOpen) {
      event.preventDefault();
      wholeMouthOpen = false;
      return;
    }
    if (event.key === 'Escape' && legendOpen) {
      event.preventDefault();
      legendOpen = false;
      return;
    }
    if (event.key === 'Escape' && menu !== null && !targetInContextMenu(event.target)) {
      event.preventDefault();
      closeMenu();
      return;
    }
    if (event.key === 'Escape' && toast !== null) {
      event.preventDefault();
      dismissToast();
      return;
    }
    if (event.key === 'Escape' && surface === 'perio' && compareGraphOpen) {
      event.preventDefault();
      compareGraphOpen = false;
      return;
    }
    if (event.key === 'Escape' && surface === 'perio' && perioSelected.length > 0) {
      event.preventDefault();
      perioSelected = [];
      return;
    }
    if (event.key === 'Escape' && surface === 'perio') {
      event.preventDefault();
      surface = 'chart';
      return;
    }
    if (event.key === 'Escape' && !targetInContextMenu(event.target)) {
      const result = pressEscape(selection);
      selection = result.state;
      if (result.leave) onback();
      event.preventDefault();
      return;
    }
    if (event.key === '[' || event.key === ']') {
      event.preventDefault();
      step(event.key === '[' ? -1 : 1);
      return;
    }
    if (event.key === 'p' || event.key === 'P') {
      event.preventDefault();
      if (surface === 'chart') toothCard = null;
      surface = surface === 'perio' ? 'chart' : 'perio';
      return;
    }
    if ((event.key === 'h' || event.key === 'H') && surface === 'chart') {
      event.preventDefault();
      openToothCardByKey();
      return;
    }
    if (
      (event.key === 'b' || event.key === 'B') &&
      surface === 'chart' &&
      menu === null &&
      toothCard === null &&
      atAGlance(summary, heldAnywhere, today ?? '').book
    ) {
      event.preventDefault();
      onintent({ type: 'book' });
      return;
    }
    if (event.target instanceof HTMLButtonElement) return;
    if (targetInContextMenu(event.target)) return;
    if (event.key === 'Enter' && surface === 'perio') {
      event.preventDefault();
      perioGrid?.focusActive();
      return;
    }
    if (event.key === '.') {
      event.preventDefault();
      arm('repeat');
      return;
    }
    if (event.key === '\\') {
      event.preventDefault();
      arm('seed', '\\');
      return;
    }
    if (/^[0-9]$/.test(event.key)) {
      event.preventDefault();
      arm('seed', event.key);
      return;
    }
    if (
      event.key === 'ArrowLeft' ||
      event.key === 'ArrowRight' ||
      event.key === 'ArrowUp' ||
      event.key === 'ArrowDown'
    ) {
      selection = moveSelection(selection, event.key as ArrowKey, event.shiftKey);
      event.preventDefault();
    }
  }

  function unplacedText(item: UnplacedPayload): string {
    const target = item.target;
    if (target.tooth) return `Tooth ${target.tooth}`;
    if (target.region_kind || target.region) return regionTargetLabel(target.region_kind, target.region);
    return 'Unplaced';
  }

  $effect(() => {
    onmenu({ run: menuRun, ctx: chartMenuContext, space, loading });
    return () => onmenu(null);
  });
  $effect(() => {
    const loaded = header;
    if (loaded === null) return;
    untrack(() => shellState.adopt(chartHeaderPatient(chartId, loaded)));
  });
  $effect(() => {
    oncommandcontent(commandContent);
    return () => oncommandcontent(null);
  });
</script>

<svelte:window onkeydown={onKeyDown} />

<ChartPatterns />

{#snippet chartTabs()}
  <div class="tabs" role="tablist" aria-label="Chart surfaces">
    <button
      type="button"
      role="tab"
      class:on={surface === 'chart'}
      aria-selected={surface === 'chart'}
      data-testid="chart-tab"
      onclick={() => (surface = 'chart')}
    >
      Chart
    </button>
    <button
      type="button"
      role="tab"
      class:on={surface === 'perio'}
      aria-selected={surface === 'perio'}
      aria-keyshortcuts="p"
      data-testid="perio-tab"
      onclick={openPerio}
    >
      Perio
      <kbd>P</kbd>
    </button>
  </div>
{/snippet}

{#snippet commandContent()}
  {#if !failure && payload !== null}
      <QuickLine
        {chartId}
        selection={selectedTeeth}
        today={today ?? payload.as_of}
        {viewingPast}
        stops={strip.map((stop) => stop.date)}
        {entries}
        {codes}
        {codeEdition}
        {dentition}
        perioMaintenance={summary?.perio_maintenance_status ?? null}
        {plannedItems}
        {providerId}
        {providerName}
        {officeId}
        {visitAppointmentId}
        {procedureBlock}
        perioTab={surface === 'perio'}
        perioRevision={todayPerioRevision}
        perioReadOnly={surface === 'perio' && (!perioTakesReadings || compareNotice !== '')}
        perioReadOnlySentence={compareNotice !== '' ? compareNotice : PAST_EXAM_REFUSAL}
        comparing={compareNotice !== ''}
        {missingTeeth}
        perioAbsentTeeth={perioAbsent}
        perioNoReadings={perioNoReadings}
        {launch}
        {entryDateRequest}
        {reloads}
        {loads}
        {run}
        onsnap={() => {
          if (today !== null) showDate(today);
        }}
        onjump={showDate}
        onprobejump={onProbeJump}
        bind:probe={probeQueue}
        onprobeblock={(sentence) => (probeSignedOutBlock = sentence)}
        onperioconflict={onPerioConflict}
        onreload={reloadFromQuickLine}
        onundone={() => {
          if (lastUndo?.kind === 'entry') lastUndo = null;
        }}
        {onsignedout}
        onchartfocus={() => root?.focus()}
        ontoast={onQuickNotice}
        toastShown={toast !== null}
        ondismisstoast={dismissToast}
        userId={probeUserId}
        roleProfile={chartRoleProfile(heldAnywhere)}
      />
  {/if}
{/snippet}

<div
  class="screen"
  role="grid"
  aria-label="Chart"
  bind:this={root}
  tabindex="0"
  class:printing={printedExam !== null}
  class:patient-printing={printedExam !== null && perioPatientView}
  data-testid="chart"
  data-surface={surface}
  data-selection={selection.selected.join(' ')}
  data-entry={selectedEntryId ?? ''}
  onpointerdown={focusChart}
>
  <ChartBanner
    {header}
    history={medicalHistory}
    {summary}
    {notes}
    visit={todaysVisit}
    visitAbsenceKnown={visitBlock === '' && summary?.visit === null && summary?.visit_withheld === false}
    birthDate={payload?.birth_date ?? null}
    today={today ?? ''}
    timeZone={officeZone}
    {menuKey}
    {menuShortcut}
    showMenu={payload !== null}
    {onback}
    onmenu={toggleCommandMenu}
    tabs={payload ? chartTabs : null}
  />

  {#if reloadFailure}
    <p class="failure" role="alert">{reloadFailure}</p>
  {/if}
  {#if failure}
    <p class="failure" role="alert">{failure}</p>
  {:else if payload}
    {#if viewingPast}
      <p class="readonly" data-testid="chart-readonly" role="status">{readOnlyLine(payload.as_of)}</p>
    {/if}
    {#if preservedNoteDraft !== null && !noteDrafting}
      <div class="draft-recovery-banner" data-testid="draft-recovery-banner" role="alert">
        <div class="draft-recovery-text">
          <strong>Unsaved note draft preserved</strong>
          <span data-testid="draft-recovery-preview">{preservedNoteDraft.body}</span>
          {#if preservedNoteDraft.failedError}
            <span class="draft-recovery-error" data-testid="draft-recovery-error">
              Pending save: {preservedNoteDraft.failedError}
            </span>
          {/if}
        </div>
        <div class="draft-recovery-actions">
          {#if preservedNoteDraft.body.trim() !== ''}
            <button
              type="button"
              class="draft-btn primary"
              data-testid="draft-retry-btn"
              disabled={retryingNoteDraft}
              onclick={() => void retryPreservedNoteDraft()}
            >
              {retryingNoteDraft ? 'Retrying…' : 'Retry save'}
            </button>
          {/if}
          <button
            type="button"
            class="draft-btn"
            data-testid="draft-resume-btn"
            disabled={retryingNoteDraft}
            onclick={() => void runNote(runWrite)}
          >
            Resume editing
          </button>
          <button
            type="button"
            class="draft-btn"
            data-testid="draft-discard-btn"
            disabled={retryingNoteDraft}
            onclick={discardPreservedNoteDraft}
          >
            Discard
          </button>
        </div>
      </div>
    {/if}
    {#if perioConflict !== null}
      {@const item = perioConflict.conflict}
      <div class="conflict-banner" data-testid="perio-conflict-prompt" role="alert">
        <div class="conflict-text">
          <strong>Conflict at #{item.tooth} {item.site}</strong>
          <span class="tnum" data-testid="perio-conflict-committed">
            Saved: {item.committed_depth_mm !== null ? `${item.committed_depth_mm} mm` : 'unavailable'}
          </span>
          <span class="tnum" data-testid="perio-conflict-attempted">
            Your entry: {item.attempted_depth_mm !== null ? `${item.attempted_depth_mm} mm` : 'unavailable'}
          </span>
        </div>
        <div class="conflict-actions">
          <button type="button" data-testid="perio-conflict-keep" onclick={keepCommittedPerio}>
            <kbd>k</kbd> Keep saved
          </button>
          <button type="button" data-testid="perio-conflict-overwrite" onclick={overwritePerioConflict}>
            <kbd>o</kbd> Use your entry
          </button>
        </div>
      </div>
    {/if}
    <div class="body">
      <div class="main">
        <div class="stage">
          <div class="board" class:graph-open={compareGraphOpen && comparisonShown !== null} data-testid="chart-board">
            {#if surface === 'perio'}
              <PerioExams
                exams={perioExams}
                bind:showErrors={showPerioErrors}
                shown={perioExam}
                takingReadings={perioTakesReadings}
                newExamDate={today ?? payload.as_of}
                onpick={pickPerioExam}
              />
              {#if printedExam}
                <PerioReportHead lines={reportLines} />
                {#if perioPatientView}
                  <PerioPatientPrint
                    patientName={header?.patient_name ?? ''}
                    exam={printedExam}
                    absentTeeth={perioAbsent}
                    thresholds={perioThresholds}
                    today={today ?? payload.as_of}
                    comparison={comparisonShown}
                    {compareBleeding}
                    maintenance={summary?.perio_maintenance_status ?? null}
                  />
                {/if}
              {/if}
              <PerioGrid bind:this={perioGrid} printNotes={printedExam !== null && comparisonShown === null ? reportLegend(printedExam) : []} absentTeeth={perioAbsent} readings={perioExam?.sites ?? []} carriedFrom={carriedFromLabel(perioExam)} comparison={comparisonShown} {compareBleeding} mobilityRows={perioExam?.teeth ?? []} readonly={!perioTakesReadings} selected={perioSelected} implantTeeth={perioImplants} skipImplants={probePrefs.skipImplants} alternateRecession={probePrefs.alternateRecession} probeScript={scriptFromPrefs(probePrefs)} bind:zoom={perioZoom} bind:overlay={perioOverlay} bind:overlaySide={perioOverlaySide} bind:patientView={perioPatientView} stage={perioExam?.stage ?? null} grade={perioExam?.grade ?? null} thresholds={perioThresholds} canEditThresholds={heldAnywhere.includes('setup.catalog')} thresholdError={perioThresholdError} siteHistory={siteHistoryRows} {siteHistoryLoading} bind:reversed={probeReversed} {probeBlock} pending={pendingCells} examKey={perioExam?.id ?? ''} onprobe={onProbePost} onprobecondition={onProbeCondition} onprobestatus={onProbeStatus} onprobeleave={() => root?.focus()} onscriptchange={onProbeScriptChange} onthresholdchange={onPerioThresholdsChange} oninspectsite={onInspectPerioSite} onselect={selectPerioSite} oncontext={onPerioContext} onprintpatient={() => void printExam()} />
              {#if comparisonShown !== null}
                <PerioCompareGraph comparison={comparisonShown} open={compareGraphOpen} zoom={perioZoom} thresholds={perioThresholds} bleeding={compareBleeding} onzoomchange={(nextZoom) => (perioZoom = nextZoom)} onclose={() => (compareGraphOpen = false)} />
              {/if}
            {:else}
              <div class="board-chart" class:has-selection={selection.selected.length > 0}>
                <div class="board-odontogram">
                  <div class="board-top-overlay">
                    <div class="board-left-controls">
                      {#if today && payload}
                        <ChartHistory
                          bind:open={historyListOpen}
                          stops={strip}
                          current={payload.as_of}
                          {today}
                          lastUpdated={lastUpdatedDate}
                          align="left"
                          onchoose={showDate}
                        />
                      {/if}
                      {#if offerPrimary && payload}
                        <label class="toggle">
                          <input
                            type="checkbox"
                            data-testid="show-primary-teeth"
                            checked={payload.show_primary_teeth}
                            disabled={saving}
                            onchange={(event) => void setPrimary(event.currentTarget.checked)}
                          />
                          Show primary teeth
                        </label>
                      {/if}
                    </div>
                    <div class="board-controls">
                    {#if wholeMouthChips.length > 0}
                      <div class="wm-trigger-wrap">
                        <button
                          type="button"
                          class="wm-trigger"
                          data-testid="whole-mouth-toggle"
                          aria-expanded={wholeMouthOpen}
                          onclick={() => {
                            wholeMouthOpen = !wholeMouthOpen;
                            if (wholeMouthOpen) legendOpen = false;
                          }}
                        >
                          Whole mouth · {wholeMouthChips.length}
                          <span class="wm-caret" aria-hidden="true">▾</span>
                        </button>
                        {#if wholeMouthOpen}
                          <div
                            class="panel-card wm-popover"
                            role="dialog"
                            aria-label="Whole-mouth items"
                            data-testid="whole-mouth-popover"
                          >
                            <div class="wm-head">
                              <h2 class="panel-title">Whole mouth</h2>
                              <span class="wm-head-count">{wholeMouthChips.length}</span>
                            </div>
                            <ul class="wm-list" aria-label="Whole-mouth findings and procedures">
                              {#each wholeMouthChips as region (region.testId)}
                                <li
                                  class="wm-row"
                                  data-testid={region.testId}
                                  title={region.code === region.label ? region.label : `${region.code} · ${region.label}`}
                                >
                                  <span
                                    class="wm-dot {stateClass(region.legend)}"
                                    class:is-dashed={region.dash !== 'none'}
                                    aria-hidden="true"
                                  ></span>
                                  <span class="wm-row-text">
                                    <span class="wm-row-label">{region.label}</span>
                                    {#if region.code !== region.label}
                                      <span class="wm-row-code">{region.code}</span>
                                    {/if}
                                  </span>
                                  {#if region.referred}
                                    <svg
                                      class="wm-flag"
                                      width="12"
                                      height="12"
                                      viewBox="0 0 18 18"
                                      data-testid={`referred-flag-${region.testId}`}
                                      aria-hidden="true"
                                    >
                                      <path d={FLAG_PATH}></path>
                                      <title>Referred</title>
                                    </svg>
                                  {/if}
                                  <span class="wm-row-state">{region.legend}</span>
                                </li>
                              {/each}
                            </ul>
                          </div>
                        {/if}
                      </div>
                    {/if}
                    <div class="legend-trigger-wrap">
                      <button
                        type="button"
                        class="legend-trigger"
                        class:has-unplaced={payload.unplaced.length > 0}
                        data-testid="legend-toggle"
                        aria-expanded={legendOpen}
                        onclick={() => {
                          legendOpen = !legendOpen;
                          if (legendOpen) wholeMouthOpen = false;
                        }}
                      >
                        Legend{#if payload.unplaced.length > 0}{' · '}<span class="unplaced-count">{payload.unplaced.length} unplaced</span>{/if}
                      </button>
                      {#if legendOpen}
                        <div class="panel-card legend-popover" role="dialog" aria-label="Chart legend" data-testid="legend-popover">
                          <div class="legend-head">
                            <h2 class="panel-title" id="legend-title">Legend</h2>
                            <div class="unplaced" data-testid="unplaced" aria-label="Unplaced">
                              <span class="unplaced-label">Unplaced</span>
                              {#if payload.unplaced.length === 0}
                                <span class="unplaced-none" data-testid="unplaced-none">None</span>
                              {:else}
                                {#each payload.unplaced as item, index (index)}
                                  <span class="pill" data-testid={`unplaced-${index}`}>{unplacedText(item)}</span>
                                {/each}
                              {/if}
                            </div>
                            {#if payload.unplaced.length > 0}
                              <div class="unplaced-explain">
                                <h3 class="unplaced-heading" data-testid="unplaced-heading">Unplaced entries</h3>
                                <p class="unplaced-note" data-testid="unplaced-note">These entries name a tooth, surface or region that the chart does not draw, so they are listed here, not drawn. Correct the entry's tooth, surface or region to draw it.</p>
                              </div>
                            {/if}
                          </div>
                          <ul class="legend-rows" data-testid="chart-legend" aria-label="Legend">
                            {#each legendRows() as row (row.key)}
                              <li data-testid={`legend-${row.key}`} title={`${row.label}: ${row.rule}`}>
                                <svg class="swatch" width="14" height="14" viewBox="0 0 18 18" aria-hidden="true">
                                  {#if row.swatch === 'flag'}
                                    <path class="flag" d={FLAG_PATH}></path>
                                  {:else if row.swatch === 'ghost'}
                                    <rect class="ghost-tooth" x="1.5" y="1.5" width="15" height="15" rx="2"></rect>
                                    <path class="cross" d="M4 4L14 14M14 4L4 14"></path>
                                  {:else}
                                    <rect class="swatch-tooth" x="1.5" y="1.5" width="15" height="15" rx="2"></rect>
                                    <g class={row.swatch} stroke-dasharray={row.dash}>
                                      <rect class="filled" x="1.5" y="1.5" width="15" height="15" rx="2"></rect>
                                    </g>
                                  {/if}
                                </svg>
                                <span>{row.label}</span>
                              </li>
                            {/each}
                          </ul>
                        </div>
                      {/if}
                    </div>
                  </div>
                  </div>
                  <Odontogram
                    state={payload}
                    {entries}
                    {selectedEntryId}
                    selected={selection.selected}
                    showPrimary={payload.show_primary_teeth}
                    muted={viewingPast}
                    ontooth={onTooth}
                    oncontext={onToothContext}
                    onglyph={onGlyph}
                    onglyphcontext={onGlyphContext}
                  />
                </div>
                <div class="board-images" aria-hidden={selection.selected.length === 0}>
                  {#if selection.selected.length > 0}
                    <ToothImagesPane
                      teeth={selection.selected}
                      images={selectedToothImages}
                      status={documents.state}
                      onclose={() => {
                        selection = emptySelection();
                        selectedEntryId = null;
                      }}
                    />
                  {/if}
                </div>
              </div>
            {/if}
          </div>
        </div>
        {#if surface === 'chart'}
          <div class="strip" data-testid="chart-strip">
            {#if stripMode === 'timeline'}
              <ProgressTimeline
                {entries}
                {notes}
                timeZone={officeZone}
                {viewedDay}
                selectedTeeth={selection.selected}
                {selectedEntryId}
                onselectentry={choosePanelEntry}
                onsplitview={() => (stripMode = 'split')}
              />
            {:else}
              <div class="strip-tooth">
                <ToothPanel title={toothPanelTitle} columns={toothPanelRows} {selectedEntryId} onselect={choosePanelEntry} />
              </div>
              {#if notes !== null}
                <div class="strip-notes">
                  <NotesCard {notes} {entries} timeZone={officeZone} {viewedDay} />
                </div>
              {/if}
              <button type="button" class="strip-mode-toggle" data-testid="timeline-view-toggle" onclick={() => (stripMode = 'timeline')}>Timeline</button>
            {/if}
          </div>
        {/if}
      </div>
      {#if surface === 'chart'}
        <div class="rail" data-testid="chart-rail">
          {#each railOrderFor(heldAnywhere) as cardId (cardId)}
            {#if cardId === 'history' && medicalHistory !== null}
              <HistoryCard history={medicalHistory} conditions={summary?.conditions ?? null} timeZone={officeZone} today={today ?? ''} />
            {:else if cardId === 'plan'}
              <PlanCard {summary} held={heldAnywhere} today={today ?? ''} />
            {:else if cardId === 'perio'}
              <PerioSummaryCard exams={summary === null ? null : summaryFigures(summary.perio_exams)} maintenance={summary?.perio_maintenance_status ?? null} today={today ?? ''} onopen={openPerio} />
            {:else if cardId === 'glance'}
              <GlanceCard summary={summary} held={heldAnywhere} today={today ?? ''} onbook={() => onintent({ type: 'book' })} />
            {:else if cardId === 'prescriptions' && prescriptions !== null}
              <PrescriptionsCard {prescriptions} />
            {/if}
          {/each}
        </div>
      {/if}
    </div>
    {#if shownStatus !== ''}
      <p class="status" data-testid="chart-status" role="status">{shownStatus}</p>
    {/if}
  {/if}
  {#if toast?.kind === 'primary'}
    {@const commandId = toast.commandId}
    <div class="toast toast-primary" data-testid="primary-teeth-toast" role="status">
      <span>{payload?.show_primary_teeth ? 'Primary teeth shown' : 'Primary teeth hidden'}</span>
      <button type="button" data-testid="primary-teeth-undo" aria-keyshortcuts={undoShortcut} disabled={saving} onclick={() => void undoPrimary(commandId)}>
        <kbd>{undoKey}</kbd> Undo
      </button>
    </div>
  {:else if toast?.kind === 'notice'}
    <p class="toast toast-recorded" data-testid="chart-toast" role="status"
      onpointerenter={() => holdToast('pointer', true)}
      onpointerleave={() => holdToast('pointer', false)}
      onfocusin={() => holdToast('focus', true)}
      onfocusout={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null) && toast?.kind === 'notice') holdToast('focus', false);
      }}
    >
      {toast.message}
    </p>
  {:else if toast?.kind === 'recorded'}
    <p class="toast toast-recorded" data-testid="chart-toast" role="status"
      onpointerenter={() => holdToast('pointer', true)}
      onpointerleave={() => holdToast('pointer', false)}
      onfocusin={() => holdToast('focus', true)}
      onfocusout={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null) && toast?.kind === 'recorded') holdToast('focus', false);
      }}
    >
      Recorded: {toast.preview}{#if toast.undo}{' · '}<button type="button" data-testid="chart-undo" aria-keyshortcuts={undoShortcut} onclick={toast.undo}><kbd>{undoKey}</kbd> Undo</button>{/if}
    </p>
  {/if}
  {#if toothCard}
    <ToothCard
      x={toothCard.x}
      y={toothCard.y}
      tooth={toothCard.tooth}
      rows={cardRows}
      images={cardImages}
      imagesState={cardDocuments.state}
      onselect={chooseCardEntry}
      onclose={closeToothCard}
    />
  {/if}
  {#if menu}
    <ContextMenu x={menu.x} y={menu.y} rows={menu.rows} onchoose={chooseRow} onclose={closeMenu} />
  {/if}
</div>

<style>
  .screen {
    height: 100vh;
    min-height: 100vh;
    display: flex;
    flex-direction: column;
    padding-bottom: var(--command-bar-offset);
    background: var(--ground);
    color: var(--ink);
    outline: none;
  }

  .screen:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--secondary);
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
  }

  .toast {
    position: fixed;
    z-index: 5;
    bottom: calc(var(--command-bar-offset) + var(--space-2));
    background: var(--ink);
    color: var(--surface);
    font-size: 13px;
    font-weight: 600;
  }

  .toast kbd {
    font: inherit;
    font-weight: 700;
    opacity: 0.8;
  }

  .toast-primary {
    right: 16px;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    border-radius: 10px;
  }

  .toast-primary button {
    height: 28px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 700;
  }

  .toast-recorded {
    left: 50%;
    transform: translateX(-50%);
    margin: 0;
    padding: 10px 14px;
    border-radius: 8px;
    box-shadow: var(--shadow);
  }

  .toast-recorded button {
    border: 0;
    padding: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    font-weight: 700;
    text-decoration: underline;
    cursor: pointer;
  }

  .readonly {
    flex: none;
    margin: var(--space-3) var(--space-4) 0;
    padding: var(--space-2) var(--space-3);
    border-radius: 8px;
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-weight: 600;
  }

  .conflict-banner {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    margin: var(--space-3) var(--space-4) 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--warn-ink);
    border-radius: 8px;
    background: var(--warn-fill);
    color: var(--warn-ink);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .conflict-text {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }

  .conflict-actions {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .conflict-actions button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .conflict-banner .tnum {
    font-variant-numeric: tabular-nums;
  }

  .tabs kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    border: 1px solid var(--hairline);
    border-bottom-width: 2px;
    border-radius: 5px;
    background: var(--kbd-bg);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 10.5px;
    font-weight: 500;
  }

  .body {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
    align-items: stretch;
    gap: var(--space-4);
    padding: var(--space-3) var(--space-4) var(--space-3);
  }

  .main {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .stage {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .tabs {
    display: flex;
    gap: var(--space-1);
  }

  .tabs button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--secondary);
    font-size: var(--text-base);
    font-weight: 600;
  }

  .tabs button.on {
    background: var(--accent-soft);
    color: var(--accent-ink);
    border-color: var(--accent-line);
  }

  @media (any-pointer: coarse), (max-width: 899px) {
    .tabs kbd {
      display: none;
    }
  }

  .board {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--stage);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-panel);
    box-shadow: var(--shadow);
  }

  .board.graph-open {
    overflow: auto;
  }

  .board-chart {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: row;
    align-items: stretch;
    overflow: hidden;
  }

  .board-odontogram {
    position: relative;
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .board-images {
    flex: 0 0 0%;
    min-width: 0;
    max-width: 0;
    min-height: 0;
    overflow: hidden;
    display: flex;
    opacity: 0;
    transition:
      flex-basis 240ms cubic-bezier(0.22, 1, 0.36, 1),
      min-width 240ms cubic-bezier(0.22, 1, 0.36, 1),
      max-width 240ms cubic-bezier(0.22, 1, 0.36, 1),
      opacity 180ms ease;
  }

  .board-chart.has-selection .board-images {
    flex-basis: 26%;
    min-width: 220px;
    max-width: 300px;
    opacity: 1;
  }

  .board-top-overlay {
    position: absolute;
    top: var(--space-2);
    left: var(--space-2);
    right: var(--space-2);
    z-index: 6;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    pointer-events: none;
  }

  .board-left-controls {
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
  }

  .board-controls {
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: var(--space-2);
    flex: none;
  }

  .wm-trigger-wrap {
    position: relative;
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
  }

  .wm-caret {
    font-size: var(--text-xs);
    line-height: 1;
    opacity: 0.75;
  }

  .wm-popover {
    position: absolute;
    top: calc(100% + var(--space-1));
    right: 0;
    width: 320px;
    max-width: min(360px, 85vw);
    padding: var(--space-3);
    box-shadow: var(--shadow);
  }

  .wm-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-2);
  }

  .wm-head .panel-title {
    margin: 0;
  }

  .wm-head-count {
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .wm-list {
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: min(360px, 55vh);
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .wm-row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 5px 6px;
    border-radius: 6px;
  }

  .wm-row:hover {
    background: var(--ground);
  }

  .wm-dot {
    flex: none;
    width: 9px;
    height: 9px;
    border-radius: 999px;
    border: 1.5px solid var(--line);
    background: var(--surface);
  }

  .wm-dot.k-completed,
  .wm-dot.k-existing {
    background: var(--line);
  }

  .wm-dot.is-dashed {
    border-style: dashed;
  }

  .wm-row-text {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 6px;
  }

  .wm-row-label {
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wm-row-code {
    flex: none;
    color: var(--muted);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .wm-row-state {
    flex: none;
    color: var(--muted);
    font-size: var(--text-xs);
    text-transform: capitalize;
  }

  .wm-flag {
    flex: none;
  }

  .wm-flag path {
    fill: none;
    stroke: var(--planned-ink);
    stroke-width: 1.4;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .board :global(svg.chart) {
    flex: 1 1 0;
    align-self: stretch;
    width: 100%;
    height: 0;
    min-height: 0;
  }

  .legend-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-2);
  }

  .unplaced-explain {
    flex: 1 0 100%;
    min-width: 0;
  }

  .unplaced-heading {
    margin: 0;
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: 600;
    line-height: 16px;
  }

  .unplaced-note {
    margin: 2px 0 0;
    color: var(--secondary);
    font-size: var(--text-xs);
    line-height: 15px;
  }

  .legend-head .panel-title {
    margin: 0;
  }

  .legend-rows {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .legend-rows li {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--secondary);
    font-size: var(--text-xs);
    font-weight: 600;
    line-height: 16px;
  }

  .swatch {
    flex: none;
  }

  .swatch-tooth {
    fill: var(--tooth);
    stroke: var(--tooth-line);
    stroke-width: 1;
  }

  .ghost-tooth {
    fill: var(--tooth);
    stroke: var(--tooth-line);
    stroke-width: 1;
    opacity: 0.3;
  }

  .cross,
  .flag {
    fill: none;
    stroke: var(--ghost);
    stroke-width: 1.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .flag {
    stroke: var(--planned-ink);
  }

  .unplaced {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .unplaced .pill {
    height: 20px;
    padding: 0 8px;
    font-size: var(--text-xs);
  }

  .unplaced-label {
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .unplaced-none {
    color: var(--muted);
    font-size: var(--text-sm);
  }

  .strip {
    flex: 0 0 var(--strip-h);
    min-height: 0;
    display: flex;
    gap: var(--space-4);
  }

  .strip-tooth,
  .strip-notes {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .strip-tooth {
    flex: 2 1 0;
  }

  .strip-notes {
    flex: 1.3 1 0;
  }

  .strip-tooth > :global(section),
  .strip-notes > :global(section) {
    flex: 1 1 auto;
  }

  .rail {
    flex: 0 0 var(--rail-w);
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  .failure {
    margin: 8px 0 0;
    padding: 16px;
    color: var(--alert);
  }

  .status {
    flex: none;
    margin: var(--space-2) var(--space-4) var(--space-2);
    color: var(--secondary);
    font-size: var(--text-base);
    font-weight: 600;
  }

  @media (max-width: 1199px) {
    .body {
      flex-direction: column;
      overflow: auto;
    }

    .main,
    .stage {
      flex: none;
    }

    .board {
      flex: none;
      min-height: 420px;
    }

    .strip {
      flex: none;
      flex-direction: column;
    }

    .strip-tooth,
    .strip-notes {
      flex: none;
      min-height: var(--strip-h);
    }

    .rail {
      flex: none;
      overflow: visible;
      padding-bottom: var(--space-4);
    }
  }

  @media (max-width: 767px) {
    .board-chart {
      flex-direction: column;
    }

    .board-images {
      flex: none;
      width: 100%;
      min-width: 0;
      max-width: none;
      max-height: 0;
      transition:
        max-height 220ms cubic-bezier(0.22, 1, 0.36, 1),
        opacity 180ms ease;
    }

    .board-chart.has-selection .board-images {
      flex-basis: auto;
      min-width: 0;
      max-width: none;
      max-height: 240px;
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .board-images {
      transition: none;
    }
  }

  @page perio-report {
    size: landscape;
    margin: 10mm;
  }

  @media print {
    :global(.app-shell:has([data-testid='perio-report']):not(:has(> [data-testid='daysheet-card'], > [data-print-host]))) {
      min-height: 0;
      padding: 0;
      background: #fff;
    }

    :global(.app-shell:has([data-testid='perio-report']):not(:has(> [data-testid='daysheet-card'], > [data-print-host])) > :not([data-testid='chart'])) {
      display: none;
    }

    .screen.printing {
      page: perio-report;
      display: block;
      height: auto;
      min-height: 0;
      padding: 0;
      background: #fff;
      color: #000;
    }

    .screen.printing > :global(:not(.body)) {
      display: none;
    }

    .screen.printing .body,
    .screen.printing .main,
    .screen.printing .stage,
    .screen.printing .board {
      display: block;
      min-height: 0;
      padding: 0;
      overflow: visible;
      border: 0;
      border-radius: 0;
      box-shadow: none;
      background: #fff;
    }

    .screen.printing .board > :global([data-testid='perio-exams']) {
      display: none;
    }

    .screen.patient-printing .board > :global([data-testid='perio-report']),
    .screen.patient-printing .board > :global([data-testid='perio-grid']),
    .screen.patient-printing .board > :global([data-testid='perio-compare-graph']) {
      display: none;
    }
  }

  .legend-trigger-wrap {
    position: relative;
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: var(--space-1);
  }

  .legend-trigger,
  .wm-trigger,
  .strip-mode-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 24px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
    flex: none;
    cursor: pointer;
  }

  .legend-trigger.has-unplaced {
    border-color: var(--warn-ink);
    background: var(--warn-fill);
    color: var(--warn-ink);
  }

  .legend-trigger:hover,
  .wm-trigger:hover,
  .strip-mode-toggle:hover {
    border-color: var(--accent);
    color: var(--ink);
  }

  .legend-popover {
    position: absolute;
    top: calc(100% + var(--space-1));
    right: 0;
    width: 280px;
    max-width: 80vw;
    padding: var(--space-3);
    box-shadow: var(--shadow);
  }

  .strip-mode-toggle {
    align-self: flex-start;
    flex: none;
  }

  .draft-recovery-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border-bottom: 1px solid var(--warn-ink);
    background: var(--warn-fill);
    color: var(--ink);
    font-size: var(--text-sm);
  }

  .draft-recovery-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .draft-recovery-error {
    color: var(--warn-ink);
    font-size: var(--text-xs);
  }

  .draft-recovery-actions {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-2);
  }

  .draft-btn {
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--surface);
    color: var(--ink);
    padding: var(--space-1) var(--space-2);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .draft-btn.primary {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--on-accent);
  }
</style>
