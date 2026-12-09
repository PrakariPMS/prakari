<script lang="ts">
  import { newIdempotencyKey } from '../idempotency';
  import { isLeaving } from '../leaving';
  import { ApiError, recordPerioSurfaceRecession, runChartCommands } from '../api/api';
  import type {
    ChartEntryPayload,
    CoreCommandPayload,
    OpenPlannedItemPayload,
    PerioMaintenanceStatusPayload,
    PerioSiteConflictPayload,
    ProcedureCodePayload,
  } from '../api/types';
  import { NO_EDITION_MESSAGE } from './codeEdition';
  import { codeLookup, type CatalogCode, type ProphyDentition } from './codeLookup';
  import { completionConfirm } from './completionConfirm';
  import { entryRef } from './entryKind';
  import { missingTeethInSpans, skipMissingEntries } from './perioGrid';
  import { DEFAULT_UNDO_REASON, codeNotInForceBlock, completeWord, firstEffectiveByCode, missingToothHint, parse, perioReportPreview, presenceMarkCodeIds, probeJumpOf, surfaceRecessionOf, carriesVisitLink, type CoreCommand, type PerioEntry, type PerioSite, type QuickLineContext, type SurfaceRecessionCommand } from './quickLine';
  import {
    QUEUED_SUBMIT_PREVIEW,
    beginInflight,
    cancelPending,
    idleLineQueue,
    queueEnter,
    refuseInflight,
    releaseQueued,
    type LineQueue,
  } from './quickLineQueue';
  import { PAST_EXAM_REFUSAL } from './probePath';
  import {
    classifyProbeFailure,
    heldGuardSentence,
    idleProbeQueue,
    laterReadingsNote,
    probePostSignal,
    transition,
    unsavedLine,
    type ProbeEvent,
    type ProbeFailure,
    type ProbeQueue,
    type ProbeStep,
  } from './probeQueue';
  import { RELOAD_FAILED_MESSAGE, reloadFailureText, sendFailureText, STALE_VISIT_MESSAGE, undoFailureText } from './refusalText';
  import { repeatOnSelection } from './repeat';
  import { jumpedDate, nearestStopOnOrBefore } from './timeline';
  import { NO_PROVIDER_MESSAGE } from './visitProvider';
  import { onApplePlatform, undoKeyLabel } from '../undoKey';
  import { isKeyHintsChord } from '../menu/keyHints';
  import { applyQuickLineOption, suggestQuickLineNext, type QuickLineOption } from './quickLineHints';
  import QuickButtonsBar from './QuickButtonsBar.svelte';
  import {
    applyQuickButtonClick,
    clearQuickButtons,
    defaultQuickButtons,
    expandQuickButtonTrigger,
    isBackslashArmed,
    loadQuickButtons,
    saveQuickButtons,
    subscribeQuickButtons,
    type QuickButton,
  } from './quickButtons';
  import type { ChartRoleProfile } from './railOrder';
  import { tick, untrack } from 'svelte';

  export type QuickLineLaunch = {
    id: number;
    kind: 'focus' | 'seed' | 'repeat';
    digit: string;
  };

  export type QuickLineNotice = {
    preview: string;
    undo?: () => void;
  };

  export type ChartRun =
    | { id: number; kind: 'line'; line: string }
    | { id: number; kind: 'commands'; preview: string; commands: CoreCommand[] }
    | { id: number; kind: 'probe'; preview: string; commands: CoreCommand[] }
    | { id: number; kind: 'probe_send' }
    | { id: number; kind: 'undo' };

  export type PerioConflictDetail = {
    conflict: PerioSiteConflictPayload;
    commands: CoreCommand[];
    preview: string;
  };

  export type ReloadScope =
    | { kind: 'full' }
    | { kind: 'perio'; examId?: string | null; refreshList?: boolean; refreshSummary?: boolean }
    | { kind: 'clinical' };

  type Props = {
    chartId: string;
    reloads: number;
    loads: number;
    selection: number[];
    today: string;
    viewingPast: boolean;
    stops: string[];
    entries: ChartEntryPayload[];
    codes: ProcedureCodePayload[];
    codeEdition: string;
    dentition?: ProphyDentition;
    perioMaintenance?: PerioMaintenanceStatusPayload | null;
    plannedItems: OpenPlannedItemPayload[];
    providerId: string;
    providerName: string;
    officeId: string;
    visitAppointmentId: string | null;
    procedureBlock: string;
    perioTab: boolean;
    perioRevision?: number;
    perioReadOnly: boolean;
    perioReadOnlySentence?: string;
    comparing?: boolean;
    missingTeeth: number[];
    perioAbsentTeeth: readonly number[];
    perioNoReadings: Record<number, string>;
    launch: QuickLineLaunch;
    entryDateRequest: { id: number; date: string };
    run: ChartRun | null;
    onsnap: () => void;
    onjump: (date: string) => void;
    onprobejump: (tooth: number, site: PerioSite) => void;
    onprobeblock: (sentence: string) => void;
    onperioconflict?: (detail: PerioConflictDetail) => void;
    onreload: (scope?: ReloadScope) => Promise<void>;
    onundone: () => void;
    onsignedout: () => void;
    onchartfocus: () => void;
    ontoast: (notice: QuickLineNotice) => void;
    toastShown: boolean;
    ondismisstoast: () => void;
    probe?: ProbeQueue;
    userId?: string;
    roleProfile?: ChartRoleProfile;
  };

  let {
    chartId,
    reloads,
    loads,
    selection,
    today,
    viewingPast,
    stops,
    entries,
    codes,
    codeEdition,
    dentition = 'adult',
    perioMaintenance = null,
    plannedItems,
    providerId,
    providerName,
    officeId,
    visitAppointmentId,
    procedureBlock,
    perioTab,
    perioRevision = undefined,
    perioReadOnly,
    perioReadOnlySentence = PAST_EXAM_REFUSAL,
    comparing = false,
    missingTeeth,
    perioAbsentTeeth,
    perioNoReadings,
    launch,
    entryDateRequest,
    run,
    onsnap,
    onjump,
    onprobejump,
    onprobeblock,
    onperioconflict = undefined,
    onreload,
    onundone,
    onsignedout,
    onchartfocus,
    ontoast,
    toastShown,
    ondismisstoast,
    probe = $bindable(idleProbeQueue()),
    userId = '',
    roleProfile = 'dentist',
  }: Props = $props();

  let text = $state('');
  let caret = $state(0);
  let hintsOpen = $state(false);
  let buttonsEditing = $state(false);
  let quickButtons = $state<QuickButton[]>([]);
  const buttonArea = $derived(perioTab ? 'perio' : 'chart');
  const backslashArmed = $derived(isBackslashArmed(text, caret));

  $effect(() => {
    const uid = userId;
    const area = buttonArea;
    const role = roleProfile;
    const refresh = () => {
      quickButtons = loadQuickButtons(uid, area, role);
    };
    refresh();
    return subscribeQuickButtons(refresh);
  });

  function saveButtons(next: QuickButton[]) {
    quickButtons = next;
    saveQuickButtons(userId, buttonArea, next);
  }

  function resetButtons() {
    clearQuickButtons(userId, buttonArea);
    quickButtons = defaultQuickButtons(buttonArea, roleProfile);
  }

  function pickQuickButton(button: QuickButton) {
    const pos = input?.selectionStart ?? caret;
    const applied = applyQuickButtonClick(text, pos, button);
    text = applied.text;
    caret = applied.caret;
    armedLine = null;
    refusal = '';
    void tick().then(() => {
      input?.focus();
      input?.setSelectionRange(applied.caret, applied.caret);
    });
  }

  function onLineInput() {
    syncCaret();
    const expanded = expandQuickButtonTrigger(text, caret, quickButtons);
    if (expanded !== null) {
      text = expanded.text;
      caret = expanded.caret;
      armedLine = null;
      refusal = '';
      void tick().then(() => {
        input?.setSelectionRange(expanded.caret, expanded.caret);
      });
    }
  }
  let entryDate = $state('');
  let lastInput = $state('');
  let armedLine = $state<string | null>(null);
  let refusal = $state('');
  let busy = $state(false);
  let queue = $state<LineQueue>(idleLineQueue());
  let input = $state<HTMLInputElement | null>(null);
  let lastUndoIds: string[] | null = null;
  let lastUndoIsPerio = false;
  let lastUndoIsCarry = false;
  let seenLaunch = 0;
  let seenEntryDate = 0;
  let seenRun = 0;
  let draining = false;
  let snappedText = '';
  let entryKey = '';
  let entryFor = '';
  const undoKey = undoKeyLabel(onApplePlatform());

  const probeLine = $derived(unsavedLine(probe));

  const lookup = $derived(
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

  const presenceCodes = $derived(
    presenceMarkCodeIds(codes.map((code) => ({ id: code.id, chartEffect: code.chart_effect }))),
  );

  const codeById = $derived(new Map(codes.map((code) => [code.id, code])));

  function perioClinicalWarnings(commands: readonly CoreCommand[]): string[] {
    if (perioMaintenance === null || !perioMaintenance.active_perio) return [];
    const notices: string[] = [];
    const seen = new Set<string>();
    const add = (message: string) => {
      if (!seen.has(message)) {
        seen.add(message);
        notices.push(message);
      }
    };
    const checkCode = (codeId: string, serviceDate: string | null) => {
      const entry = codeById.get(codeId);
      if (entry === undefined) return;
      const upper = entry.code.toUpperCase();
      if (upper === 'D1110' || upper === 'DEMO-PROPHY') {
        add('Patient has active periodontal diagnosis / SRP history — consider D4910 (periodontal maintenance) instead of D1110.');
      }
      if (
        upper === 'D4910' &&
        serviceDate !== null &&
        perioMaintenance.latest_srp_on !== null &&
        perioMaintenance.maintenance_payable_on !== null &&
        serviceDate < perioMaintenance.maintenance_payable_on
      ) {
        const unit = perioMaintenance.wait_weeks === 1 ? 'week' : 'weeks';
        add(
          `Payer requires at least ${perioMaintenance.wait_weeks} ${unit} between SRP (${perioMaintenance.latest_srp_on}) and D4910; maintenance becomes payable on ${perioMaintenance.maintenance_payable_on}.`,
        );
      }
    };
    for (const command of commands) {
      if (command.command === 'record_completed_procedure' || command.command === 'complete_procedure') {
        checkCode(command.input.procedure_code_id, command.input.service_date);
      }
    }
    return notices;
  }

  const firstEffective = $derived(
    firstEffectiveByCode(codes.map((code) => ({ id: code.id, firstEffectiveFrom: code.first_effective_from }))),
  );

  function perioEntriesOf(command: CoreCommand): PerioEntry[] | null {
    if (command.command === 'record_perio_readings') return command.input.entries;
    return null;
  }

  function replacePerioEntries(command: CoreCommand, entries: PerioEntry[]): CoreCommand {
    if (command.command === 'record_perio_readings') {
      return { command: 'record_perio_readings', input: { ...command.input, entries } };
    }
    return command;
  }

  function commandsSkippingMissing(
    commands: CoreCommand[],
    missing: ReadonlySet<number>,
  ): { commands: CoreCommand[]; error: string; warning: string } {
    const spans = commands.flatMap((command) => perioEntriesOf(command) ?? []).map((entry) => entry.teeth);
    if (spans.length === 0) return { commands, error: '', warning: '' };
    const skipped = missingTeethInSpans(spans, missing);
    if (skipped.length === 0) return { commands, error: '', warning: '' };
    const next = commands.map((command) => {
      const entries = perioEntriesOf(command);
      if (!entries) return command;
      return replacePerioEntries(command, skipMissingEntries(entries, missing));
    });
    const emptied = next.some((command) => {
      const entries = perioEntriesOf(command);
      return entries !== null && entries.length === 0;
    });
    if (emptied) return { commands, error: 'Every tooth in that range is missing.', warning: '' };
    return {
      commands: next,
      error: '',
      warning: `Skipped missing ${skipped.map((tooth) => `#${tooth}`).join(', ')}.`,
    };
  }

  function lineContext(): QuickLineContext {
    return {
      selection,
      perioTab,
      chartId,
      today,
      entryDate,
      providerId,
      officeId,
      visitAppointmentId,
      codeEdition,
      codes: lookup,
      plannedItems: plannedItems.map((item) => ({
        planItemId: item.plan_item_id,
        procedureCodeId: item.procedure_code_id,
        target: item.target,
        label: item.label,
      })),
      entries: entries.map(entryRef),
    };
  }

  const view = $derived.by(() => {
    const trimmed = text.trim();
    const date = jumpedDate(trimmed);
    if (date) {
      const stop = nearestStopOnOrBefore(stops, date);
      if (!stop) {
        return { preview: '', error: 'No chart history on or before that date.', warnings: [] as string[], runnable: null };
      }
      return { preview: `View ${stop}`, error: '', warnings: [] as string[], runnable: null };
    }
    if (trimmed === '') return { preview: '', error: '', warnings: [] as string[], runnable: null };
    const probeJump = perioTab ? probeJumpOf(trimmed) : null;
    if (probeJump) {
      if (perioAbsentTeeth.includes(probeJump.tooth)) {
        return { preview: '', error: perioNoReadings[probeJump.tooth] ?? '', warnings: [] as string[], runnable: null };
      }
      return { preview: `Jump to #${probeJump.tooth} ${probeJump.site}`, error: '', warnings: [] as string[], runnable: null };
    }
    const surfaceRec = perioTab ? surfaceRecessionOf(trimmed) : null;
    if (surfaceRec !== null) {
      if ('code' in surfaceRec) {
        return { preview: '', error: surfaceRec.message, warnings: [] as string[], runnable: null };
      }
      if (perioAbsentTeeth.includes(surfaceRec.tooth)) {
        return { preview: '', error: perioNoReadings[surfaceRec.tooth] ?? '', warnings: [] as string[], runnable: null };
      }
      return { preview: surfaceRec.preview, error: '', warnings: [] as string[], runnable: null };
    }
    if (trimmed === '.' && lastInput === '') {
      return { preview: '', error: 'Nothing to repeat.', warnings: [] as string[], runnable: null };
    }
    const result = trimmed === '.' ? repeatOnSelection(lastInput, lineContext()) : parse(trimmed, lineContext());
    if (!result.ok) {
      return {
        preview: '',
        error: result.errors.map((issue) => issue.message).join(' '),
        warnings: result.warnings.map((warning) => warning.message),
        runnable: null,
      };
    }
    const adjusted = commandsSkippingMissing(result.commands, new Set(perioAbsentTeeth));
    const warnings = result.warnings.map((warning) => warning.message);
    if (adjusted.warning !== '') warnings.push(adjusted.warning);
    const hint = missingToothHint(adjusted.commands, new Set(missingTeeth), presenceCodes);
    if (hint !== '') warnings.push(hint);
    for (const warning of perioClinicalWarnings(adjusted.commands)) warnings.push(warning);
    if (adjusted.error !== '') {
      return { preview: '', error: adjusted.error, warnings, runnable: null };
    }
    const block = recordingBlock(adjusted.commands);
    if (block !== '') {
      return { preview: '', error: block, warnings, runnable: null };
    }
    return {
      preview: result.preview,
      error: '',
      warnings,
      runnable: { ...result, commands: adjusted.commands },
    };
  });

  function recordingBlock(commands: CoreCommand[]): string {
    const recordsProcedure = commands.some(
      (command) =>
        command.command === 'complete_procedure' || command.command === 'record_completed_procedure',
    );
    if (!recordsProcedure) return '';
    if (procedureBlock !== '') return procedureBlock;
    if (providerId === '') return NO_PROVIDER_MESSAGE;
    if (codeEdition === '') return NO_EDITION_MESSAGE;
    return codeNotInForceBlock(commands, firstEffective);
  }

  const confirmText = $derived.by(() => {
    const trimmed = text.trim();
    if (armedLine === null || armedLine !== trimmed) return '';
    const result = view.runnable;
    if (!result?.confirm) return '';
    return completionConfirm(result.commands, codes, providerName);
  });

  $effect(() => {
    chartId;
    entryDate = today;
    text = '';
    lastInput = '';
    armedLine = null;
    refusal = '';
    queue = idleLineQueue();
    entryKey = '';
    entryFor = '';
    lastUndoIds = null;
    lastUndoIsPerio = false;
    lastUndoIsCarry = false;
    probeEvent({ type: 'chart_left' });
  });

  $effect(() => () => {
    probeEvent({ type: 'chart_left' });
  });

  $effect(() => {
    onprobeblock(probe.state === 'held_signed_out' ? unsavedLine(probe) : '');
  });

  $effect(() => {
    if (probe.state === 'idle') return;
    const warn = (event: BeforeUnloadEvent) => {
      if (!isLeaving()) event.preventDefault();
    };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  });

  $effect(() => {
    loads;
    refusal = '';
  });

  $effect(() => {
    reloads;
    entryKey = '';
    entryFor = '';
  });

  $effect(() => {
    const value = text;
    if (value !== '') refusal = '';
  });

  $effect(() => {
    if (!viewingPast) {
      snappedText = '';
      return;
    }
    const trimmed = text.trim();
    if (trimmed === '' || trimmed.startsWith('@')) return;
    if (snappedText === trimmed) return;
    snappedText = trimmed;
    onsnap();
  });

  $effect(() => {
    const current = launch;
    if (current.id === 0 || current.id === seenLaunch) return;
    seenLaunch = current.id;
    refusal = '';
    if (current.kind === 'seed') {
      text = current.digit;
      caret = current.digit.length;
      input?.focus();
      return;
    }
    if (current.kind === 'repeat') {
      text = '.';
      input?.focus();
      void submit();
      return;
    }
    input?.focus();
  });

  $effect(() => {
    const current = entryDateRequest;
    if (current.id === 0 || current.id === seenEntryDate) return;
    seenEntryDate = current.id;
    entryDate = current.date;
    armedLine = null;
    entryKey = '';
    refusal = '';
  });

  $effect(() => {
    const current = run;
    if (current === null || current.id === seenRun) return;
    seenRun = current.id;
    if (current.kind === 'line') {
      text = current.line;
      armedLine = null;
      refusal = '';
      void tick().then(() => {
        void submit();
      });
      return;
    }
    if (current.kind === 'undo') {
      void undoLast();
      return;
    }
    if (current.kind === 'probe') {
      keyProbe(current.preview, current.commands);
      return;
    }
    if (current.kind === 'probe_send') {
      sendHeldProbe();
      return;
    }
    void commit(current.preview, current.preview, current.commands, false);
  });

  const PROBE_WAIT_MS = 10;

  function probeEvent(event: ProbeEvent): ProbeStep | null {
    const step = transition(untrack(() => probe), event);
    if (step !== null) probe = step.queue;
    return step;
  }

  function keyProbe(preview: string, commands: CoreCommand[]) {
    if (perioReadOnly) {
      refusal = perioReadOnlySentence;
      return;
    }
    const step = probeEvent({ type: 'keyed', entry: { key: newIdempotencyKey(), preview, commands } });
    if (step?.send) void drainProbe();
  }

  function sendHeldProbe() {
    const step = probeEvent({ type: 'retry' });
    if (step?.send) void drainProbe();
  }

  function heldBlock(commands: CoreCommand[]): string {
    return commands.some((command) => command.command === 'record_perio_readings') ? heldGuardSentence(probe) : '';
  }

  async function drainProbe() {
    if (draining) return;
    draining = true;
    try {
      while (probe.state === 'sending') {
        if (busy || queue.inflight !== null) {
          await new Promise((resolve) => setTimeout(resolve, PROBE_WAIT_MS));
          continue;
        }
        const head = probe.entries[0];
        const result = await commit(head.preview, head.preview, head.commands, false, {
          key: head.key,
          signal: probePostSignal(),
        });
        const step = probeEvent({ type: result });
        if (step !== null) refusal += laterReadingsNote(step.dropped);
      }
    } finally {
      draining = false;
    }
  }

  function showToast(preview: string, commandIds: string[], undoable: boolean, perio: boolean, carry: boolean) {
    if (undoable) {
      lastUndoIds = commandIds;
      lastUndoIsPerio = perio;
      lastUndoIsCarry = carry;
    }
    ontoast({ preview, undo: undoable ? () => void undoLast() : undefined });
  }

  function keyForLine(trimmed: string): string {
    if (entryFor !== trimmed || entryKey === '') {
      entryKey = newIdempotencyKey();
      entryFor = trimmed;
    }
    return entryKey;
  }

  function payloadCommand(command: CoreCommand): CoreCommandPayload {
    if (
      command.command === 'record_perio_readings' &&
      command.input.expected_revision === undefined &&
      perioRevision !== undefined
    ) {
      return {
        command: 'record_perio_readings',
        input: { ...command.input, expected_revision: perioRevision },
      } as CoreCommandPayload;
    }
    return command as CoreCommandPayload;
  }

  function isPerioSiteConflict(body: unknown): body is PerioSiteConflictPayload {
    return (
      typeof body === 'object' &&
      body !== null &&
      'error' in body &&
      body.error === 'perio_site_conflict' &&
      'tooth' in body &&
      'site' in body &&
      'current_revision' in body
    );
  }

  function lineAccepted(line: string): boolean {
    const date = jumpedDate(line);
    if (date) return nearestStopOnOrBefore(stops, date) !== null;
    if (perioTab) {
      const surfaceRec = surfaceRecessionOf(line);
      if (surfaceRec !== null && !('code' in surfaceRec)) return !perioAbsentTeeth.includes(surfaceRec.tooth);
    }
    return text.trim() === line && view.runnable !== null;
  }

  async function commitSurfaceRecession(trimmed: string, command: SurfaceRecessionCommand): Promise<void> {
    const held = heldGuardSentence(probe);
    if (held !== '') {
      busy = false;
      refusal = held;
      return;
    }
    const kept = text;
    queue = beginInflight(kept);
    busy = true;
    refusal = '';
    text = '';
    let recessionOutcome;
    try {
      recessionOutcome = await recordPerioSurfaceRecession(chartId, {
        idempotency_key: keyForLine(trimmed),
        exam_id: null,
        exam_on: today,
        tooth: command.tooth,
        surface: command.surface,
        max_recession_mm: command.max_recession_mm,
      });
    } catch (error) {
      const refused = refuseInflight(queue);
      queue = refused.queue;
      text = refused.text;
      busy = false;
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return;
      }
      await tick();
      refusal = sendFailureText(error);
      return;
    }
    lastInput = trimmed;
    armedLine = null;
    try {
      await onreload({
        kind: 'perio',
        examId: recessionOutcome.exam_id,
        refreshList: false,
        refreshSummary: false,
      });
    } catch (error) {
      ontoast({ preview: command.preview });
      const pending = queue.pending;
      queue = idleLineQueue();
      if (pending !== null) text = pending;
      busy = false;
      refusal = error instanceof ApiError && error.status === 401 ? RELOAD_FAILED_MESSAGE : reloadFailureText(error);
      return;
    }
    ontoast({ preview: command.preview });
    const pending = queue.pending;
    if (pending !== null) text = pending;
    await tick();
    const released = releaseQueued(queue, pending !== null && lineAccepted(pending));
    queue = released.queue;
    if (released.action === 'keep') {
      text = released.line;
      busy = false;
      return;
    }
    if (released.action === 'post') {
      text = released.line;
      await runSubmit();
      return;
    }
    busy = false;
  }

  async function staleVisitRefusal(): Promise<string> {
    try {
      await onreload({ kind: 'full' });
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return '';
      }
      return reloadFailureText(error);
    }
    return STALE_VISIT_MESSAGE;
  }

  async function commit(
    trimmed: string,
    preview: string,
    commands: CoreCommand[],
    rememberLine: boolean,
    probeSend?: { key: string; signal: AbortSignal },
  ): Promise<'acknowledged' | ProbeFailure> {
    if (probeSend === undefined && perioReadOnly) {
      busy = false;
      refusal = perioReadOnlySentence;
      return 'refused';
    }
    const held = probeSend === undefined ? heldBlock(commands) : '';
    if (held !== '') {
      busy = false;
      refusal = held;
      return 'refused';
    }
    const kept = text;
    queue = beginInflight(kept);
    busy = true;
    refusal = '';
    text = '';
    let outcome;
    try {
      outcome = await runChartCommands(
        chartId,
        probeSend?.key ?? keyForLine(trimmed),
        commands.map(payloadCommand),
        probeSend?.signal,
      );
    } catch (error) {
      const waiting = queue.pending;
      const refused = refuseInflight(queue);
      queue = refused.queue;
      text = probeSend !== undefined && waiting !== null ? waiting : refused.text;
      busy = false;
      if (probeSend !== undefined) {
        const failure = classifyProbeFailure(error);
        if (failure !== 'refused') return failure;
      } else if (error instanceof ApiError && error.status === 401) {
        onsignedout();
        return 'refused';
      }
      await tick();
      if (
        error instanceof ApiError &&
        error.status === 409 &&
        error.code === 'perio_site_conflict' &&
        isPerioSiteConflict(error.body)
      ) {
        entryKey = '';
        entryFor = '';
        text = '';
        armedLine = null;
        refusal = '';
        onperioconflict?.({ conflict: error.body, commands, preview });
        return 'refused';
      }
      if (error instanceof ApiError && error.status === 404 && commands.some(carriesVisitLink)) {
        refusal = await staleVisitRefusal();
        return 'refused';
      }
      refusal = sendFailureText(error);
      return 'refused';
    }
    if (rememberLine && trimmed !== '.') lastInput = trimmed;
    armedLine = null;
    const announce = () =>
      showToast(
        perioReportPreview(preview, commands, outcome.perio_sites),
        outcome.command_ids,
        outcome.undoable,
        commands.some((command) => command.command === 'record_perio_readings'),
        commands.some((command) => command.command === 'carry_forward_perio_exam'),
      );
    const isPerioWrite =
      commands.length > 0 &&
      commands.every(
        (command) =>
          command.command === 'record_perio_readings' || command.command === 'carry_forward_perio_exam',
      );
    const isPerioUndo =
      perioTab && commands.length > 0 && commands.every((command) => command.command === 'undo');
    const reloadScope: ReloadScope = isPerioWrite
      ? {
          kind: 'perio',
          examId: outcome.perio_exam_id ?? null,
          refreshList: commands.some((command) => command.command === 'carry_forward_perio_exam'),
          refreshSummary: commands.some((command) => command.command === 'carry_forward_perio_exam'),
        }
      : isPerioUndo
        ? {
            kind: 'perio',
            examId: outcome.perio_exam_id,
            refreshList: true,
            refreshSummary: true,
          }
        : { kind: 'clinical' };
    try {
      await onreload(reloadScope);
    } catch (error) {
      announce();
      const pending = queue.pending;
      queue = idleLineQueue();
      if (pending !== null) text = pending;
      busy = false;
      refusal = error instanceof ApiError && error.status === 401 ? RELOAD_FAILED_MESSAGE : reloadFailureText(error);
      return 'acknowledged';
    }
    announce();
    if (queue.pending !== null) text = queue.pending;
    await tick();
    const pending = queue.pending;
    const released = releaseQueued(queue, pending !== null && lineAccepted(pending));
    queue = released.queue;
    if (released.action === 'keep') {
      text = released.line;
      busy = false;
      return 'acknowledged';
    }
    if (released.action === 'post') {
      text = released.line;
      await runSubmit();
      return 'acknowledged';
    }
    busy = false;
    return 'acknowledged';
  }

  async function runSubmit() {
    if (perioReadOnly) {
      busy = false;
      refusal = perioReadOnlySentence;
      return;
    }
    const trimmed = text.trim();
    if (trimmed === '') {
      busy = false;
      return;
    }
    const date = jumpedDate(trimmed);
    if (date) {
      const stop = nearestStopOnOrBefore(stops, date);
      busy = false;
      if (!stop) return;
      text = '';
      refusal = '';
      armedLine = null;
      onjump(stop);
      return;
    }
    const probeJump = perioTab ? probeJumpOf(trimmed) : null;
    if (probeJump) {
      busy = false;
      if (perioAbsentTeeth.includes(probeJump.tooth)) return;
      text = '';
      refusal = '';
      onprobejump(probeJump.tooth, probeJump.site);
      return;
    }
    const surfaceRec = perioTab ? surfaceRecessionOf(trimmed) : null;
    if (surfaceRec !== null) {
      if ('code' in surfaceRec || perioAbsentTeeth.includes(surfaceRec.tooth)) {
        busy = false;
        return;
      }
      await commitSurfaceRecession(trimmed, surfaceRec);
      return;
    }
    const result = view.runnable;
    if (!result || !result.ok) {
      busy = false;
      return;
    }
    if (result.confirm && armedLine !== trimmed) {
      armedLine = trimmed;
      busy = false;
      return;
    }
    await commit(trimmed, result.preview, result.commands, true);
  }

  async function submit() {
    if (queue.inflight !== null) {
      queue = queueEnter(queue, text);
      return;
    }
    if (busy) return;
    await runSubmit();
  }

  async function undoLast() {
    if (lastUndoIds === null || busy) return;
    if (comparing && lastUndoIsPerio) {
      refusal = perioReadOnlySentence;
      return;
    }
    if ((lastUndoIsPerio || lastUndoIsCarry) && heldGuardSentence(probe) !== '') {
      refusal = heldGuardSentence(probe);
      return;
    }
    const ids = [...lastUndoIds].reverse();
    refusal = '';
    ondismisstoast();
    busy = true;
    try {
      await runChartCommands(
        chartId,
        newIdempotencyKey(),
        ids.map((id) => ({
          command: 'undo',
          undone_command_id: id,
          reason: DEFAULT_UNDO_REASON,
        })),
      );
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        onsignedout();
      } else {
        refusal = undoFailureText(error, undoKey);
      }
      busy = false;
      return;
    }
    const wasPerio = lastUndoIsPerio || lastUndoIsCarry;
    lastUndoIds = null;
    lastUndoIsPerio = false;
    lastUndoIsCarry = false;
    onundone();
    try {
      await onreload(
        wasPerio
          ? { kind: 'perio', refreshList: true, refreshSummary: true }
          : { kind: 'clinical' },
      );
    } catch (error) {
      refusal = error instanceof ApiError && error.status === 401 ? RELOAD_FAILED_MESSAGE : reloadFailureText(error);
    } finally {
      busy = false;
    }
  }

  const quickHints = $derived(
    hintsOpen
      ? suggestQuickLineNext({
          text,
          caret,
          perioTab,
          selection,
          codes,
        })
      : null,
  );

  function syncCaret() {
    caret = input?.selectionStart ?? text.length;
  }

  function chooseHint(option: QuickLineOption) {
    const applied = applyQuickLineOption(text, caret, option);
    text = applied.text;
    caret = applied.caret;
    armedLine = null;
    refusal = '';
    void tick().then(() => {
      input?.focus();
      input?.setSelectionRange(applied.caret, applied.caret);
    });
  }

  function onLineKeyDown(event: KeyboardEvent) {
    if (isKeyHintsChord(event)) {
      event.preventDefault();
      event.stopPropagation();
      syncCaret();
      hintsOpen = !hintsOpen;
      return;
    }
    if (event.key === 'Tab' && !event.shiftKey && input !== null) {
      const completion = completeWord(text, input.selectionStart ?? text.length);
      if (completion !== null) {
        event.preventDefault();
        text = completion.text;
        caret = completion.caret;
        armedLine = null;
        void tick().then(() => input?.setSelectionRange(completion.caret, completion.caret));
      }
      return;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (buttonsEditing) {
        buttonsEditing = false;
        return;
      }
      if (hintsOpen) {
        hintsOpen = false;
        return;
      }
      if (armedLine !== null && armedLine === text.trim()) {
        armedLine = null;
        return;
      }
      if (text !== '') {
        text = '';
        refusal = '';
        armedLine = null;
        queue = cancelPending(queue);
        return;
      }
      if (toastShown) {
        ondismisstoast();
        return;
      }
      onchartfocus();
      return;
    }
    if (event.key === 'Enter') {
      event.preventDefault();
      hintsOpen = false;
      void submit();
    }
  }
</script>

<div class="line">
  <div class="messages">
    {#if probeLine}
      <p class="warning" data-testid="probe-unsaved" role="alert">{probeLine}</p>
    {/if}
    {#if queue.pending !== null}
      <p class="preview" data-testid="quick-line-preview">{QUEUED_SUBMIT_PREVIEW}</p>
    {:else}
      {#if confirmText}
        <p class="confirm" data-testid="quick-line-confirm" role="status">{confirmText}</p>
      {/if}
      {#if refusal}
        <p class="error" data-testid="quick-line-error" role="alert">{refusal}</p>
      {:else if view.error}
        <p class="error" data-testid="quick-line-error" role="alert">{view.error}</p>
      {/if}
      {#if view.preview && !refusal}
        <p class="preview" data-testid="quick-line-preview">{view.preview}</p>
      {/if}
      {#each view.warnings as warning}
        <p class="warning" data-testid="quick-line-warning">{warning}</p>
      {/each}
    {/if}
    {#if quickHints !== null}
      <div class="hints" data-testid="quick-line-hints" role="region" aria-label={quickHints.heading}>
        <div class="hints-head">
          <span class="hints-title">{quickHints.heading}</span>
          <span class="hints-dismiss">Click to insert · Esc or ⌘? to close</span>
        </div>
        <div class="hints-list">
          {#each quickHints.options as option (option.token)}
            <button
              type="button"
              class="hint-chip"
              data-testid="quick-line-hint-option"
              data-token={option.token}
              onmousedown={(event) => event.preventDefault()}
              onclick={() => chooseHint(option)}
            >
              <kbd>{option.token}</kbd>
              <span class="hint-label">{option.label}</span>
            </button>
          {/each}
        </div>
      </div>
    {/if}
    {#if !perioReadOnly && buttonsEditing}
      <QuickButtonsBar
        mode="editor"
        buttons={quickButtons}
        armed={backslashArmed}
        currentLine={text}
        bind:editing={buttonsEditing}
        onpick={pickQuickButton}
        onsave={saveButtons}
        onreset={resetButtons}
      />
    {/if}
  </div>
  <div class="controls">
    <input
      bind:this={input}
      bind:value={text}
      class="entry"
      type="text"
      aria-label={perioTab ? 'Perio quick line' : 'Chart quick line'}
      data-testid="quick-line"
      data-perio={perioTab ? 'true' : 'false'}
      readonly={perioReadOnly}
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
      oninput={onLineInput}
      onclick={syncCaret}
      onkeyup={syncCaret}
      onblur={() => (hintsOpen = false)}
      onkeydown={onLineKeyDown}
    />
    {#if !perioTab}
      <input
        class="entry-date"
        type="date"
        aria-label="Entry date"
        data-testid="entry-date"
        bind:value={entryDate}
        disabled={busy}
        onchange={() => { armedLine = null; entryKey = ''; refusal = ''; }}
      />
    {/if}
    {#if !perioReadOnly}
      <div class="quick-inline">
        <QuickButtonsBar
          mode="bar"
          inline
          buttons={quickButtons}
          armed={backslashArmed}
          currentLine={text}
          bind:editing={buttonsEditing}
          onpick={pickQuickButton}
          onsave={saveButtons}
          onreset={resetButtons}
        />
      </div>
    {/if}
  </div>
</div>

<style>
  .line {
    display: contents;
  }

  .messages {
    grid-row: 2;
    grid-column: 2 / -1;
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    max-height: 30vh;
    overflow-y: auto;
  }

  .controls {
    grid-row: 3;
    grid-column: 2;
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .entry {
    flex: 1 1 280px;
    min-width: 180px;
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-family: var(--font-mono);
    font-size: 14px;
  }

  .quick-inline {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 58%;
    display: flex;
    align-items: center;
  }

  .entry:focus {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .entry-date {
    flex: none;
    height: 36px;
    padding: 0 var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }

  .preview,
  .warning,
  .error,
  .confirm {
    margin: 0;
    font-size: 13px;
  }

  .messages > :first-child {
    margin-top: var(--space-2);
  }

  .confirm {
    padding: 8px 10px;
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    color: var(--ink);
    font-weight: 600;
    line-height: 1.45;
  }

  .preview {
    font-weight: 600;
  }

  .warning {
    color: var(--warn-ink);
  }

  .error {
    color: var(--alert);
  }

  .hints {
    margin: var(--space-1) 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--hairline);
    border-radius: 8px;
    background: var(--surface);
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .hints-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .hints-title {
    font-size: var(--text-xs);
    font-weight: 650;
    color: var(--ink);
  }

  .hints-dismiss {
    font-size: var(--text-xs);
    color: var(--muted);
  }

  .hints-list {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
  }

  .hint-chip {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    padding: 2px var(--space-2);
    border: 1px solid var(--hairline);
    border-radius: 6px;
    background: var(--ground);
    color: var(--ink);
    font: inherit;
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .hint-chip:hover {
    background: var(--accent-soft);
    border-color: var(--accent);
  }

  .hint-chip kbd {
    font-family: var(--font-mono);
    font-weight: 650;
    color: var(--ink);
  }

  .hint-label {
    color: var(--secondary);
  }
</style>
