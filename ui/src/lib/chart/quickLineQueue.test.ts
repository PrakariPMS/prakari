import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  QUEUED_SUBMIT_PREVIEW,
  beginInflight,
  cancelPending,
  idleLineQueue,
  queueEnter,
  refuseInflight,
  releaseQueued,
} from './quickLineQueue.ts';

describe('quick line enter queue', () => {
  it('queues one enter pressed while a submit is in flight and ignores the next', () => {
    const inflight = beginInflight('m 28');
    const once = queueEnter(inflight, 'm 27');
    assert.equal(once.inflight, 'm 28');
    assert.equal(once.pending, 'm 27');
    const twice = queueEnter(once, '  m 26  ');
    assert.equal(twice, once);
    assert.equal(twice.pending, 'm 27');
  });

  it('does not queue a blank enter or an enter when nothing is in flight', () => {
    const inflight = beginInflight('m 28');
    assert.equal(queueEnter(inflight, '   ').pending, null);
    const idle = queueEnter(idleLineQueue(), 'm 28');
    assert.deepEqual(idle, idleLineQueue());
  });

  it('a refused first entry cancels the queued one and keeps its text', () => {
    const queued = queueEnter(beginInflight('m 27 26'), 'm 28');
    const refused = refuseInflight(queued);
    assert.equal(refused.text, 'm 27 26');
    assert.deepEqual(refused.queue, idleLineQueue());
  });

  it('posts a queued line only after revalidation passes', () => {
    const queued = queueEnter(beginInflight('1-8 b 2'), '1-8 l 2');
    const posted = releaseQueued(queued, true);
    assert.equal(posted.action, 'post');
    if (posted.action !== 'post') return;
    assert.equal(posted.line, '1-8 l 2');
    assert.deepEqual(posted.queue, idleLineQueue());
  });

  it('keeps a queued line that fails revalidation and does not post it', () => {
    const queued = queueEnter(beginInflight('m 28'), '1 b 2');
    const kept = releaseQueued(queued, false);
    assert.equal(kept.action, 'keep');
    if (kept.action !== 'keep') return;
    assert.equal(kept.line, '1 b 2');
    assert.deepEqual(kept.queue, idleLineQueue());
  });

  it('releases an inflight submit with nothing queued as idle', () => {
    assert.deepEqual(releaseQueued(beginInflight('m 28'), true), {
      action: 'idle',
      queue: idleLineQueue(),
    });
  });

  it('drops a queued enter without dropping the inflight line', () => {
    const queued = queueEnter(beginInflight('m 28'), 'm 27');
    const cancelled = cancelPending(queued);
    assert.equal(cancelled.inflight, 'm 28');
    assert.equal(cancelled.pending, null);
  });

  it('names the queued submit Waiting…', () => {
    assert.equal(QUEUED_SUBMIT_PREVIEW, 'Waiting…');
  });
});
