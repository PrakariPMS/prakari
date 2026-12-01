export type LineQueue = {
  inflight: string | null;
  pending: string | null;
};

export type QueuedRelease =
  | { action: 'idle'; queue: LineQueue }
  | { action: 'post'; queue: LineQueue; line: string }
  | { action: 'keep'; queue: LineQueue; line: string };

export const QUEUED_SUBMIT_PREVIEW = 'Waiting…';

export function idleLineQueue(): LineQueue {
  return { inflight: null, pending: null };
}

export function beginInflight(line: string): LineQueue {
  return { inflight: line, pending: null };
}

export function queueEnter(queue: LineQueue, line: string): LineQueue {
  if (queue.inflight === null || queue.pending !== null) return queue;
  const trimmed = line.trim();
  if (trimmed === '') return queue;
  return { inflight: queue.inflight, pending: trimmed };
}

export function cancelPending(queue: LineQueue): LineQueue {
  if (queue.pending === null) return queue;
  return { inflight: queue.inflight, pending: null };
}

export function refuseInflight(queue: LineQueue): { queue: LineQueue; text: string } {
  return { queue: idleLineQueue(), text: queue.inflight ?? '' };
}

export function releaseQueued(queue: LineQueue, revalidated: boolean): QueuedRelease {
  const line = queue.pending;
  if (line === null) return { action: 'idle', queue: idleLineQueue() };
  if (!revalidated) return { action: 'keep', queue: idleLineQueue(), line };
  return { action: 'post', queue: idleLineQueue(), line };
}
