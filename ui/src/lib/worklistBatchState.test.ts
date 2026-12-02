import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
  WorklistBatchPreviewPayload,
  WorklistBatchResultPayload,
} from './api/types.ts';
import {
  allowedActions,
  closedBatchDrawer,
  transition,
  type BatchDrawerEvent,
  type BatchDrawerPhase,
  type BatchDrawerState,
} from './worklistBatchState.ts';

const OK_PREVIEW: WorklistBatchPreviewPayload = {
  source_title: 'Unconfirmed visits',
  action_kind: 'record_outreach',
  preview_hash: 'hash-1',
  max_batch_size: 50,
  exceeds_cap: false,
  total_matched: 3,
  eligible_count: 2,
  skipped_outreach_stop: 1,
  skipped_consent: 0,
  skipped_missing_contact: 0,
  skipped_other: 0,
  eligible: [],
  skipped: [],
};

const CAPPED_PREVIEW: WorklistBatchPreviewPayload = {
  ...OK_PREVIEW,
  max_batch_size: 1,
  exceeds_cap: true,
};

const RESULT: WorklistBatchResultPayload = {
  batch_run_id: 'run-1',
  action_kind: 'record_outreach',
  preview_hash: 'hash-1',
  succeeded: 2,
  skipped_consent: 0,
  skipped_outreach_stop: 1,
  skipped_missing_contact: 0,
  skipped_other: 0,
  failed: 0,
  created_ids: ['c-1', 'c-2'],
  skipped: [],
};

function stateFor(phase: BatchDrawerPhase): BatchDrawerState {
  const base = closedBatchDrawer();
  if (phase === 'closed') return base;
  if (phase === 'configuring') return { ...base, phase: 'configuring', token: 1 };
  if (phase === 'previewing') return { ...base, phase: 'previewing', token: 1 };
  if (phase === 'preview_ready') {
    return { ...base, phase: 'preview_ready', token: 1, preview: OK_PREVIEW };
  }
  if (phase === 'executing') {
    return { ...base, phase: 'executing', token: 1, preview: OK_PREVIEW };
  }
  if (phase === 'done') {
    return { ...base, phase: 'done', token: 1, preview: OK_PREVIEW, result: RESULT };
  }
  return { ...base, phase: 'error', token: 1, error: 'failed' };
}

describe('worklist batch drawer state machine', () => {
  it('every batch drawer phase and event pair follows the literal transition table', () => {
    const events: Record<string, BatchDrawerEvent> = {
      open: { type: 'open' },
      begin_preview: { type: 'begin_preview' },
      preview_loaded_current: { type: 'preview_loaded', token: 1, preview: OK_PREVIEW },
      preview_loaded_stale: { type: 'preview_loaded', token: 99, preview: OK_PREVIEW },
      preview_failed_current: { type: 'preview_failed', token: 1, message: 'boom' },
      preview_failed_stale: { type: 'preview_failed', token: 99, message: 'boom' },
      edit_config: { type: 'edit_config' },
      begin_execute: { type: 'begin_execute' },
      execute_done_current: { type: 'execute_done', token: 1, result: RESULT },
      execute_done_stale: { type: 'execute_done', token: 99, result: RESULT },
      execute_failed_current: { type: 'execute_failed', token: 1, message: 'mismatch' },
      execute_failed_stale: { type: 'execute_failed', token: 99, message: 'mismatch' },
      close: { type: 'close' },
    };

    const expected: Record<BatchDrawerPhase, Record<string, BatchDrawerPhase>> = {
      closed: {
        open: 'configuring',
        begin_preview: 'closed',
        preview_loaded_current: 'closed',
        preview_loaded_stale: 'closed',
        preview_failed_current: 'closed',
        preview_failed_stale: 'closed',
        edit_config: 'closed',
        begin_execute: 'closed',
        execute_done_current: 'closed',
        execute_done_stale: 'closed',
        execute_failed_current: 'closed',
        execute_failed_stale: 'closed',
        close: 'closed',
      },
      configuring: {
        open: 'configuring',
        begin_preview: 'previewing',
        preview_loaded_current: 'configuring',
        preview_loaded_stale: 'configuring',
        preview_failed_current: 'configuring',
        preview_failed_stale: 'configuring',
        edit_config: 'configuring',
        begin_execute: 'configuring',
        execute_done_current: 'configuring',
        execute_done_stale: 'configuring',
        execute_failed_current: 'configuring',
        execute_failed_stale: 'configuring',
        close: 'closed',
      },
      previewing: {
        open: 'previewing',
        begin_preview: 'previewing',
        preview_loaded_current: 'preview_ready',
        preview_loaded_stale: 'previewing',
        preview_failed_current: 'error',
        preview_failed_stale: 'previewing',
        edit_config: 'previewing',
        begin_execute: 'previewing',
        execute_done_current: 'previewing',
        execute_done_stale: 'previewing',
        execute_failed_current: 'previewing',
        execute_failed_stale: 'previewing',
        close: 'closed',
      },
      preview_ready: {
        open: 'configuring',
        begin_preview: 'previewing',
        preview_loaded_current: 'preview_ready',
        preview_loaded_stale: 'preview_ready',
        preview_failed_current: 'preview_ready',
        preview_failed_stale: 'preview_ready',
        edit_config: 'configuring',
        begin_execute: 'executing',
        execute_done_current: 'preview_ready',
        execute_done_stale: 'preview_ready',
        execute_failed_current: 'preview_ready',
        execute_failed_stale: 'preview_ready',
        close: 'closed',
      },
      executing: {
        open: 'executing',
        begin_preview: 'executing',
        preview_loaded_current: 'executing',
        preview_loaded_stale: 'executing',
        preview_failed_current: 'executing',
        preview_failed_stale: 'executing',
        edit_config: 'executing',
        begin_execute: 'executing',
        execute_done_current: 'done',
        execute_done_stale: 'executing',
        execute_failed_current: 'preview_ready',
        execute_failed_stale: 'executing',
        close: 'closed',
      },
      done: {
        open: 'configuring',
        begin_preview: 'done',
        preview_loaded_current: 'done',
        preview_loaded_stale: 'done',
        preview_failed_current: 'done',
        preview_failed_stale: 'done',
        edit_config: 'configuring',
        begin_execute: 'done',
        execute_done_current: 'done',
        execute_done_stale: 'done',
        execute_failed_current: 'done',
        execute_failed_stale: 'done',
        close: 'closed',
      },
      error: {
        open: 'configuring',
        begin_preview: 'previewing',
        preview_loaded_current: 'error',
        preview_loaded_stale: 'error',
        preview_failed_current: 'error',
        preview_failed_stale: 'error',
        edit_config: 'configuring',
        begin_execute: 'error',
        execute_done_current: 'error',
        execute_done_stale: 'error',
        execute_failed_current: 'error',
        execute_failed_stale: 'error',
        close: 'closed',
      },
    };

    const phases: BatchDrawerPhase[] = [
      'closed',
      'configuring',
      'previewing',
      'preview_ready',
      'executing',
      'done',
      'error',
    ];
    for (const phase of phases) {
      for (const [eventName, event] of Object.entries(events)) {
        const after = transition(stateFor(phase), event);
        assert.equal(after.phase, expected[phase][eventName], `${phase} + ${eventName}`);
      }
    }

    assert.deepEqual(allowedActions(stateFor('closed')), []);
    assert.deepEqual(allowedActions(stateFor('configuring')), ['preview', 'close']);
    assert.deepEqual(allowedActions(stateFor('preview_ready')), ['edit', 'preview', 'close', 'execute']);

    const capped: BatchDrawerState = {
      phase: 'preview_ready',
      token: 1,
      preview: CAPPED_PREVIEW,
      result: null,
      error: null,
    };
    assert.ok(!allowedActions(capped).includes('execute'));
    assert.equal(transition(capped, { type: 'begin_execute' }).phase, 'preview_ready');
  });
});
