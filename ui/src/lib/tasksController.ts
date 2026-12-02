import {
  ApiError,
  assignStaffTask,
  cancelStaffTask,
  completeStaffTask,
  createStaffTask,
  listOffices,
  listStaff,
  listTasks,
  readPatient,
  reopenStaffTask,
  searchPeople,
  snoozeStaffTask,
  type TaskListParams,
} from './api/api.ts';
import type { OfficePayload, StaffTaskDetailPayload, StaffTaskPayload } from './api/types.ts';
import { failureText } from './failureText.ts';
import { newIdempotencyKey } from './idempotency.ts';
import type { MenuSurface } from './menu/controller.ts';
import type { CurrentPatient } from './menu/model.ts';
import {
  TaskFlowStopped,
  runCancelTask,
  runCompleteTask,
  runNewTask,
  runReassignTask,
  runReopenTask,
  runSnoozeTask,
} from './menu/tasks.ts';
import type { TasksCardEvent, TasksCardState, TaskTab } from './tasksCardState.ts';
import { serverNow, shiftDate, todayIn } from './time.ts';

export type TasksControllerDeps = {
  getState: () => TasksCardState;
  step: (event: TasksCardEvent) => void;
  closeOtherCards: () => void;
  clearToast: () => void;
  showToast: (text: string) => void;
  getOfficeId: () => string | null;
  getKnownOffices: () => readonly OfficePayload[];
  setKnownOffices: (offices: OfficePayload[]) => void;
  getSessionUser: () => { id: string; name: string };
  getCurrentPatient: () => CurrentPatient | null;
  getOpenPatientId: () => string | null;
  closePatientCard: () => void;
  openPatientCard: () => Promise<void>;
  refreshOpenPatientCard: (patientId: string) => Promise<void>;
  adoptPatientRead: (read: Awaited<ReturnType<typeof readPatient>>) => void;
  writeRoute: () => void;
  menu: Pick<MenuSurface, 'select' | 'input' | 'wait'>;
  handle401: (error: ApiError) => void;
  reportFailure: (error: unknown) => void;
};

export function taskListParams(tab: TaskTab, targetOfficeId: string): TaskListParams {
  switch (tab) {
    case 'mine':
      return { office_id: targetOfficeId, mine: true };
    case 'unassigned':
      return { office_id: targetOfficeId, unassigned: true };
    case 'overdue':
      return { office_id: targetOfficeId, overdue_only: true };
    case 'all':
      return { office_id: targetOfficeId };
    case 'snoozed':
      return { office_id: targetOfficeId, status: 'snoozed' };
    case 'completed':
      return { office_id: targetOfficeId, status: 'completed' };
  }
}

export function createTasksController(deps: TasksControllerDeps) {
  async function resolveTaskOffice(): Promise<OfficePayload> {
    const known = deps.getKnownOffices();
    const offices = known.length > 0 ? known : await listOffices();
    if (known.length === 0) deps.setKnownOffices([...offices]);
    const officeId = deps.getOfficeId();
    const match = offices.find((office) => office.id === officeId) ?? offices[0];
    if (match === undefined) throw new TaskFlowStopped('No office is configured.');
    return match;
  }

  async function fetchTasksForTab(tab: TaskTab): Promise<StaffTaskPayload[]> {
    const office = await resolveTaskOffice();
    return listTasks(taskListParams(tab, office.id));
  }

  async function open(tab?: TaskTab): Promise<void> {
    deps.clearToast();
    deps.closeOtherCards();
    deps.step({ type: 'open', tab });
    const { token, tab: targetTab } = deps.getState();
    try {
      const tasks = await fetchTasksForTab(targetTab);
      deps.step({ type: 'loaded', token, tasks });
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        deps.handle401(error);
        return;
      }
      deps.step({ type: 'failed', token, message: failureText(error) });
    }
  }

  async function switchTab(tab: TaskTab): Promise<void> {
    const current = deps.getState();
    if (current.phase === 'closed' || current.phase === 'posting') return;
    deps.step({ type: 'switch_tab', tab });
    const { token } = deps.getState();
    try {
      const tasks = await fetchTasksForTab(tab);
      deps.step({ type: 'loaded', token, tasks });
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        deps.handle401(error);
        return;
      }
      deps.step({ type: 'failed', token, message: failureText(error) });
    }
  }

  async function openPatient(task: StaffTaskPayload): Promise<void> {
    if (task.patient_id === null) return;
    deps.clearToast();
    deps.step({ type: 'close' });
    try {
      const read = await readPatient(task.patient_id);
      deps.adoptPatientRead(read);
      deps.writeRoute();
      await deps.openPatientCard();
    } catch (error) {
      deps.reportFailure(error);
    }
  }

  async function runMutation<T>(mutate: () => Promise<T>): Promise<T> {
    const postingOpen = deps.getState().phase === 'ready';
    if (postingOpen) deps.step({ type: 'begin_action' });
    const token = deps.getState().token;
    try {
      const result = await mutate();
      const after = deps.getState();
      if (postingOpen && after.phase === 'posting' && after.token === token) {
        const refreshed = await fetchTasksForTab(after.tab);
        deps.step({ type: 'action_done', token, tasks: refreshed });
      }
      return result;
    } catch (error) {
      const after = deps.getState();
      if (postingOpen && after.phase === 'posting' && after.token === token) {
        deps.step({ type: 'action_failed', token, message: failureText(error) });
      }
      throw error;
    }
  }

  async function runFlow(
    work: () => Promise<{ detail: StaffTaskDetailPayload; toast: string }>,
  ): Promise<void> {
    deps.clearToast();
    const reopenPatientId = deps.getOpenPatientId();
    if (reopenPatientId !== null) deps.closePatientCard();
    try {
      const { detail, toast } = await work();
      deps.showToast(toast);
      if (reopenPatientId !== null && deps.getCurrentPatient()?.patientId === reopenPatientId) {
        await deps.openPatientCard();
      } else if (detail.task.patient_id !== null) {
        void deps.refreshOpenPatientCard(detail.task.patient_id);
      }
    } catch (error) {
      deps.reportFailure(error);
      if (reopenPatientId !== null && deps.getCurrentPatient()?.patientId === reopenPatientId) {
        void deps.openPatientCard();
      }
    }
  }

  function startNew(): Promise<void> {
    return runFlow(async () => {
      const office = await deps.menu.wait(resolveTaskOffice());
      const user = deps.getSessionUser();
      const detail = await runNewTask({
        officeId: office.id,
        currentUserId: user.id,
        currentUserName: user.name,
        currentPatient: deps.getCurrentPatient(),
        menu: deps.menu,
        staff: () => listStaff(),
        findPeople: (query, limit) => searchPeople(query, limit),
        create: (body) => runMutation(() => createStaffTask(body)),
        newKey: newIdempotencyKey,
      });
      return { detail, toast: `Created task: ${detail.task.title}.` };
    });
  }

  function startReassign(task: StaffTaskPayload): Promise<void> {
    return runFlow(async () => {
      const detail = await runReassignTask({
        task,
        menu: deps.menu,
        staff: () => listStaff(),
        assign: (taskId, body) => runMutation(() => assignStaffTask(taskId, body)),
        newKey: newIdempotencyKey,
      });
      const who = detail.task.assigned_user_name ?? detail.task.assigned_role_name ?? 'Unassigned';
      return { detail, toast: `Assigned "${detail.task.title}" to ${who}.` };
    });
  }

  function startSnooze(task: StaffTaskPayload): Promise<void> {
    return runFlow(async () => {
      const office = await deps.menu.wait(resolveTaskOffice());
      const defaultDate = shiftDate(todayIn(office.timezone, serverNow()), 1);
      const detail = await runSnoozeTask({
        task,
        defaultDate,
        menu: deps.menu,
        snooze: (taskId, body) => runMutation(() => snoozeStaffTask(taskId, body)),
        newKey: newIdempotencyKey,
      });
      return {
        detail,
        toast: `Snoozed "${detail.task.title}" until ${detail.task.snoozed_until ?? defaultDate}.`,
      };
    });
  }

  function startComplete(task: StaffTaskPayload): Promise<void> {
    return runFlow(async () => {
      const detail = await runCompleteTask({
        task,
        menu: deps.menu,
        complete: (taskId, body) => runMutation(() => completeStaffTask(taskId, body)),
        newKey: newIdempotencyKey,
      });
      return { detail, toast: `Completed "${detail.task.title}".` };
    });
  }

  function startReopen(task: StaffTaskPayload): Promise<void> {
    return runFlow(async () => {
      const detail = await runReopenTask({
        task,
        menu: deps.menu,
        reopen: (taskId, body) => runMutation(() => reopenStaffTask(taskId, body)),
        newKey: newIdempotencyKey,
      });
      return { detail, toast: `Reopened "${detail.task.title}".` };
    });
  }

  function startCancel(task: StaffTaskPayload): Promise<void> {
    return runFlow(async () => {
      const detail = await runCancelTask({
        task,
        menu: deps.menu,
        cancel: (taskId, body) => runMutation(() => cancelStaffTask(taskId, body)),
        newKey: newIdempotencyKey,
      });
      return { detail, toast: `Cancelled "${detail.task.title}".` };
    });
  }

  return {
    open,
    switchTab,
    openPatient,
    startNew,
    startReassign,
    startSnooze,
    startComplete,
    startReopen,
    startCancel,
  };
}
