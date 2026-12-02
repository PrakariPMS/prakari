import type {
  DailyExceptionsFeedPayload,
  ExceptionItemPayload,
  ExceptionKindPayload,
  ExceptionThresholdPayload,
} from './api/types.ts';

export type ExceptionsCardPhase = 'closed' | 'loading' | 'ready' | 'posting' | 'error';

export type ExceptionsCardState = {
  phase: ExceptionsCardPhase;
  token: number;
  kindFilter: ExceptionKindPayload | null;
  settingsOpen: boolean;
  feed: DailyExceptionsFeedPayload | null;
  thresholds: readonly ExceptionThresholdPayload[];
  selectedKey: string | null;
  error: string | null;
};

export type ExceptionsCardEvent =
  | { type: 'open'; kindFilter?: ExceptionKindPayload | null; settingsOpen?: boolean }
  | { type: 'loaded'; token: number; feed: DailyExceptionsFeedPayload | null; thresholds: readonly ExceptionThresholdPayload[] }
  | { type: 'failed'; token: number; message: string }
  | { type: 'set_filter'; kindFilter: ExceptionKindPayload | null }
  | { type: 'toggle_settings' }
  | { type: 'select'; itemKey: string }
  | { type: 'move'; delta: 1 | -1 }
  | { type: 'begin_action' }
  | { type: 'action_done'; token: number; feed: DailyExceptionsFeedPayload | null; thresholds: readonly ExceptionThresholdPayload[] }
  | { type: 'action_failed'; token: number; message: string }
  | { type: 'close' };

export type ExceptionsCardUiAction =
  | 'filter'
  | 'move'
  | 'take_action'
  | 'toggle_settings'
  | 'save_thresholds'
  | 'refresh';

export function itemKeyOf(item: Pick<ExceptionItemPayload, 'kind' | 'target_id'>): string {
  return `${item.kind}:${item.target_id}`;
}

export function closedExceptionsCard(): ExceptionsCardState {
  return {
    phase: 'closed',
    token: 0,
    kindFilter: null,
    settingsOpen: false,
    feed: null,
    thresholds: [],
    selectedKey: null,
    error: null,
  };
}

export function visibleItemsOf(state: ExceptionsCardState): readonly ExceptionItemPayload[] {
  const items = state.feed?.items ?? [];
  if (state.kindFilter === null) return items;
  return items.filter((item) => item.kind === state.kindFilter);
}

function retainSelection(
  items: readonly ExceptionItemPayload[],
  previous: string | null,
): string | null {
  if (items.length === 0) return null;
  if (previous !== null && items.some((item) => itemKeyOf(item) === previous)) return previous;
  return itemKeyOf(items[0]);
}

export function selectedItemOf(state: ExceptionsCardState): ExceptionItemPayload | null {
  if (state.selectedKey === null) return null;
  return visibleItemsOf(state).find((item) => itemKeyOf(item) === state.selectedKey) ?? null;
}

export function transition(
  state: ExceptionsCardState,
  event: ExceptionsCardEvent,
): ExceptionsCardState {
  switch (event.type) {
    case 'close':
      if (state.phase === 'closed') return state;
      return {
        phase: 'closed',
        token: state.token + 1,
        kindFilter: null,
        settingsOpen: false,
        feed: null,
        thresholds: [],
        selectedKey: null,
        error: null,
      };
    case 'open':
      if (state.phase === 'posting') return state;
      return {
        phase: 'loading',
        token: state.token + 1,
        kindFilter: event.kindFilter === undefined ? state.kindFilter : event.kindFilter,
        settingsOpen: event.settingsOpen === undefined ? state.settingsOpen : event.settingsOpen,
        feed: state.feed,
        thresholds: state.thresholds,
        selectedKey: state.selectedKey,
        error: null,
      };
    case 'loaded': {
      if (state.phase !== 'loading' || event.token !== state.token) return state;
      const next: ExceptionsCardState = {
        phase: 'ready',
        token: state.token,
        kindFilter: state.kindFilter,
        settingsOpen: state.settingsOpen,
        feed: event.feed,
        thresholds: event.thresholds,
        selectedKey: state.selectedKey,
        error: null,
      };
      return {
        ...next,
        selectedKey: retainSelection(visibleItemsOf(next), state.selectedKey),
      };
    }
    case 'failed':
      if (state.phase !== 'loading' || event.token !== state.token) return state;
      return {
        phase: 'error',
        token: state.token,
        kindFilter: state.kindFilter,
        settingsOpen: state.settingsOpen,
        feed: null,
        thresholds: state.thresholds,
        selectedKey: null,
        error: event.message,
      };
    case 'set_filter': {
      if (state.phase !== 'ready') return state;
      const next: ExceptionsCardState = {
        ...state,
        kindFilter: event.kindFilter,
      };
      return {
        ...next,
        selectedKey: retainSelection(visibleItemsOf(next), state.selectedKey),
      };
    }
    case 'toggle_settings':
      if (state.phase !== 'ready') return state;
      return {
        ...state,
        settingsOpen: !state.settingsOpen,
        error: null,
      };
    case 'select': {
      if (state.phase !== 'ready') return state;
      if (!visibleItemsOf(state).some((item) => itemKeyOf(item) === event.itemKey)) return state;
      return { ...state, selectedKey: event.itemKey };
    }
    case 'move': {
      if (state.phase !== 'ready') return state;
      const items = visibleItemsOf(state);
      if (items.length === 0) return state;
      const index = items.findIndex((item) => itemKeyOf(item) === state.selectedKey);
      const current = index < 0 ? 0 : index;
      const next = (current + event.delta + items.length) % items.length;
      return { ...state, selectedKey: itemKeyOf(items[next]) };
    }
    case 'begin_action':
      if (state.phase !== 'ready') return state;
      return { ...state, phase: 'posting', error: null };
    case 'action_done': {
      if (state.phase !== 'posting' || event.token !== state.token) return state;
      const next: ExceptionsCardState = {
        phase: 'ready',
        token: state.token,
        kindFilter: state.kindFilter,
        settingsOpen: state.settingsOpen,
        feed: event.feed,
        thresholds: event.thresholds,
        selectedKey: state.selectedKey,
        error: null,
      };
      return {
        ...next,
        selectedKey: retainSelection(visibleItemsOf(next), state.selectedKey),
      };
    }
    case 'action_failed':
      if (state.phase !== 'posting' || event.token !== state.token) return state;
      return {
        phase: 'ready',
        token: state.token,
        kindFilter: state.kindFilter,
        settingsOpen: state.settingsOpen,
        feed: state.feed,
        thresholds: state.thresholds,
        selectedKey: state.selectedKey,
        error: event.message,
      };
  }
}

export function allowedActions(state: ExceptionsCardState): ExceptionsCardUiAction[] {
  if (state.phase === 'closed' || state.phase === 'posting') return [];
  if (state.phase === 'loading') return [];
  if (state.phase === 'error') return ['refresh'];
  const actions: ExceptionsCardUiAction[] = ['filter', 'toggle_settings', 'refresh'];
  if (state.settingsOpen) actions.push('save_thresholds');
  const visible = visibleItemsOf(state);
  if (visible.length > 0) actions.push('move');
  const selected = selectedItemOf(state);
  if (selected !== null && selected.allowed_actions.length > 0) {
    actions.push('take_action');
  }
  return actions;
}
