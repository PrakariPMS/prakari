import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { CancelReasonPayload, FlowEventPayload } from '../api/types.ts';
import {
  CANCEL_REASON_OPTIONS,
  NEXT_OPENINGS_OPTIONS,
  NEXT_OPENINGS_REBOOK,
  NEXT_OPENINGS_SKIP,
  PROMPT_CANCEL_REASON,
  runCancelAppointment,
  type CancelAppointmentFlow,
} from './cancel.ts';
import { MenuCancel, type SelectOpts } from './controller.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import type { SelectOption } from './model.ts';

type AskedStep = {
  prompt: string;
  confirms: boolean;
  options: readonly SelectOption[];
};

type Answer = { pick: string } | { cancel: true };

function harness(input: {
  answers: Answer[];
  patientName?: string;
  visitTime?: string;
  appointmentTypeId?: string | null;
  officePermissions?: readonly string[];
  cancelError?: Error;
}) {
  const answers = [...input.answers];
  const asked: AskedStep[] = [];
  const order: string[] = [];
  const cancelledReasons: Array<CancelReasonPayload | null> = [];
  const onCancelledCalls: Array<{ eventId: string; reason: CancelReasonPayload | null }> = [];
  let rebookCalls = 0;

  const flow: CancelAppointmentFlow = {
    patientName: input.patientName ?? 'Odette Brandvold',
    visitTime: input.visitTime ?? '9:30–10:30 AM',
    appointmentTypeId: input.appointmentTypeId === undefined ? 'type-hygiene' : input.appointmentTypeId,
    officePermissions: input.officePermissions ?? ['schedule.view', 'schedule.book'],
    menu: {
      select: async (options: readonly SelectOption[], opts?: SelectOpts) => {
        const prompt = opts?.prompt ?? '';
        asked.push({ prompt, confirms: opts?.confirms === true, options });
        order.push(`ask:${prompt}`);
        const next = answers.shift();
        if (next === undefined) throw new Error(`unexpected prompt: ${prompt}`);
        if ('cancel' in next) throw new MenuCancel();
        return next.pick;
      },
    },
    cancel: async (reason): Promise<FlowEventPayload> => {
      order.push('cancel');
      cancelledReasons.push(reason);
      if (input.cancelError !== undefined) throw input.cancelError;
      return { event_id: '01CANCELLED000000000000001' };
    },
    onCancelled: async (result, reason) => {
      order.push('onCancelled');
      onCancelledCalls.push({ eventId: result.event_id, reason });
    },
    rebook: async () => {
      order.push('rebook');
      rebookCalls += 1;
    },
  };

  return { flow, asked, order, cancelledReasons, onCancelledCalls, rebookCalls: () => rebookCalls };
}

describe('runCancelAppointment', () => {
  it('asks reason, confirms with plain-English words for every reason, posts, notifies, and offers next openings', async () => {
    const cases: ReadonlyArray<{
      reason: CancelReasonPayload;
      words: string;
      patient: string;
      time: string;
    }> = [
      { reason: 'schedule_conflict', words: 'schedule conflict', patient: 'Odette Brandvold', time: '9:30–10:30 AM' },
      { reason: 'illness', words: 'illness', patient: 'Tobias Marchetti', time: '11:20 AM–12:00 PM' },
      { reason: 'cost', words: 'cost', patient: 'Perrin Kessler', time: '1:30–2:30 PM' },
      { reason: 'other', words: 'other', patient: 'Lowell Ahern', time: '11:40 PM–12:10 AM (+1 day)' },
    ];

    for (const entry of cases) {
      const h = harness({
        patientName: entry.patient,
        visitTime: entry.time,
        answers: [{ pick: entry.reason }, { pick: 'confirm' }, { pick: NEXT_OPENINGS_SKIP }],
      });
      const outcome = await runCancelAppointment(h.flow);
      assert.deepEqual(outcome, {
        eventId: '01CANCELLED000000000000001',
        reason: entry.reason,
        rebooked: false,
      });
      assert.equal(h.asked.length, 3);
      assert.equal(h.asked[0]?.prompt, PROMPT_CANCEL_REASON);
      assert.equal(h.asked[0]?.confirms, false);
      assert.deepEqual(h.asked[0]?.options, CANCEL_REASON_OPTIONS);
      assert.deepEqual(
        CANCEL_REASON_OPTIONS.map((option) => [option.key, option.id, option.label]),
        [
          ['s', 'schedule_conflict', 'Schedule conflict'],
          ['i', 'illness', 'Illness'],
          ['c', 'cost', 'Cost'],
          ['o', 'other', 'Other'],
          ['n', 'none', 'No reason'],
        ],
      );
      assert.equal(h.asked[1]?.prompt, `Cancel ${entry.patient} at ${entry.time} (${entry.words})?`);
      assert.equal(h.asked[1]?.confirms, true);
      assert.equal(h.asked[1]?.options[0]?.description, 'Moves to Unscheduled, history kept.');
      assert.equal(h.asked[2]?.prompt, `Next openings for ${entry.patient}`);
      assert.equal(h.asked[2]?.confirms, false);
      assert.deepEqual(h.asked[2]?.options, NEXT_OPENINGS_OPTIONS);
      assert.deepEqual(
        NEXT_OPENINGS_OPTIONS.map((option) => [option.key, option.id, option.label]),
        [
          ['r', NEXT_OPENINGS_REBOOK, 'Offer next openings'],
          ['n', NEXT_OPENINGS_SKIP, 'Not now'],
        ],
      );
      assert.deepEqual(h.cancelledReasons, [entry.reason]);
      assert.deepEqual(h.onCancelledCalls, [{ eventId: '01CANCELLED000000000000001', reason: entry.reason }]);
      assert.equal(h.rebookCalls(), 0);
    }
  });

  it('omits the parenthetical reason in the confirm and posts null when No reason is picked', async () => {
    const h = harness({
      patientName: 'Amara Castellanos',
      visitTime: '2:20–3:30 PM',
      answers: [{ pick: 'none' }, { pick: 'confirm' }, { pick: NEXT_OPENINGS_SKIP }],
    });
    const outcome = await runCancelAppointment(h.flow);
    assert.deepEqual(outcome, {
      eventId: '01CANCELLED000000000000001',
      reason: null,
      rebooked: false,
    });
    assert.equal(h.asked[1]?.prompt, 'Cancel Amara Castellanos at 2:20–3:30 PM?');
    assert.deepEqual(h.cancelledReasons, [null]);
    assert.deepEqual(h.onCancelledCalls, [{ eventId: '01CANCELLED000000000000001', reason: null }]);
    assert.equal(h.rebookCalls(), 0);
  });

  it('posts nothing when Escape cancels at the reason step', async () => {
    const h = harness({ answers: [{ cancel: true }] });
    const outcome = await runCancelAppointment(h.flow);
    assert.equal(outcome, null);
    assert.deepEqual(h.cancelledReasons, []);
    assert.deepEqual(h.onCancelledCalls, []);
    assert.equal(h.rebookCalls(), 0);
  });

  it('posts nothing when Escape cancels at the confirm step', async () => {
    const h = harness({ answers: [{ pick: 'schedule_conflict' }, { cancel: true }] });
    const outcome = await runCancelAppointment(h.flow);
    assert.equal(outcome, null);
    assert.deepEqual(h.cancelledReasons, []);
    assert.deepEqual(h.onCancelledCalls, []);
    assert.equal(h.rebookCalls(), 0);
  });

  it('keeps the cancellation intact when Escape dismisses Next openings', async () => {
    const h = harness({
      answers: [{ pick: 'illness' }, { pick: 'confirm' }, { cancel: true }],
    });
    const outcome = await runCancelAppointment(h.flow);
    assert.deepEqual(outcome, {
      eventId: '01CANCELLED000000000000001',
      reason: 'illness',
      rebooked: false,
    });
    assert.deepEqual(h.cancelledReasons, ['illness']);
    assert.deepEqual(h.onCancelledCalls, [{ eventId: '01CANCELLED000000000000001', reason: 'illness' }]);
    assert.equal(h.rebookCalls(), 0);
  });

  it('launches rebook immediately after onCancelled when Offer next openings is picked', async () => {
    const h = harness({
      patientName: 'Odette Brandvold',
      visitTime: '9:30–10:30 AM',
      answers: [{ pick: 'schedule_conflict' }, { pick: 'confirm' }, { pick: NEXT_OPENINGS_REBOOK }],
    });
    const outcome = await runCancelAppointment(h.flow);
    assert.deepEqual(outcome, {
      eventId: '01CANCELLED000000000000001',
      reason: 'schedule_conflict',
      rebooked: true,
    });
    assert.equal(h.rebookCalls(), 1);
    assert.deepEqual(h.order, [
      'ask:Cancel reason',
      'ask:Cancel Odette Brandvold at 9:30–10:30 AM (schedule conflict)?',
      'cancel',
      'onCancelled',
      'ask:Next openings for Odette Brandvold',
      'rebook',
    ]);
  });

  it('skips Next openings when the cancelled visit has no appointment type', async () => {
    const h = harness({
      appointmentTypeId: null,
      officePermissions: ['schedule.view', 'schedule.book'],
      answers: [{ pick: 'cost' }, { pick: 'confirm' }],
    });
    const outcome = await runCancelAppointment(h.flow);
    assert.deepEqual(outcome, {
      eventId: '01CANCELLED000000000000001',
      reason: 'cost',
      rebooked: false,
    });
    assert.equal(h.asked.length, 2);
    assert.equal(h.rebookCalls(), 0);
  });

  it('skips Next openings when the user does not hold schedule.book at the office', async () => {
    const h = harness({
      appointmentTypeId: 'type-hygiene',
      officePermissions: ['schedule.view'],
      answers: [{ pick: 'other' }, { pick: 'confirm' }],
    });
    const outcome = await runCancelAppointment(h.flow);
    assert.deepEqual(outcome, {
      eventId: '01CANCELLED000000000000001',
      reason: 'other',
      rebooked: false,
    });
    assert.equal(h.asked.length, 2);
    assert.equal(h.rebookCalls(), 0);
  });

  it('stops held keys at the cancel confirm before posting anything', async () => {
    const guard = guardedMenu();
    const posted: Array<CancelReasonPayload | null> = [];
    const flow: CancelAppointmentFlow = {
      patientName: 'Odette Brandvold',
      visitTime: '9:30–10:30 AM',
      appointmentTypeId: 'type-hygiene',
      officePermissions: ['schedule.book'],
      menu: guard.menu,
      cancel: async (reason) => {
        posted.push(reason);
        return { event_id: '01CANCELLED000000000000001' };
      },
      onCancelled: async () => undefined,
      rebook: async () => undefined,
    };
    await assertStopsBeforeWrites(
      guard,
      () => runCancelAppointment(flow),
      () => posted,
      'Cancel Odette Brandvold at 9:30–10:30 AM (schedule conflict)?',
    );
  });

  it('propagates a cancel failure without calling onCancelled or offering next openings', async () => {
    const failure = new Error('slot already cancelled');
    const h = harness({
      answers: [{ pick: 'schedule_conflict' }, { pick: 'confirm' }],
      cancelError: failure,
    });
    await assert.rejects(() => runCancelAppointment(h.flow), failure);
    assert.deepEqual(h.onCancelledCalls, []);
    assert.equal(h.asked.length, 2);
    assert.equal(h.rebookCalls(), 0);
  });
});
