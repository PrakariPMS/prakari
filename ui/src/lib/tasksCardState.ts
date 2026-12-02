import type { StaffTaskPayload, TaskActionPayload } from './api/types.ts';

export type TaskTab = 'mine' | 'unassigned' | 'overdue' | 'all' | 'snoozed' | 'completed';

export type TasksCardPhase = 'closed' | 'loading' | 'ready' | 'posting' | 'error';

export type TasksCardState = {
  phase: TasksCardPhase;
  token: number;
  tab: TaskTab;
  tasks: readonly StaffTaskPayload[];
  selectedId: string | null;
  error: string | null;
};

export type TasksCardEvent =
  | { type: 'open'; tab?: TaskTab }
  | { type: 'switch_tab'; tab: TaskTab }
  | { type: 'loaded'; token: number; tasks: readonly StaffTaskPayload[] }
  | { type: 'failed'; token: number; message: string }
  | { type: 'select'; taskId: string }
  | { type: 'move'; delta: 1 | -1 }
  | { type: 'begin_action' }
  | { type: 'action_done'; token: number; tasks: readonly StaffTaskPayload[] }
  | { type: 'action_failed'; token: number; message: string }
  | { type: 'close' };

export type TasksCardUiAction =
  | 'switch_tab'
  | 'move'
  | 'create'
  | 'open_patient'
  | TaskActionPayload;

export const TASK_TABS: readonly { id: TaskTab; key: string; label: string }[] = [
  { id: 'mine', key: '1', label: 'My Tasks' },
  { id: 'unassigned', key: '2', label: 'Unassigned' },
  { id: 'overdue', key: '3', label: 'Overdue' },
  { id: 'all', key: '4', label: 'All Office Tasks' },
  { id: 'snoozed', key: '5', label: 'Snoozed' },
  { id: 'completed', key: '6', label: 'Completed' },
];

export function closedTasksCard(): TasksCardState {
  return {
    phase: 'closed',
    token: 0,
    tab: 'mine',
    tasks: [],
    selectedId: null,
    error: null,
  };
}

function retainSelection(
  tasks: readonly StaffTaskPayload[],
  previous: string | null,
): string | null {
  if (tasks.length === 0) return null;
  if (previous !== null && tasks.some((task) => task.id === previous)) return previous;
  return tasks[0].id;
}

export function selectedTaskOf(state: TasksCardState): StaffTaskPayload | null {
  if (state.selectedId === null) return null;
  return state.tasks.find((task) => task.id === state.selectedId) ?? null;
}

export function transition(state: TasksCardState, event: TasksCardEvent): TasksCardState {
  switch (event.type) {
    case 'close':
      if (state.phase === 'closed') return state;
      return {
        phase: 'closed',
        token: state.token + 1,
        tab: state.tab,
        tasks: [],
        selectedId: null,
        error: null,
      };
    case 'open':
      if (state.phase === 'posting') return state;
      return {
        phase: 'loading',
        token: state.token + 1,
        tab: event.tab ?? state.tab,
        tasks: state.tasks,
        selectedId: state.selectedId,
        error: null,
      };
    case 'switch_tab':
      if (state.phase === 'closed' || state.phase === 'posting') return state;
      return {
        phase: 'loading',
        token: state.token + 1,
        tab: event.tab,
        tasks: state.tasks,
        selectedId: state.selectedId,
        error: null,
      };
    case 'loaded':
      if (state.phase !== 'loading' || event.token !== state.token) return state;
      return {
        phase: 'ready',
        token: state.token,
        tab: state.tab,
        tasks: event.tasks,
        selectedId: retainSelection(event.tasks, state.selectedId),
        error: null,
      };
    case 'failed':
      if (state.phase !== 'loading' || event.token !== state.token) return state;
      return {
        phase: 'error',
        token: state.token,
        tab: state.tab,
        tasks: [],
        selectedId: null,
        error: event.message,
      };
    case 'select':
      if (state.phase !== 'ready') return state;
      if (!state.tasks.some((task) => task.id === event.taskId)) return state;
      return { ...state, selectedId: event.taskId };
    case 'move': {
      if (state.phase !== 'ready' || state.tasks.length === 0) return state;
      const index = state.tasks.findIndex((task) => task.id === state.selectedId);
      const current = index < 0 ? 0 : index;
      const next = (current + event.delta + state.tasks.length) % state.tasks.length;
      return { ...state, selectedId: state.tasks[next].id };
    }
    case 'begin_action':
      if (state.phase !== 'ready') return state;
      return { ...state, phase: 'posting', error: null };
    case 'action_done':
      if (state.phase !== 'posting' || event.token !== state.token) return state;
      return {
        phase: 'ready',
        token: state.token,
        tab: state.tab,
        tasks: event.tasks,
        selectedId: retainSelection(event.tasks, state.selectedId),
        error: null,
      };
    case 'action_failed':
      if (state.phase !== 'posting' || event.token !== state.token) return state;
      return {
        phase: 'ready',
        token: state.token,
        tab: state.tab,
        tasks: state.tasks,
        selectedId: state.selectedId,
        error: event.message,
      };
  }
}

export function allowedActions(state: TasksCardState): TasksCardUiAction[] {
  if (state.phase === 'closed' || state.phase === 'posting') return [];
  if (state.phase === 'loading' || state.phase === 'error') return ['switch_tab'];
  const actions: TasksCardUiAction[] = ['switch_tab', 'create'];
  if (state.tasks.length > 0) actions.push('move');
  const selected = selectedTaskOf(state);
  if (selected !== null) {
    if (selected.patient_id !== null) actions.push('open_patient');
    for (const action of selected.allowed_actions) actions.push(action);
  }
  return actions;
}
