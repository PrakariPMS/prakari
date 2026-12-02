import {
  ApiError,
  completeStaffTask,
  confirmAppointment,
  listOffices,
  readDailyExceptions,
  readExceptionThresholds,
  readPatient,
  saveExceptionThresholds,
} from './api/api.ts';
import type {
  DailyExceptionsFeedPayload,
  ExceptionActionPayload,
  ExceptionItemPayload,
  ExceptionKindPayload,
  ExceptionThresholdUpdateRequest,
  OfficePayload,
} from './api/types.ts';
import { failureText } from './failureText.ts';
import { newIdempotencyKey } from './idempotency.ts';
import type { ExceptionsCardEvent, ExceptionsCardState } from './exceptionsCardState.ts';
import { badgeCountsFromFeed, type ExceptionsBadgeCounts } from './menu/exceptions.ts';

export type ExceptionsControllerDeps = {
  getState: () => ExceptionsCardState;
  step: (event: ExceptionsCardEvent) => void;
  closeOtherCards: () => void;
  clearToast: () => void;
  showToast: (text: string) => void;
  getOfficeId: () => string | null;
  getKnownOffices: () => readonly OfficePayload[];
  setKnownOffices: (offices: OfficePayload[]) => void;
  canViewSchedule: () => boolean;
  onBadgeChange: (counts: ExceptionsBadgeCounts | null) => void;
  adoptPatientRead: (read: Awaited<ReturnType<typeof readPatient>>) => void;
  writeRoute: () => void;
  openPatientCard: () => Promise<void>;
  openClaims: () => Promise<void>;
  openLedger: () => Promise<void>;
  openChart: (chartId: string) => void;
  openTasksOverdue: () => Promise<void>;
  openIntegrations: () => Promise<void>;
  startVerifyCoverage: () => Promise<void>;
  bumpScheduleStamp: () => void;
  handle401: (error: ApiError) => void;
  reportFailure: (error: unknown) => void;
};

export function createExceptionsController(deps: ExceptionsControllerDeps) {
  async function resolveOfficeId(): Promise<string | undefined> {
    const current = deps.getOfficeId();
    if (current !== null) return current;
    const known = deps.getKnownOffices();
    const offices = known.length > 0 ? known : await listOffices();
    if (known.length === 0) deps.setKnownOffices([...offices]);
    return offices[0]?.id;
  }

  async function fetchFeed(): Promise<DailyExceptionsFeedPayload | null> {
    if (!deps.canViewSchedule()) return null;
    const officeId = await resolveOfficeId();
    const feed = await readDailyExceptions(officeId ? { office_id: officeId } : {});
    deps.onBadgeChange(badgeCountsFromFeed(feed));
    return feed;
  }

  async function loadCurrent(token: number): Promise<void> {
    try {
      const feed = await fetchFeed();
      const thresholds = feed !== null ? feed.thresholds : await readExceptionThresholds();
      deps.step({ type: 'loaded', token, feed, thresholds });
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        deps.handle401(error);
        return;
      }
      deps.step({ type: 'failed', token, message: failureText(error) });
    }
  }

  async function open(options?: {
    kindFilter?: ExceptionKindPayload | null;
    settingsOpen?: boolean;
  }): Promise<void> {
    deps.clearToast();
    deps.closeOtherCards();
    deps.step({
      type: 'open',
      kindFilter: options?.kindFilter ?? null,
      settingsOpen: options?.settingsOpen ?? false,
    });
    const { token } = deps.getState();
    await loadCurrent(token);
  }

  async function refresh(): Promise<void> {
    const current = deps.getState();
    if (current.phase === 'closed' || current.phase === 'posting') return;
    deps.step({ type: 'open', kindFilter: current.kindFilter, settingsOpen: current.settingsOpen });
    const { token } = deps.getState();
    await loadCurrent(token);
  }

  async function refreshBadge(): Promise<void> {
    if (!deps.canViewSchedule()) {
      deps.onBadgeChange(null);
      return;
    }
    try {
      await fetchFeed();
    } catch {
      deps.onBadgeChange(null);
    }
  }

  async function adoptPatient(patientId: string): Promise<void> {
    const read = await readPatient(patientId);
    deps.adoptPatientRead(read);
    deps.writeRoute();
  }

  async function runInlineMutation(
    work: () => Promise<string>,
    refreshSchedule = false,
  ): Promise<void> {
    if (deps.getState().phase !== 'ready') return;
    deps.clearToast();
    deps.step({ type: 'begin_action' });
    const { token } = deps.getState();
    try {
      const toast = await work();
      if (refreshSchedule) deps.bumpScheduleStamp();
      const feed = await fetchFeed();
      const thresholds = feed !== null ? feed.thresholds : await readExceptionThresholds();
      deps.step({ type: 'action_done', token, feed, thresholds });
      deps.showToast(toast);
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        deps.handle401(error);
        return;
      }
      deps.step({ type: 'action_failed', token, message: failureText(error) });
    }
  }

  async function takeAction(
    item: ExceptionItemPayload,
    chosen?: ExceptionActionPayload,
  ): Promise<void> {
    const action = chosen ?? item.allowed_actions[0];
    if (action === undefined) return;

    if (action === 'confirm_visit') {
      await runInlineMutation(async () => {
        await confirmAppointment(item.target_id);
        return 'Visit confirmed.';
      }, true);
      return;
    }

    if (action === 'complete_task') {
      await runInlineMutation(async () => {
        await completeStaffTask(item.target_id, {
          idempotency_key: newIdempotencyKey(),
          completion_note: null,
        });
        return 'Task completed.';
      });
      return;
    }

    deps.clearToast();
    deps.step({ type: 'close' });
    try {
      if (action === 'open_schedule') {
        return;
      }
      if (action === 'open_tasks') {
        await deps.openTasksOverdue();
        return;
      }
      if (action === 'open_integrations') {
        await deps.openIntegrations();
        return;
      }
      if (action === 'open_chart' || action === 'sign_note') {
        if (item.patient_id !== null) await adoptPatient(item.patient_id);
        if (item.chart_id !== null) deps.openChart(item.chart_id);
        return;
      }
      if (item.patient_id !== null) {
        await adoptPatient(item.patient_id);
        if (action === 'open_claims') {
          await deps.openClaims();
        } else if (action === 'open_ledger') {
          await deps.openLedger();
        } else if (action === 'verify_coverage') {
          await deps.startVerifyCoverage();
        } else {
          await deps.openPatientCard();
        }
      }
    } catch (error) {
      deps.reportFailure(error);
    }
  }

  async function saveThresholds(
    updates: ExceptionThresholdUpdateRequest[],
  ): Promise<void> {
    if (deps.getState().phase !== 'ready') return;
    deps.clearToast();
    deps.step({ type: 'begin_action' });
    const { token } = deps.getState();
    try {
      const saved = await saveExceptionThresholds({
        idempotency_key: newIdempotencyKey(),
        thresholds: updates,
      });
      const feed = await fetchFeed();
      deps.step({
        type: 'action_done',
        token,
        feed,
        thresholds: feed !== null ? feed.thresholds : saved,
      });
      deps.showToast('Exception thresholds updated.');
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        deps.handle401(error);
        return;
      }
      deps.step({ type: 'action_failed', token, message: failureText(error) });
    }
  }

  return {
    open,
    openThresholds: () => open({ settingsOpen: true }),
    refresh,
    refreshBadge,
    takeAction,
    saveThresholds,
  };
}
