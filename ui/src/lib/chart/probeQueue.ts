import { ApiError, isUnreadableAnswer } from '../api/api.ts';
import type { PendingSite } from './perioGrid';
import type { CoreCommand } from './quickLine';

export const PROBE_POST_TIMEOUT_MS = 10_000;

export type ProbeEntry = {
  key: string;
  preview: string;
  commands: CoreCommand[];
};

export type ProbeState = 'idle' | 'sending' | 'held_no_answer' | 'held_signed_out';

export type ProbeQueue = {
  state: ProbeState;
  entries: ProbeEntry[];
};

export type ProbeEvent =
  | { type: 'keyed'; entry: ProbeEntry }
  | { type: 'acknowledged' }
  | { type: 'unacknowledged' }
  | { type: 'signed_out' }
  | { type: 'refused' }
  | { type: 'retry' }
  | { type: 'discard' }
  | { type: 'chart_left' };

export type ProbeEventType = ProbeEvent['type'];

export type ProbeStep = {
  queue: ProbeQueue;
  send: boolean;
  blocked: boolean;
  dropped: number;
};

export type ProbeAction = 'retry' | 'discard' | 'sign_in';

export type ProbeFailure = 'unacknowledged' | 'signed_out' | 'refused';

type Target = ProbeState | 'blocked';

export const PROBE_TRANSITIONS: Record<ProbeState, Partial<Record<ProbeEventType, Target>>> = {
  idle: { keyed: 'sending', chart_left: 'idle' },
  sending: {
    keyed: 'sending',
    acknowledged: 'sending',
    unacknowledged: 'held_no_answer',
    signed_out: 'held_signed_out',
    refused: 'idle',
    chart_left: 'idle',
  },
  held_no_answer: { keyed: 'sending', retry: 'sending', discard: 'idle', chart_left: 'idle' },
  held_signed_out: { keyed: 'blocked', discard: 'idle', chart_left: 'idle' },
};

const ACTIONS: Record<ProbeState, ProbeAction[]> = {
  idle: [],
  sending: [],
  held_no_answer: ['retry', 'discard'],
  held_signed_out: ['sign_in'],
};

export function idleProbeQueue(): ProbeQueue {
  return { state: 'idle', entries: [] };
}

function entriesAfter(queue: ProbeQueue, event: ProbeEvent): ProbeEntry[] {
  if (event.type === 'keyed') return [...queue.entries, event.entry];
  if (event.type === 'acknowledged') return queue.entries.slice(1);
  if (event.type === 'refused' || event.type === 'discard' || event.type === 'chart_left') return [];
  return queue.entries;
}

export function transition(queue: ProbeQueue, event: ProbeEvent): ProbeStep | null {
  const target = PROBE_TRANSITIONS[queue.state][event.type];
  if (target === undefined) return null;
  if (target === 'blocked') return { queue, send: false, blocked: true, dropped: 0 };
  const entries = entriesAfter(queue, event);
  const state = target === 'sending' && entries.length === 0 ? 'idle' : target;
  const send = state === 'sending' && !(queue.state === 'sending' && event.type === 'keyed');
  const dropped = event.type === 'refused' ? queue.entries.length - 1 : 0;
  return { queue: { state, entries }, send, blocked: false, dropped };
}

export function allowedActions(queue: ProbeQueue): ProbeAction[] {
  return ACTIONS[queue.state];
}

export function classifyProbeFailure(error: unknown): ProbeFailure {
  if (!(error instanceof ApiError)) return 'unacknowledged';
  if (isUnreadableAnswer(error)) return 'unacknowledged';
  if (error.status === 401) return 'signed_out';
  return error.status >= 500 ? 'unacknowledged' : 'refused';
}

export function probePostSignal(timeout: (ms: number) => AbortSignal = AbortSignal.timeout): AbortSignal {
  return timeout(PROBE_POST_TIMEOUT_MS);
}

function readings(count: number): string {
  return count === 1 ? '1 reading' : `${count} readings`;
}

export function unsavedLine(queue: ProbeQueue): string {
  const count = queue.entries.length;
  if (queue.state === 'held_no_answer') {
    const them = count === 1 ? 'it' : 'them';
    return `${readings(count)} not saved. Keep probing to send ${them} again, or Ctrl+Space r u. Leaving this chart loses ${them}.`;
  }
  if (queue.state === 'held_signed_out') {
    const stay = count === 1 ? 'is not saved and stays' : 'are not saved and stay';
    const them = count === 1 ? 'it' : 'them';
    return `Signed out. ${readings(count)} ${stay} on the grid: note ${them}, then Ctrl+Space r u to sign in again.`;
  }
  return '';
}

export const SEND_OR_DISCARD_FIRST = 'Send or discard the unsaved readings first (Ctrl+Space r u).';

export function heldGuardSentence(queue: ProbeQueue): string {
  if (allowedActions(queue).length === 0) return '';
  return queue.state === 'held_signed_out' ? unsavedLine(queue) : SEND_OR_DISCARD_FIRST;
}

export function readingsInFlight(queue: ProbeQueue): boolean {
  return queue.state === 'sending';
}

export function discardConfirmSentence(count: number, patient: string): string {
  const which = count === 1 ? 'It' : 'The first';
  const whose = patient === '' ? '' : ` for ${patient}`;
  return `Discard ${count === 1 ? '1 unsaved reading' : `${count} unsaved readings`}${whose}? ${which} may already be saved; the chart is read again.`;
}

export function laterReadingsNote(count: number): string {
  if (count === 0) return '';
  return count === 1 ? ' 1 later reading was not sent.' : ` ${count} later readings were not sent.`;
}

export function pendingSites(queue: ProbeQueue): ReadonlyMap<string, PendingSite> {
  const sites = new Map<string, PendingSite>();
  for (const entry of queue.entries) {
    for (const command of entry.commands) {
      if (command.command !== 'record_perio_readings') continue;
      for (const reading of command.input.entries) {
        for (let tooth = reading.teeth.first; tooth <= reading.teeth.last; tooth += 1) {
          for (const site of reading.sites) {
            const key = `${tooth}:${site}`;
            const before = sites.get(key) ?? { depthMm: null, underThreshold: false };
            const figure = reading.depth_mm !== null || reading.under_threshold === true;
            sites.set(key, figure ? { depthMm: reading.depth_mm, underThreshold: reading.under_threshold === true } : before);
          }
        }
      }
    }
  }
  return sites;
}
