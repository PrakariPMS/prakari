import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  focusProbe,
  jumpTarget,
  nextSite,
  previousSite,
  probeKey,
  probePath,
  probeStatus,
  skippedTeeth,
  type ProbeContext,
  type ProbeState,
} from './probePath.ts';

const NONE = new Set<number>();

function ctx(overrides: Partial<ProbeContext> = {}): ProbeContext {
  return { skipped: NONE, alternate: false, reversed: false, ...overrides };
}

function at(tooth: number, site: ProbeState['target']['site'], extra: Partial<ProbeState> = {}): ProbeState {
  return { target: { tooth, site }, step: 'depth', negative: false, last: null, ended: false, ...extra };
}

function label(site: { tooth: number; site: string } | null): string {
  return site === null ? 'end' : `${site.tooth}/${site.site}`;
}

function run(first: number, last: number): number[] {
  const out: number[] = [];
  const direction = first <= last ? 1 : -1;
  for (let tooth = first; tooth !== last + direction; tooth += direction) out.push(tooth, tooth, tooth);
  return out;
}

describe('the probing path', () => {
  it('visits upper buccal 1 to 16, upper lingual 16 to 1, lower lingual 17 to 32, lower buccal 32 to 17', () => {
    const path = probePath(NONE);
    assert.equal(path.length, 192);
    const teeth = (from: number, to: number) => path.slice(from, to).map((step) => step.tooth);
    assert.deepEqual(teeth(0, 48), run(1, 16));
    assert.deepEqual(teeth(48, 96), run(16, 1));
    assert.deepEqual(teeth(96, 144), run(17, 32));
    assert.deepEqual(teeth(144, 192), run(32, 17));
  });

  it('puts buccal sites on the buccal passes and lingual sites on the lingual passes', () => {
    const path = probePath(NONE);
    const bands = (from: number, to: number) => [...new Set(path.slice(from, to).map((step) => step.site.endsWith('B')))];
    assert.deepEqual(bands(0, 48), [true]);
    assert.deepEqual(bands(48, 96), [false]);
    assert.deepEqual(bands(96, 144), [false]);
    assert.deepEqual(bands(144, 192), [true]);
  });

  it('orders the sites of each tooth in travel order, distal first toward the midline and mesial first away from it', () => {
    const path = probePath(NONE).map(label);
    assert.deepEqual(path.slice(0, 9), ['1/DB', '1/B', '1/MB', '2/DB', '2/B', '2/MB', '3/DB', '3/B', '3/MB']);
    assert.deepEqual(path.slice(21, 27), ['8/DB', '8/B', '8/MB', '9/MB', '9/B', '9/DB']);
    assert.deepEqual(path.slice(45, 54), ['16/MB', '16/B', '16/DB', '16/DL', '16/L', '16/ML', '15/DL', '15/L', '15/ML']);
    assert.deepEqual(path.slice(69, 78), ['9/DL', '9/L', '9/ML', '8/ML', '8/L', '8/DL', '7/ML', '7/L', '7/DL']);
    assert.deepEqual(path.slice(93, 102), ['1/ML', '1/L', '1/DL', '17/DL', '17/L', '17/ML', '18/DL', '18/L', '18/ML']);
    assert.deepEqual(path.slice(117, 126), ['24/DL', '24/L', '24/ML', '25/ML', '25/L', '25/DL', '26/ML', '26/L', '26/DL']);
    assert.deepEqual(path.slice(141, 150), ['32/ML', '32/L', '32/DL', '32/DB', '32/B', '32/MB', '31/DB', '31/B', '31/MB']);
    assert.deepEqual(path.slice(165, 171), ['25/DB', '25/B', '25/MB', '24/MB', '24/B', '24/DB']);
    assert.deepEqual(path.slice(189), ['17/MB', '17/B', '17/DB']);
  });

  it('leaves skipped teeth out of the path', () => {
    const path = probePath(new Set([2, 5])).map((step) => step.tooth);
    assert.equal(path.includes(2), false);
    assert.equal(path.includes(5), false);
    assert.equal(path.length, 180);
  });
});

describe('what the path skips', () => {
  it('skips absent teeth and keeps implants when the skip option is off', () => {
    const skipped = skippedTeeth([2, 5], [4], false);
    assert.deepEqual([...skipped].sort((a, b) => a - b), [2, 5]);
    assert.equal(label(nextSite({ tooth: 3, site: 'MB' }, skipped, false)), '4/DB');
    assert.equal(label(nextSite({ tooth: 4, site: 'MB' }, skipped, false)), '6/DB');
  });

  it('skips implants as well as absent teeth when the skip option is on', () => {
    const skipped = skippedTeeth([2, 5], [4], true);
    assert.deepEqual([...skipped].sort((a, b) => a - b), [2, 4, 5]);
    assert.equal(label(nextSite({ tooth: 3, site: 'MB' }, skipped, false)), '6/DB');
  });

  it('steps off an ineligible target to the next eligible site in either direction', () => {
    const skipped = skippedTeeth([], [4], true);
    assert.equal(label(nextSite({ tooth: 4, site: 'B' }, skipped, false)), '5/DB');
    assert.equal(label(nextSite({ tooth: 4, site: 'B' }, skipped, true)), '3/MB');
  });
});

describe('moving along the path', () => {
  it('moves to the next site, and across a tooth boundary', () => {
    assert.equal(label(nextSite({ tooth: 3, site: 'DB' }, NONE, false)), '3/B');
    assert.equal(label(nextSite({ tooth: 3, site: 'MB' }, NONE, false)), '4/DB');
  });

  it('turns the corner between passes', () => {
    assert.equal(label(nextSite({ tooth: 16, site: 'DB' }, NONE, false)), '16/DL');
    assert.equal(label(nextSite({ tooth: 1, site: 'DL' }, NONE, false)), '17/DL');
    assert.equal(label(nextSite({ tooth: 32, site: 'DL' }, NONE, false)), '32/DB');
  });

  it('ends after the last site, forward and reversed', () => {
    assert.equal(nextSite({ tooth: 17, site: 'DB' }, NONE, false), null);
    assert.equal(nextSite({ tooth: 1, site: 'DB' }, NONE, true), null);
  });

  it('reverses within the same ordered path', () => {
    assert.equal(label(nextSite({ tooth: 3, site: 'DB' }, NONE, true)), '2/MB');
    assert.equal(label(nextSite({ tooth: 3, site: 'MB' }, NONE, true)), '3/B');
    assert.equal(label(previousSite({ tooth: 3, site: 'B' }, NONE, true)), '3/MB');
  });
});

describe('probe keys', () => {
  it('posts a depth at the focused site and advances to the next site', () => {
    const outcome = probeKey(at(3, 'MB'), '4', ctx());
    assert.deepEqual(outcome.post, { part: 'depth', tooth: 3, site: 'MB', mm: 4 });
    assert.deepEqual(outcome.state.target, { tooth: 4, site: 'DB' });
    assert.deepEqual(outcome.state.last, { tooth: 3, site: 'MB' });
  });

  it('posts a zero as a measured zero', () => {
    assert.deepEqual(probeKey(at(3, 'B'), '0', ctx()).post, { part: 'depth', tooth: 3, site: 'B', mm: 0 });
  });

  it('stores the depth at the focused site and moves backward along the path when reversed', () => {
    const outcome = probeKey(at(3, 'DB'), '4', ctx({ reversed: true }));
    assert.deepEqual(outcome.post, { part: 'depth', tooth: 3, site: 'DB', mm: 4 });
    assert.deepEqual(outcome.state.target, { tooth: 2, site: 'MB' });
  });

  it('marks a site under threshold and advances', () => {
    const outcome = probeKey(at(3, 'B'), 'u', ctx());
    assert.deepEqual(outcome.post, { part: 'under', tooth: 3, site: 'B' });
    assert.deepEqual(outcome.state.target, { tooth: 3, site: 'MB' });
  });

  it('skips a site without posting and without changing the last posted site', () => {
    const outcome = probeKey(at(3, 'B', { last: { tooth: 3, site: 'DB' } }), ' ', ctx());
    assert.equal(outcome.post, null);
    assert.deepEqual(outcome.state.target, { tooth: 3, site: 'MB' });
    assert.deepEqual(outcome.state.last, { tooth: 3, site: 'DB' });
  });

  it('steps back one site without posting', () => {
    const outcome = probeKey(at(4, 'DB'), 'Backspace', ctx());
    assert.equal(outcome.post, null);
    assert.deepEqual(outcome.state.target, { tooth: 3, site: 'MB' });
  });

  it('steps back against the travel direction when reversed', () => {
    const outcome = probeKey(at(4, 'DB'), 'Backspace', ctx({ reversed: true }));
    assert.deepEqual(outcome.state.target, { tooth: 4, site: 'B' });
  });

  it('flips the direction with r and keeps the target', () => {
    const outcome = probeKey(at(3, 'B'), 'r', ctx());
    assert.equal(outcome.reversed, true);
    assert.deepEqual(outcome.state.target, { tooth: 3, site: 'B' });
    assert.equal(probeKey(at(3, 'B'), 'r', ctx({ reversed: true })).reversed, false);
  });

  it('keeps the direction on every other key', () => {
    assert.equal(probeKey(at(3, 'B'), '4', ctx({ reversed: true })).reversed, true);
    assert.equal(probeKey(at(3, 'B'), '4', ctx()).reversed, false);
  });

  it('leaves the grid with Escape', () => {
    assert.equal(probeKey(at(3, 'B'), 'Escape', ctx()).leave, true);
    assert.equal(probeKey(at(3, 'B'), '4', ctx()).leave, false);
  });

  it('toggles bleeding and suppuration on the last posted site, not the focused one', () => {
    const state = at(3, 'B', { last: { tooth: 3, site: 'DB' } });
    assert.deepEqual(probeKey(state, 'b', ctx()).post, { part: 'bleeding', tooth: 3, site: 'DB' });
    assert.deepEqual(probeKey(state, 's', ctx()).post, { part: 'suppuration', tooth: 3, site: 'DB' });
    assert.deepEqual(probeKey(state, 'b', ctx()).state.target, { tooth: 3, site: 'B' });
  });

  it('posts nothing for a toggle before any site was posted', () => {
    const outcome = probeKey(at(3, 'B'), 'b', ctx());
    assert.equal(outcome.post, null);
    assert.equal(outcome.handled, true);
  });

  it('leaves keys it does not own to the screen', () => {
    for (const key of ['x', 'Enter', 'Delete', 'ArrowLeft', 'Tab', '-', 'p', 'h', '[', '.']) {
      const outcome = probeKey(at(3, 'B', { last: { tooth: 3, site: 'DB' } }), key, ctx());
      assert.equal(outcome.handled, false, key);
      assert.equal(outcome.post, null, key);
    }
  });

  it('claims every key it owns', () => {
    for (const key of ['0', '9', 'u', 'b', 's', ' ', 'Backspace', 'r', 'Escape']) {
      assert.equal(probeKey(at(3, 'B', { last: { tooth: 3, site: 'DB' } }), key, ctx()).handled, true, key);
    }
  });

  it('ends at the last site of the path and posts nothing more until the probe steps back or flips', () => {
    const outcome = probeKey(at(17, 'DB'), '5', ctx());
    assert.deepEqual(outcome.post, { part: 'depth', tooth: 17, site: 'DB', mm: 5 });
    assert.equal(outcome.state.ended, true);
    assert.deepEqual(outcome.state.target, { tooth: 17, site: 'DB' });
    const again = probeKey(outcome.state, '6', ctx());
    assert.equal(again.post, null);
    assert.equal(again.handled, true);
    const back = probeKey(outcome.state, 'Backspace', ctx());
    assert.equal(back.state.ended, false);
    assert.deepEqual(back.state.target, { tooth: 17, site: 'DB' });
    const flipped = probeKey(outcome.state, 'r', ctx());
    assert.equal(flipped.state.ended, false);
    assert.deepEqual(flipped.state.target, { tooth: 17, site: 'B' });
  });
});

describe('alternating depth and recession', () => {
  const alternate = ctx({ alternate: true });

  it('asks for recession at the same site after a depth, then moves on', () => {
    const depth = probeKey(at(3, 'MB'), '5', alternate);
    assert.deepEqual(depth.post, { part: 'depth', tooth: 3, site: 'MB', mm: 5 });
    assert.deepEqual(depth.state.target, { tooth: 3, site: 'MB' });
    assert.equal(depth.state.step, 'recession');
    const recession = probeKey(depth.state, '2', alternate);
    assert.deepEqual(recession.post, { part: 'recession', tooth: 3, site: 'MB', mm: 2 });
    assert.deepEqual(recession.state.target, { tooth: 4, site: 'DB' });
    assert.equal(recession.state.step, 'depth');
  });

  it('arms a negative recession with minus and posts it with the next digit', () => {
    const armed = probeKey(at(3, 'MB', { step: 'recession' }), '-', alternate);
    assert.equal(armed.post, null);
    assert.equal(armed.state.negative, true);
    const posted = probeKey(armed.state, '3', alternate);
    assert.deepEqual(posted.post, { part: 'recession', tooth: 3, site: 'MB', mm: -3 });
    assert.equal(posted.state.negative, false);
  });

  it('posts an armed zero as plain zero', () => {
    const armed = probeKey(at(3, 'MB', { step: 'recession' }), '-', alternate);
    const posted = probeKey(armed.state, '0', alternate);
    assert.deepEqual(posted.post, { part: 'recession', tooth: 3, site: 'MB', mm: 0 });
    assert.equal(Object.is(posted.post !== null && 'mm' in posted.post ? posted.post.mm : 1, 0), true);
  });

  it('skips the recession with space and moves on without posting', () => {
    const outcome = probeKey(at(3, 'MB', { step: 'recession' }), ' ', alternate);
    assert.equal(outcome.post, null);
    assert.deepEqual(outcome.state.target, { tooth: 4, site: 'DB' });
    assert.equal(outcome.state.step, 'depth');
  });

  it('asks for recession after under threshold too', () => {
    const outcome = probeKey(at(3, 'MB'), 'u', alternate);
    assert.deepEqual(outcome.post, { part: 'under', tooth: 3, site: 'MB' });
    assert.equal(outcome.state.step, 'recession');
  });

  it('does not take under as a recession, and leaves minus alone at the depth step', () => {
    const underAtRecession = probeKey(at(3, 'MB', { step: 'recession' }), 'u', alternate);
    assert.equal(underAtRecession.post, null);
    assert.equal(underAtRecession.state.step, 'recession');
    assert.equal(probeKey(at(3, 'MB'), '-', alternate).handled, false);
  });

  it('stays at depth when alternating is off', () => {
    assert.equal(probeKey(at(3, 'MB'), '5', ctx()).state.step, 'depth');
  });

  it('ends after the recession of the last site', () => {
    const outcome = probeKey(at(17, 'DB', { step: 'recession' }), '2', alternate);
    assert.deepEqual(outcome.post, { part: 'recession', tooth: 17, site: 'DB', mm: 2 });
    assert.equal(outcome.state.ended, true);
  });

  it('steps back to the depth of the previous site', () => {
    const outcome = probeKey(at(3, 'B', { step: 'recession', negative: true }), 'Backspace', alternate);
    assert.deepEqual(outcome.state.target, { tooth: 3, site: 'DB' });
    assert.equal(outcome.state.step, 'depth');
    assert.equal(outcome.state.negative, false);
  });
});

describe('focusing a site', () => {
  it('starts at depth on the focused site with nothing posted yet', () => {
    assert.deepEqual(focusProbe(null, { tooth: 6, site: 'DL' }), at(6, 'DL'));
  });

  it('keeps the step and last site when the focus lands on the current target', () => {
    const state = at(3, 'MB', { step: 'recession', negative: true, last: { tooth: 3, site: 'B' } });
    assert.deepEqual(focusProbe(state, { tooth: 3, site: 'MB' }), state);
  });

  it('restarts at depth when the focus lands on another site, keeping the last posted site', () => {
    const state = at(3, 'MB', { step: 'recession', negative: true, last: { tooth: 3, site: 'B' } });
    assert.deepEqual(focusProbe(state, { tooth: 6, site: 'DL' }), at(6, 'DL', { last: { tooth: 3, site: 'B' } }));
  });
});

describe('jumping to a named site', () => {
  it('targets the named tooth and site when that tooth takes readings', () => {
    assert.deepEqual(jumpTarget(6, 'DL', new Set([5])), { tooth: 6, site: 'DL' });
  });

  it('refuses a tooth that takes no readings', () => {
    assert.equal(jumpTarget(5, 'DL', new Set([5])), null);
  });
});

describe('probe status line', () => {
  it('reads tooth, site, step, direction and how to end', () => {
    assert.equal(probeStatus(at(3, 'MB'), false, ''), 'Probe · #3 MB · depth · → · Esc ends');
  });

  it('shows the reversed direction and the recession step', () => {
    assert.equal(probeStatus(at(14, 'DL', { step: 'recession' }), true, ''), 'Probe · #14 DL · recession · ← · Esc ends');
  });

  it('shows an armed negative recession', () => {
    assert.equal(
      probeStatus(at(14, 'DL', { step: 'recession', negative: true }), false, ''),
      'Probe · #14 DL · recession - · → · Esc ends',
    );
  });

  it('says the path has ended', () => {
    assert.equal(probeStatus(at(17, 'DB', { ended: true }), false, ''), 'Probe · #17 DB · end of path · → · Esc ends');
  });

  it('names why digits do nothing on an exam that takes no readings', () => {
    assert.equal(
      probeStatus(at(3, 'MB'), false, 'This exam is finished.'),
      'Probe · #3 MB · This exam is finished. · Esc ends',
    );
  });
});
