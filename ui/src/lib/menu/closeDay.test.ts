import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ClosureVisitPayload } from '../api/types.ts';
import {
  PROMPT_CLOSE_DAY,
  PROMPT_CLOSE_REASON,
  runCloseDay,
  type CloseDayFlow,
} from './closeDay.ts';
import { MenuCancel, type SelectOpts } from './controller.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import type { SelectOption } from './model.ts';

type Answer = { pick: string } | { cancel: true };

const CLOSED_DAY = '2026-12-11';

function visit(id: string, name: string, start: string, end: string, type: string | null): ClosureVisitPayload {
  return {
    appointment_id: id,
    patient_id: 'patient-' + id,
    patient_name: name,
    starts_local: CLOSED_DAY + 'T' + start + ':00',
    ends_local: CLOSED_DAY + 'T' + end + ':00',
    appointment_type: type,
  };
}

const VISITS = [
  visit('v1', 'Maya Chen', '09:00', '10:00', 'Prophy'),
  visit('v2', 'Sam Lee', '10:30', '11:15', null),
  visit('v3', 'Rosa Diaz', '14:00', '15:00', 'Crown prep'),
];

function harness(input: { answers: Answer[]; officePermissions?: readonly string[]; moveResults?: boolean[] }) {
  const answers = [...input.answers];
  const moveResults = [...(input.moveResults ?? [])];
  const order: string[] = [];
  const asked: Array<{ prompt: string; options: readonly SelectOption[]; note?: string; confirms: boolean }> = [];
  const flow: CloseDayFlow = {
    officeName: 'Riverbend',
    officePermissions: input.officePermissions ?? ['schedule.view', 'schedule.book', 'setup.office'],
    privacy: false,
    wait: (read) => read,
    askDate: async (prompt) => {
      order.push('date:' + prompt);
      return CLOSED_DAY;
    },
    menu: {
      select: async (options: readonly SelectOption[], opts?: SelectOpts) => {
        asked.push({ prompt: opts?.prompt ?? '', options, note: opts?.note, confirms: opts?.confirms === true });
        const next = answers.shift();
        if (next === undefined) throw new Error('unexpected prompt: ' + opts?.prompt);
        if ('cancel' in next) throw new MenuCancel();
        return next.pick;
      },
      input: async (prompt: string) => {
        order.push('input:' + prompt);
        return '  Staff training  ';
      },
    },
    preview: async (on) => {
      order.push('preview:' + on);
      return VISITS;
    },
    close: async (on, name) => {
      order.push('close:' + on + ':' + name);
    },
    move: async (found) => {
      order.push('move:' + found.appointment_id);
      return moveResults.shift() ?? true;
    },
    cancel: async (found) => {
      order.push('cancel:' + found.appointment_id);
      return true;
    },
  };
  return { flow, order, asked };
}

describe('runCloseDay', () => {
  it('previews the day, closes only after the confirm, then asks each visit in time order and counts moved, cancelled and left', async () => {
    const run = harness({ answers: [{ pick: 'close' }, { pick: 'move' }, { pick: 'cancel' }, { pick: 'leave' }] });
    const outcome = await runCloseDay(run.flow);
    assert.deepEqual(outcome, { on: CLOSED_DAY, name: 'Staff training', moved: 1, cancelled: 1, left: 1 });
    assert.deepEqual(run.order, [
      'date:' + PROMPT_CLOSE_DAY,
      'input:' + PROMPT_CLOSE_REASON,
      'preview:' + CLOSED_DAY,
      'close:' + CLOSED_DAY + ':Staff training',
      'move:v1',
      'cancel:v2',
    ]);
    assert.deepEqual(
      run.asked.map((step) => [step.prompt, step.confirms, step.note]),
      [
        [
          'Close Riverbend on Fri, Dec 11, 2026 for Staff training? 3 booked visits stay until you move or cancel each.',
          true,
          '9:00–10:00 AM Maya Chen; 10:30–11:15 AM Sam Lee; 2:00–3:00 PM Rosa Diaz',
        ],
        ['9:00–10:00 AM Maya Chen, Prophy (1 of 3)', false, undefined],
        ['10:30–11:15 AM Sam Lee (2 of 3)', false, undefined],
        ['2:00–3:00 PM Rosa Diaz, Crown prep (3 of 3)', false, undefined],
      ],
    );
    assert.deepEqual(
      run.asked[1].options.map((option) => [option.id, option.key, option.disabled]),
      [
        ['move', 'm', undefined],
        ['cancel', 'x', undefined],
        ['leave', 'l', undefined],
      ],
    );
  });

  it('counts a move the person abandoned as left and still asks the next visit', async () => {
    const run = harness({
      answers: [{ pick: 'close' }, { pick: 'move' }, { pick: 'move' }, { pick: 'leave' }],
      moveResults: [false, true],
    });
    const outcome = await runCloseDay(run.flow);
    assert.deepEqual(outcome, { on: CLOSED_DAY, name: 'Staff training', moved: 1, cancelled: 0, left: 2 });
    assert.deepEqual(run.order.slice(-2), ['move:v1', 'move:v2']);
  });

  it('leaves every visit not yet asked on the call list when Escape ends the walk, keeping what was already done', async () => {
    const run = harness({ answers: [{ pick: 'close' }, { pick: 'cancel' }, { cancel: true }] });
    const outcome = await runCloseDay(run.flow);
    assert.deepEqual(outcome, { on: CLOSED_DAY, name: 'Staff training', moved: 0, cancelled: 1, left: 2 });
    assert.equal(run.order.filter((step) => step.startsWith('close:')).length, 1);
  });

  it('asks nothing about the visits and leaves them all when schedule.book is not held at the office', async () => {
    const run = harness({ answers: [{ pick: 'close' }], officePermissions: ['schedule.view', 'setup.office'] });
    const outcome = await runCloseDay(run.flow);
    assert.deepEqual(outcome, { on: CLOSED_DAY, name: 'Staff training', moved: 0, cancelled: 0, left: 3 });
    assert.equal(run.asked.length, 1);
  });

  it('stops at the confirming step with nothing written', async () => {
    const guard = guardedMenu({}, { [PROMPT_CLOSE_REASON]: 'Staff training' });
    const writes: unknown[] = [];
    const flow: CloseDayFlow = {
      officeName: 'Riverbend',
      officePermissions: ['schedule.book'],
      privacy: false,
      askDate: guard.askDate,
      menu: guard.menu,
      wait: guard.menu.wait,
      preview: async () => VISITS,
      close: async (on, name) => {
        writes.push([on, name]);
      },
      move: async () => true,
      cancel: async () => true,
    };
    await assertStopsBeforeWrites(guard, () => runCloseDay(flow), () => writes, /^Close Riverbend on /);
  });
});
