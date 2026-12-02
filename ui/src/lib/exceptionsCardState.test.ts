import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
  DailyExceptionsFeedPayload,
  ExceptionItemPayload,
  ExceptionThresholdPayload,
} from './api/types.ts';
import {
  allowedActions,
  closedExceptionsCard,
  itemKeyOf,
  selectedItemOf,
  transition,
  visibleItemsOf,
  type ExceptionsCardEvent,
  type ExceptionsCardPhase,
  type ExceptionsCardState,
} from './exceptionsCardState.ts';

const THRESHOLD: ExceptionThresholdPayload = {
  kind: 'unconfirmed_visits',
  direction: 'lookahead',
  fyi_threshold: 3,
  important_threshold: 2,
  urgent_threshold: 1,
};

function makeItem(overrides: Partial<ExceptionItemPayload> = {}): ExceptionItemPayload {
  return {
    kind: 'unconfirmed_visits',
    severity: 'urgent',
    summary: 'Doe, Jane: unconfirmed visit',
    target_kind: 'appointment',
    target_id: 'appt-1',
    office_id: 'office-1',
    patient_id: 'pat-1',
    patient_name: 'Doe, Jane',
    chart_id: 'chart-1',
    age_days: 1,
    count: 1,
    allowed_actions: ['confirm_visit', 'open_patient'],
    ...overrides,
  };
}

const ITEM_A = makeItem({ kind: 'unconfirmed_visits', target_id: 'appt-1', severity: 'urgent' });
const ITEM_B = makeItem({
  kind: 'overdue_staff_tasks',
  target_kind: 'staff_task',
  target_id: 'task-1',
  severity: 'important',
  allowed_actions: ['complete_task', 'open_tasks'],
});

const FEED: DailyExceptionsFeedPayload = {
  thresholds: [THRESHOLD],
  urgent_count: 1,
  important_count: 1,
  fyi_count: 0,
  items: [ITEM_A, ITEM_B],
};

function stateFor(phase: ExceptionsCardPhase): ExceptionsCardState {
  const base = closedExceptionsCard();
  if (phase === 'closed') return base;
  if (phase === 'loading') {
    return {
      ...base,
      phase: 'loading',
      token: 1,
      thresholds: [THRESHOLD],
    };
  }
  if (phase === 'ready') {
    return {
      ...base,
      phase: 'ready',
      token: 1,
      feed: FEED,
      thresholds: [THRESHOLD],
      selectedKey: itemKeyOf(ITEM_A),
    };
  }
  if (phase === 'posting') {
    return {
      ...base,
      phase: 'posting',
      token: 1,
      feed: FEED,
      thresholds: [THRESHOLD],
      selectedKey: itemKeyOf(ITEM_A),
    };
  }
  return {
    ...base,
    phase: 'error',
    token: 1,
    thresholds: [THRESHOLD],
    error: 'Load failed',
  };
}

describe('exceptions card state machine', () => {
  it('every exceptions card phase and event pair follows the literal transition table', () => {
    const events: Record<string, ExceptionsCardEvent> = {
      open: { type: 'open' },
      loaded_current: { type: 'loaded', token: 1, feed: FEED, thresholds: [THRESHOLD] },
      loaded_stale: { type: 'loaded', token: 99, feed: FEED, thresholds: [THRESHOLD] },
      failed_current: { type: 'failed', token: 1, message: 'boom' },
      failed_stale: { type: 'failed', token: 99, message: 'boom' },
      set_filter: { type: 'set_filter', kindFilter: 'overdue_staff_tasks' },
      toggle_settings: { type: 'toggle_settings' },
      select: { type: 'select', itemKey: itemKeyOf(ITEM_B) },
      move: { type: 'move', delta: 1 },
      begin_action: { type: 'begin_action' },
      action_done_current: { type: 'action_done', token: 1, feed: FEED, thresholds: [THRESHOLD] },
      action_done_stale: { type: 'action_done', token: 99, feed: FEED, thresholds: [THRESHOLD] },
      action_failed_current: { type: 'action_failed', token: 1, message: 'refused' },
      action_failed_stale: { type: 'action_failed', token: 99, message: 'refused' },
      close: { type: 'close' },
    };

    const expected: Record<ExceptionsCardPhase, Record<string, ExceptionsCardPhase>> = {
      closed: {
        open: 'loading',
        loaded_current: 'closed',
        loaded_stale: 'closed',
        failed_current: 'closed',
        failed_stale: 'closed',
        set_filter: 'closed',
        toggle_settings: 'closed',
        select: 'closed',
        move: 'closed',
        begin_action: 'closed',
        action_done_current: 'closed',
        action_done_stale: 'closed',
        action_failed_current: 'closed',
        action_failed_stale: 'closed',
        close: 'closed',
      },
      loading: {
        open: 'loading',
        loaded_current: 'ready',
        loaded_stale: 'loading',
        failed_current: 'error',
        failed_stale: 'loading',
        set_filter: 'loading',
        toggle_settings: 'loading',
        select: 'loading',
        move: 'loading',
        begin_action: 'loading',
        action_done_current: 'loading',
        action_done_stale: 'loading',
        action_failed_current: 'loading',
        action_failed_stale: 'loading',
        close: 'closed',
      },
      ready: {
        open: 'loading',
        loaded_current: 'ready',
        loaded_stale: 'ready',
        failed_current: 'ready',
        failed_stale: 'ready',
        set_filter: 'ready',
        toggle_settings: 'ready',
        select: 'ready',
        move: 'ready',
        begin_action: 'posting',
        action_done_current: 'ready',
        action_done_stale: 'ready',
        action_failed_current: 'ready',
        action_failed_stale: 'ready',
        close: 'closed',
      },
      posting: {
        open: 'posting',
        loaded_current: 'posting',
        loaded_stale: 'posting',
        failed_current: 'posting',
        failed_stale: 'posting',
        set_filter: 'posting',
        toggle_settings: 'posting',
        select: 'posting',
        move: 'posting',
        begin_action: 'posting',
        action_done_current: 'ready',
        action_done_stale: 'posting',
        action_failed_current: 'ready',
        action_failed_stale: 'posting',
        close: 'closed',
      },
      error: {
        open: 'loading',
        loaded_current: 'error',
        loaded_stale: 'error',
        failed_current: 'error',
        failed_stale: 'error',
        set_filter: 'error',
        toggle_settings: 'error',
        select: 'error',
        move: 'error',
        begin_action: 'error',
        action_done_current: 'error',
        action_done_stale: 'error',
        action_failed_current: 'error',
        action_failed_stale: 'error',
        close: 'closed',
      },
    };

    const phases: ExceptionsCardPhase[] = ['closed', 'loading', 'ready', 'posting', 'error'];
    for (const phase of phases) {
      for (const [eventName, event] of Object.entries(events)) {
        const before = stateFor(phase);
        const after = transition(before, event);
        assert.equal(after.phase, expected[phase][eventName], `${phase} + ${eventName}`);
      }
    }

    const ready = stateFor('ready');
    assert.deepEqual(allowedActions(closedExceptionsCard()), []);
    assert.deepEqual(allowedActions(stateFor('loading')), []);
    assert.deepEqual(allowedActions(stateFor('posting')), []);
    assert.deepEqual(allowedActions(stateFor('error')), ['refresh']);
    assert.deepEqual(allowedActions(ready), ['filter', 'toggle_settings', 'refresh', 'move', 'take_action']);

    const filtered = transition(ready, { type: 'set_filter', kindFilter: 'overdue_staff_tasks' });
    assert.equal(visibleItemsOf(filtered).length, 1);
    assert.equal(selectedItemOf(filtered)?.target_id, 'task-1');

    const withSettings = transition(ready, { type: 'toggle_settings' });
    assert.equal(withSettings.settingsOpen, true);
    assert.ok(allowedActions(withSettings).includes('save_thresholds'));

    const moved = transition(ready, { type: 'move', delta: 1 });
    assert.equal(selectedItemOf(moved)?.target_id, 'task-1');
  });
});
