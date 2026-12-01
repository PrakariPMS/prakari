import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { ApiError } from '../api/api.ts';
import type { PerioEntry } from './quickLine.ts';
import {
  PROBE_POST_TIMEOUT_MS,
  PROBE_TRANSITIONS,
  SEND_OR_DISCARD_FIRST,
  allowedActions,
  classifyProbeFailure,
  discardConfirmSentence,
  heldGuardSentence,
  idleProbeQueue,
  laterReadingsNote,
  pendingSites,
  probePostSignal,
  readingsInFlight,
  transition,
  unsavedLine,
  type ProbeEntry,
  type ProbeEvent,
  type ProbeQueue,
  type ProbeState,
} from './probeQueue.ts';

const first: ProbeEntry = { key: 'key-1', preview: 'one', commands: [] };
const second: ProbeEntry = { key: 'key-2', preview: 'two', commands: [] };
const third: ProbeEntry = { key: 'key-3', preview: 'three', commands: [] };

const STATES: ProbeState[] = ['idle', 'sending', 'held_no_answer', 'held_signed_out'];
const EVENT_TYPES = ['keyed', 'acknowledged', 'unacknowledged', 'signed_out', 'refused', 'retry', 'discard', 'chart_left'] as const;

function queueIn(state: ProbeState, entries: ProbeEntry[]): ProbeQueue {
  return { state, entries: state === 'idle' ? [] : entries };
}

function eventOf(type: (typeof EVENT_TYPES)[number]): ProbeEvent {
  return type === 'keyed' ? { type, entry: third } : { type };
}

describe('probe queue transitions', () => {
  it('a key on an idle queue starts sending that entry and asks for a post', () => {
    const step = transition(idleProbeQueue(), { type: 'keyed', entry: first });
    assert.deepEqual(step, { queue: { state: 'sending', entries: [first] }, send: true, blocked: false, dropped: 0 });
  });

  it('a key while sending is appended behind the entry in flight and asks for no second post', () => {
    const step = transition(queueIn('sending', [first]), { type: 'keyed', entry: second });
    assert.deepEqual(step, { queue: { state: 'sending', entries: [first, second] }, send: false, blocked: false, dropped: 0 });
  });

  it('an acknowledged post removes the head and posts the next entry while any are left', () => {
    const step = transition(queueIn('sending', [first, second]), { type: 'acknowledged' });
    assert.deepEqual(step, { queue: { state: 'sending', entries: [second] }, send: true, blocked: false, dropped: 0 });
  });

  it('an acknowledged post of the last entry goes idle with nothing to post', () => {
    const step = transition(queueIn('sending', [first]), { type: 'acknowledged' });
    assert.deepEqual(step, { queue: idleProbeQueue(), send: false, blocked: false, dropped: 0 });
  });

  it('an unacknowledged post holds every entry in order, the head included', () => {
    const step = transition(queueIn('sending', [first, second]), { type: 'unacknowledged' });
    assert.deepEqual(step, { queue: { state: 'held_no_answer', entries: [first, second] }, send: false, blocked: false, dropped: 0 });
  });

  it('a signed-out post holds every entry with the signed-out cause', () => {
    const step = transition(queueIn('sending', [first, second]), { type: 'signed_out' });
    assert.deepEqual(step, { queue: { state: 'held_signed_out', entries: [first, second] }, send: false, blocked: false, dropped: 0 });
  });

  it('a refusal drops the entry and every later one and counts only the later ones', () => {
    const step = transition(queueIn('sending', [first, second, third]), { type: 'refused' });
    assert.deepEqual(step, { queue: idleProbeQueue(), send: false, blocked: false, dropped: 2 });
    const alone = transition(queueIn('sending', [first]), { type: 'refused' });
    assert.equal(alone?.dropped, 0);
  });

  it('a key while held with no answer is appended and the head is posted again', () => {
    const step = transition(queueIn('held_no_answer', [first, second]), { type: 'keyed', entry: third });
    assert.deepEqual(step, { queue: { state: 'sending', entries: [first, second, third] }, send: true, blocked: false, dropped: 0 });
  });

  it('a retry while held with no answer sends the head again with the entries unchanged', () => {
    const step = transition(queueIn('held_no_answer', [first, second]), { type: 'retry' });
    assert.deepEqual(step, { queue: { state: 'sending', entries: [first, second] }, send: true, blocked: false, dropped: 0 });
  });

  it('a discard while held with no answer drops every entry', () => {
    const step = transition(queueIn('held_no_answer', [first, second]), { type: 'discard' });
    assert.deepEqual(step, { queue: idleProbeQueue(), send: false, blocked: false, dropped: 0 });
  });

  it('a key while held signed out is blocked and the queue is unchanged', () => {
    const held = queueIn('held_signed_out', [first, second]);
    const step = transition(held, { type: 'keyed', entry: third });
    assert.deepEqual(step, { queue: held, send: false, blocked: true, dropped: 0 });
  });

  it('a discard while held signed out drops every entry', () => {
    const step = transition(queueIn('held_signed_out', [first]), { type: 'discard' });
    assert.deepEqual(step, { queue: idleProbeQueue(), send: false, blocked: false, dropped: 0 });
  });

  it('leaving the chart drops every entry from every state', () => {
    for (const state of STATES) {
      const step = transition(queueIn(state, [first, second]), { type: 'chart_left' });
      assert.deepEqual(step, { queue: idleProbeQueue(), send: false, blocked: false, dropped: 0 }, state);
    }
  });

  it('the table allows exactly the listed pairs and every other pair has no transition', () => {
    const allowed: Record<ProbeState, string[]> = {
      idle: ['keyed', 'chart_left'],
      sending: ['keyed', 'acknowledged', 'unacknowledged', 'signed_out', 'refused', 'chart_left'],
      held_no_answer: ['keyed', 'retry', 'discard', 'chart_left'],
      held_signed_out: ['keyed', 'discard', 'chart_left'],
    };
    for (const state of STATES) {
      const accepted = EVENT_TYPES.filter((type) => transition(queueIn(state, [first]), eventOf(type)) !== null);
      assert.deepEqual(accepted, allowed[state], state);
      assert.deepEqual(Object.keys(PROBE_TRANSITIONS[state]), allowed[state], state);
    }
  });

  it('every accepted state and event pair leads to the literal target state', () => {
    const targets: Record<ProbeState, Partial<Record<(typeof EVENT_TYPES)[number], ProbeState>>> = {
      idle: { keyed: 'sending', chart_left: 'idle' },
      sending: { keyed: 'sending', acknowledged: 'sending', unacknowledged: 'held_no_answer', signed_out: 'held_signed_out', refused: 'idle', chart_left: 'idle' },
      held_no_answer: { keyed: 'sending', retry: 'sending', discard: 'idle', chart_left: 'idle' },
      held_signed_out: { keyed: 'held_signed_out', discard: 'idle', chart_left: 'idle' },
    };
    for (const state of STATES) {
      for (const type of EVENT_TYPES) {
        const step = transition(queueIn(state, [first, second]), eventOf(type));
        assert.equal(step === null ? undefined : step.queue.state, targets[state][type], `${state} ${type}`);
      }
    }
  });

  it('a pair outside the table gives null and no queue to adopt', () => {
    assert.equal(transition(idleProbeQueue(), { type: 'acknowledged' }), null);
    assert.equal(transition(queueIn('held_no_answer', [first]), { type: 'refused' }), null);
  });
});

describe('probe queue allowed actions', () => {
  it('held with no answer offers retry and discard, held signed out offers sign in, others none', () => {
    assert.deepEqual(allowedActions(queueIn('held_no_answer', [first])), ['retry', 'discard']);
    assert.deepEqual(allowedActions(queueIn('held_signed_out', [first])), ['sign_in']);
    assert.deepEqual(allowedActions(idleProbeQueue()), []);
    assert.deepEqual(allowedActions(queueIn('sending', [first])), []);
  });

  it('every allowed action is something the table accepts, and a state offers actions exactly where the table accepts retry or discard', () => {
    const asEvent = { retry: 'retry', discard: 'discard', sign_in: 'discard' } as const;
    for (const state of STATES) {
      const queue = queueIn(state, [first]);
      const offered = allowedActions(queue);
      for (const action of offered) assert.notEqual(transition(queue, { type: asEvent[action] }), null, `${state} ${action}`);
      const userEvents = (['retry', 'discard'] as const).filter((type) => transition(queue, { type }) !== null);
      assert.equal(offered.length > 0, userEvents.length > 0, state);
    }
  });
});

describe('probe queue guard sentences', () => {
  it('held with no answer tells the user to send or discard first', () => {
    assert.equal(SEND_OR_DISCARD_FIRST, 'Send or discard the unsaved readings first (Ctrl+Space r u).');
    assert.equal(heldGuardSentence(queueIn('held_no_answer', [first])), SEND_OR_DISCARD_FIRST);
  });

  it('held signed out gives the signed out sentence, since there is nothing to send or discard', () => {
    const queue = queueIn('held_signed_out', [first]);
    assert.equal(heldGuardSentence(queue), unsavedLine(queue));
  });

  it('idle and sending guard nothing', () => {
    assert.equal(heldGuardSentence(idleProbeQueue()), '');
    assert.equal(heldGuardSentence(queueIn('sending', [first, second])), '');
  });

  it('only a queue with a post in flight has readings in flight', () => {
    assert.equal(readingsInFlight(queueIn('sending', [first, second])), true);
    assert.equal(readingsInFlight(idleProbeQueue()), false);
    assert.equal(readingsInFlight(queueIn('held_no_answer', [first])), false);
    assert.equal(readingsInFlight(queueIn('held_signed_out', [first])), false);
  });

  it('the discard confirm names the count and the patient and says the first may already be saved', () => {
    assert.equal(
      discardConfirmSentence(3, 'Marisol Vega'),
      'Discard 3 unsaved readings for Marisol Vega? The first may already be saved; the chart is read again.',
    );
    assert.equal(
      discardConfirmSentence(1, 'Marisol Vega'),
      'Discard 1 unsaved reading for Marisol Vega? It may already be saved; the chart is read again.',
    );
  });

  it('the discard confirm leaves out the for part when the patient name has not loaded', () => {
    assert.equal(discardConfirmSentence(2, ''), 'Discard 2 unsaved readings? The first may already be saved; the chart is read again.');
  });
});

describe('probe failure classification', () => {
  it('a failed fetch is unacknowledged', () => {
    assert.equal(classifyProbeFailure(new TypeError('Failed to fetch')), 'unacknowledged');
  });

  it('a timed out post is unacknowledged', () => {
    const timeout = new DOMException('The operation timed out.', 'TimeoutError');
    assert.equal(classifyProbeFailure(timeout), 'unacknowledged');
  });

  it('a 500 is unacknowledged', () => {
    assert.equal(classifyProbeFailure(new ApiError(500, 'internal', { error: 'internal', message: null })), 'unacknowledged');
  });

  it('a 409 is a refusal', () => {
    const conflict = new ApiError(409, 'perio_exam_finished', { error: 'perio_exam_finished', message: 'This exam is finished. Revise it with a reason.' });
    assert.equal(classifyProbeFailure(conflict), 'refused');
  });

  it('a 401 is signed out', () => {
    assert.equal(classifyProbeFailure(new ApiError(401, 'unauthenticated', { error: 'unauthenticated', message: null })), 'signed_out');
  });

  it('an unreadable 2xx answer is unacknowledged and keeps every queued entry in held_no_answer', () => {
    const failure = classifyProbeFailure(new ApiError(200, 'request_failed'));
    assert.equal(failure, 'unacknowledged');
    assert.equal(classifyProbeFailure(new ApiError(204, 'request_failed')), 'unacknowledged');
    const step = transition(queueIn('sending', [first, second]), { type: failure });
    assert.deepEqual(step, {
      queue: { state: 'held_no_answer', entries: [first, second] },
      send: false,
      blocked: false,
      dropped: 0,
    });
  });

  it('a 4xx answer with an unreadable body keeps its existing classification', () => {
    assert.equal(classifyProbeFailure(new ApiError(400, 'request_failed')), 'refused');
    assert.equal(classifyProbeFailure(new ApiError(404, 'request_failed')), 'refused');
    assert.equal(classifyProbeFailure(new ApiError(401, 'request_failed')), 'signed_out');
  });
});

describe('probe post timeout', () => {
  it('asks for a signal that fires after ten seconds', () => {
    const asked: number[] = [];
    const signal = new AbortController().signal;
    const result = probePostSignal((ms) => {
      asked.push(ms);
      return signal;
    });
    assert.equal(PROBE_POST_TIMEOUT_MS, 10_000);
    assert.deepEqual(asked, [10_000]);
    assert.equal(result, signal);
  });
});

describe('unsaved line', () => {
  it('counts the unsent readings and says what keeps them or loses them', () => {
    assert.equal(
      unsavedLine(queueIn('held_no_answer', [first, second, third])),
      '3 readings not saved. Keep probing to send them again, or Ctrl+Space r u. Leaving this chart loses them.',
    );
    assert.equal(
      unsavedLine(queueIn('held_no_answer', [first])),
      '1 reading not saved. Keep probing to send it again, or Ctrl+Space r u. Leaving this chart loses it.',
    );
  });

  it('says signed out, that the readings stay on the grid, and names Ctrl+Space r u to sign in again', () => {
    assert.equal(
      unsavedLine(queueIn('held_signed_out', [first, second])),
      'Signed out. 2 readings are not saved and stay on the grid: note them, then Ctrl+Space r u to sign in again.',
    );
    assert.equal(
      unsavedLine(queueIn('held_signed_out', [first])),
      'Signed out. 1 reading is not saved and stays on the grid: note it, then Ctrl+Space r u to sign in again.',
    );
  });

  it('is empty while idle or sending', () => {
    assert.equal(unsavedLine(idleProbeQueue()), '');
    assert.equal(unsavedLine(queueIn('sending', [first])), '');
  });

  it('adds how many later readings a refusal dropped, and nothing when none were', () => {
    assert.equal(laterReadingsNote(2), ' 2 later readings were not sent.');
    assert.equal(laterReadingsNote(1), ' 1 later reading was not sent.');
    assert.equal(laterReadingsNote(0), '');
  });
});

function readingEntry(key: string, entry: Partial<PerioEntry> & Pick<PerioEntry, 'teeth' | 'sites'>): ProbeEntry {
  const full: PerioEntry = { depth_mm: null, bleeding: null, ...entry };
  return {
    key,
    preview: key,
    commands: [{ command: 'record_perio_readings', input: { chart_id: 'c', exam_on: '2026-11-15', entries: [full] } }],
  };
}

describe('pending sites', () => {
  const depth5 = readingEntry('d', { teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: 5 });
  const under = readingEntry('u', { teeth: { first: 4, last: 4 }, sites: ['MB'], under_threshold: true });
  const recession = readingEntry('r', { teeth: { first: 3, last: 3 }, sites: ['B'], recession_mm: 2 });
  const bleeding = readingEntry('b', { teeth: { first: 5, last: 5 }, sites: ['DL'], bleeding: true });
  const suppuration = readingEntry('s', { teeth: { first: 6, last: 6 }, sites: ['L'], suppuration: true });

  it('is empty when the queue is idle', () => {
    assert.deepEqual([...pendingSites(idleProbeQueue())], []);
  });

  it('marks every site the queue holds or is sending, in each non-idle state', () => {
    for (const state of ['sending', 'held_no_answer', 'held_signed_out'] as const) {
      assert.deepEqual([...pendingSites(queueIn(state, [depth5, bleeding])).keys()], ['3:B', '5:DL'], state);
    }
  });

  it('draws a pending depth and a pending under mark as the figure and the other kinds as an outline only', () => {
    const sites = pendingSites(queueIn('held_no_answer', [depth5, under, recession, bleeding, suppuration]));
    assert.deepEqual(sites.get('3:B'), { depthMm: 5, underThreshold: false });
    assert.deepEqual(sites.get('4:MB'), { depthMm: null, underThreshold: true });
    assert.deepEqual(sites.get('5:DL'), { depthMm: null, underThreshold: false });
    assert.deepEqual(sites.get('6:L'), { depthMm: null, underThreshold: false });
  });

  it('keeps the later reading for a site read twice, and a later recession does not remove an earlier depth', () => {
    const later = readingEntry('d2', { teeth: { first: 3, last: 3 }, sites: ['B'], depth_mm: 7 });
    assert.deepEqual(pendingSites(queueIn('sending', [depth5, later])).get('3:B'), { depthMm: 7, underThreshold: false });
    assert.deepEqual(pendingSites(queueIn('sending', [depth5, recession])).get('3:B'), { depthMm: 5, underThreshold: false });
    const underLater = readingEntry('u2', { teeth: { first: 3, last: 3 }, sites: ['B'], under_threshold: true });
    assert.deepEqual(pendingSites(queueIn('sending', [depth5, underLater])).get('3:B'), { depthMm: null, underThreshold: true });
  });

  it('expands a tooth range and several sites into one pending site each', () => {
    const wide = readingEntry('w', { teeth: { first: 3, last: 4 }, sites: ['B', 'L'], bleeding: true });
    assert.deepEqual([...pendingSites(queueIn('sending', [wide])).keys()].sort(), ['3:B', '3:L', '4:B', '4:L']);
  });

  it('leaves no site marked once the queue is emptied by an acknowledgement, a refusal, a discard or leaving the chart', () => {
    const held = queueIn('held_no_answer', [depth5]);
    for (const event of ['refused', 'discard', 'chart_left'] as const) {
      const step = transition(queueIn('sending', [depth5]), { type: event }) ?? transition(held, { type: event });
      assert.ok(step);
      assert.equal(pendingSites(step.queue).size, 0, event);
    }
    const acknowledged = transition(queueIn('sending', [depth5]), { type: 'acknowledged' });
    assert.equal(pendingSites(acknowledged!.queue).size, 0);
  });

  it('keeps the entries still waiting marked after the head is acknowledged', () => {
    const step = transition(queueIn('sending', [depth5, bleeding]), { type: 'acknowledged' });
    assert.deepEqual([...pendingSites(step!.queue).keys()], ['5:DL']);
  });

  it('ignores commands that are not perio readings', () => {
    const other: ProbeEntry = { key: 'o', preview: 'o', commands: [{ command: 'undo', undone_command_id: 'x', reason: 'r' }] };
    assert.equal(pendingSites(queueIn('sending', [other])).size, 0);
  });
});
