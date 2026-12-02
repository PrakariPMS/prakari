import type {
  WorklistBatchPreviewPayload,
  WorklistBatchResultPayload,
} from './api/types.ts';

export type BatchDrawerPhase =
  | 'closed'
  | 'configuring'
  | 'previewing'
  | 'preview_ready'
  | 'executing'
  | 'done'
  | 'error';

export type BatchDrawerState = {
  phase: BatchDrawerPhase;
  token: number;
  preview: WorklistBatchPreviewPayload | null;
  result: WorklistBatchResultPayload | null;
  error: string | null;
};

export type BatchDrawerEvent =
  | { type: 'open' }
  | { type: 'begin_preview' }
  | { type: 'preview_loaded'; token: number; preview: WorklistBatchPreviewPayload }
  | { type: 'preview_failed'; token: number; message: string }
  | { type: 'edit_config' }
  | { type: 'begin_execute' }
  | { type: 'execute_done'; token: number; result: WorklistBatchResultPayload }
  | { type: 'execute_failed'; token: number; message: string }
  | { type: 'close' };

export type BatchDrawerAction = 'preview' | 'edit' | 'execute' | 'close';

export function closedBatchDrawer(): BatchDrawerState {
  return {
    phase: 'closed',
    token: 0,
    preview: null,
    result: null,
    error: null,
  };
}

export function transition(state: BatchDrawerState, event: BatchDrawerEvent): BatchDrawerState {
  switch (event.type) {
    case 'close':
      if (state.phase === 'closed') return state;
      return {
        phase: 'closed',
        token: state.token + 1,
        preview: null,
        result: null,
        error: null,
      };
    case 'open':
      if (state.phase === 'executing' || state.phase === 'previewing') return state;
      return {
        phase: 'configuring',
        token: state.token + 1,
        preview: null,
        result: null,
        error: null,
      };
    case 'begin_preview':
      if (state.phase !== 'configuring' && state.phase !== 'error' && state.phase !== 'preview_ready') {
        return state;
      }
      return {
        phase: 'previewing',
        token: state.token + 1,
        preview: null,
        result: null,
        error: null,
      };
    case 'preview_loaded':
      if (state.phase !== 'previewing' || event.token !== state.token) return state;
      return {
        phase: 'preview_ready',
        token: state.token,
        preview: event.preview,
        result: null,
        error: null,
      };
    case 'preview_failed':
      if (state.phase !== 'previewing' || event.token !== state.token) return state;
      return {
        phase: 'error',
        token: state.token,
        preview: null,
        result: null,
        error: event.message,
      };
    case 'edit_config':
      if (state.phase !== 'preview_ready' && state.phase !== 'error' && state.phase !== 'done') {
        return state;
      }
      return {
        phase: 'configuring',
        token: state.token + 1,
        preview: null,
        result: null,
        error: null,
      };
    case 'begin_execute':
      if (
        state.phase !== 'preview_ready' ||
        state.preview === null ||
        state.preview.exceeds_cap ||
        state.preview.eligible_count === 0
      ) {
        return state;
      }
      return {
        ...state,
        phase: 'executing',
        token: state.token + 1,
        error: null,
      };
    case 'execute_done':
      if (state.phase !== 'executing' || event.token !== state.token) return state;
      return {
        phase: 'done',
        token: state.token,
        preview: state.preview,
        result: event.result,
        error: null,
      };
    case 'execute_failed':
      if (state.phase !== 'executing' || event.token !== state.token) return state;
      return {
        phase: 'preview_ready',
        token: state.token,
        preview: state.preview,
        result: null,
        error: event.message,
      };
  }
}

export function allowedActions(state: BatchDrawerState): BatchDrawerAction[] {
  switch (state.phase) {
    case 'closed':
      return [];
    case 'configuring':
      return ['preview', 'close'];
    case 'previewing':
    case 'executing':
      return ['close'];
    case 'error':
      return ['preview', 'edit', 'close'];
    case 'done':
      return ['edit', 'close'];
    case 'preview_ready': {
      const actions: BatchDrawerAction[] = ['edit', 'preview', 'close'];
      if (
        state.preview !== null &&
        !state.preview.exceeds_cap &&
        state.preview.eligible_count > 0
      ) {
        actions.push('execute');
      }
      return actions;
    }
  }
}
