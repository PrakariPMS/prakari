import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import type { StaffTaskPayload } from './api/types.ts';
import {
  allowedActions,
  closedTasksCard,
  transition,
  type TasksCardEvent,
  type TasksCardPhase,
  type TasksCardState,
} from './tasksCardState.ts';

function sampleTask(overrides: Partial<StaffTaskPayload> = {}): StaffTaskPayload {
  return {
    id: 'task-1',
    practice_id: 'prac-1',
    office_id: 'off-1',
    patient_id: 'pat-1',
    patient_name: 'Elena Morrow',
    entity_kind: 'patient',
    entity_id: 'pat-1',
    title: 'Call Delta Dental',
    notes: null,
    priority: 'urgent',
    status: 'open',
    actionable: true,
    overdue: true,
    assigned_user_id: 'user-1',
    assigned_user_name: 'Front Desk',
    assigned_role_id: null,
    assigned_role_name: null,
    due_on: '2026-12-01',
    snoozed_until: null,
    created_by: 'user-1',
    created_by_name: 'Front Desk',
    created_at: '2026-12-01T14:00:00Z',
    completed_by: null,
    completed_by_name: null,
    completed_at: null,
    completion_note: null,
    allowed_actions: ['assign', 'snooze', 'complete', 'cancel'],
    ...overrides,
  };
}

function stateIn(phase: TasksCardPhase): TasksCardState {
  const tasks = [sampleTask({ id: 'task-1' }), sampleTask({ id: 'task-2', patient_id: null, entity_kind: 'none', entity_id: null })];
  return {
    phase,
    token: 5,
    tab: 'mine',
    tasks: phase === 'ready' || phase === 'posting' ? tasks : [],
    selectedId: phase === 'ready' || phase === 'posting' ? 'task-1' : null,
    error: phase === 'error' ? 'Network error' : null,
  };
}

describe('tasksCardState', () => {
  it('every tasks card phase and event pair follows the literal transition table', () => {
    const taskA = sampleTask({ id: 'task-1' });
    const taskB = sampleTask({ id: 'task-2' });
    const events: { name: string; event: TasksCardEvent }[] = [
      { name: 'open', event: { type: 'open', tab: 'overdue' } },
      { name: 'switch_tab', event: { type: 'switch_tab', tab: 'unassigned' } },
      { name: 'loaded', event: { type: 'loaded', token: 5, tasks: [taskA, taskB] } },
      { name: 'failed', event: { type: 'failed', token: 5, message: 'Server unavailable' } },
      { name: 'select', event: { type: 'select', taskId: 'task-2' } },
      { name: 'move', event: { type: 'move', delta: 1 } },
      { name: 'begin_action', event: { type: 'begin_action' } },
      { name: 'action_done', event: { type: 'action_done', token: 5, tasks: [taskB] } },
      { name: 'action_failed', event: { type: 'action_failed', token: 5, message: 'Refused' } },
      { name: 'close', event: { type: 'close' } },
    ];

    const expected: Record<TasksCardPhase, Record<string, TasksCardPhase>> = {
      closed: {
        open: 'loading',
        switch_tab: 'closed',
        loaded: 'closed',
        failed: 'closed',
        select: 'closed',
        move: 'closed',
        begin_action: 'closed',
        action_done: 'closed',
        action_failed: 'closed',
        close: 'closed',
      },
      loading: {
        open: 'loading',
        switch_tab: 'loading',
        loaded: 'ready',
        failed: 'error',
        select: 'loading',
        move: 'loading',
        begin_action: 'loading',
        action_done: 'loading',
        action_failed: 'loading',
        close: 'closed',
      },
      ready: {
        open: 'loading',
        switch_tab: 'loading',
        loaded: 'ready',
        failed: 'ready',
        select: 'ready',
        move: 'ready',
        begin_action: 'posting',
        action_done: 'ready',
        action_failed: 'ready',
        close: 'closed',
      },
      posting: {
        open: 'posting',
        switch_tab: 'posting',
        loaded: 'posting',
        failed: 'posting',
        select: 'posting',
        move: 'posting',
        begin_action: 'posting',
        action_done: 'ready',
        action_failed: 'ready',
        close: 'closed',
      },
      error: {
        open: 'loading',
        switch_tab: 'loading',
        loaded: 'error',
        failed: 'error',
        select: 'error',
        move: 'error',
        begin_action: 'error',
        action_done: 'error',
        action_failed: 'error',
        close: 'closed',
      },
    };

    const phases: TasksCardPhase[] = ['closed', 'loading', 'ready', 'posting', 'error'];
    for (const phase of phases) {
      for (const { name, event } of events) {
        const next = transition(stateIn(phase), event);
        assert.equal(next.phase, expected[phase][name], `${phase} + ${name}`);
      }
    }

    const stale = transition(stateIn('loading'), { type: 'loaded', token: 4, tasks: [taskA] });
    assert.equal(stale.phase, 'loading');
    assert.equal(stale.tasks.length, 0);

    const moved = transition(stateIn('ready'), { type: 'move', delta: 1 });
    assert.equal(moved.selectedId, 'task-2');

    const wrapped = transition(moved, { type: 'move', delta: 1 });
    assert.equal(wrapped.selectedId, 'task-1');

    assert.deepEqual(allowedActions(closedTasksCard()), []);
    assert.deepEqual(allowedActions(stateIn('loading')), ['switch_tab']);
    assert.deepEqual(allowedActions(stateIn('error')), ['switch_tab']);
    assert.deepEqual(allowedActions(stateIn('posting')), []);
    assert.deepEqual(allowedActions(stateIn('ready')), [
      'switch_tab',
      'create',
      'move',
      'open_patient',
      'assign',
      'snooze',
      'complete',
      'cancel',
    ]);
    assert.deepEqual(allowedActions(moved), [
      'switch_tab',
      'create',
      'move',
      'assign',
      'snooze',
      'complete',
      'cancel',
    ]);
  });
});
