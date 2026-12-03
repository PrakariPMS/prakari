import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { DEFAULT_PROBE_PREFS, parseProbePrefs, scriptFromPrefs } from './perioPrefs.ts';
import {
  nextSite,
  probeCueText,
  probeDepth,
  probeKey,
  probePath,
  resumeSite,
  toggleProbeStep,
  upcomingSite,
  type ProbePass,
  type ProbeState,
} from './probePath.ts';

describe('probePath scripts and cues', () => {
  it('standard script preserves full-mouth 1->16 B, 16->1 L, 17->32 L, 32->17 B sequence across midline and arches', () => {
    const path = probePath(new Set(), 'standard');
    assert.equal(path.length, 192);
    assert.deepEqual(path[0], { tooth: 1, site: 'DB' });
    assert.deepEqual(nextSite({ tooth: 8, site: 'MB' }, new Set(), false, 'standard'), { tooth: 9, site: 'MB' });
    assert.deepEqual(nextSite({ tooth: 16, site: 'DB' }, new Set(), false, 'standard'), { tooth: 16, site: 'DL' });
    assert.deepEqual(nextSite({ tooth: 1, site: 'DL' }, new Set(), false, 'standard'), { tooth: 17, site: 'DL' });
    assert.deepEqual(nextSite({ tooth: 32, site: 'DL' }, new Set(), false, 'standard'), { tooth: 32, site: 'DB' });
  });

  it('arch_bl script runs upper buccal 1->16 then upper lingual 1->16, lower buccal 32->17 then lower lingual 32->17', () => {
    const path = probePath(new Set(), 'arch_bl');
    assert.equal(path.length, 192);
    assert.deepEqual(nextSite({ tooth: 16, site: 'DB' }, new Set(), false, 'arch_bl'), { tooth: 1, site: 'DL' });
    assert.deepEqual(nextSite({ tooth: 16, site: 'DL' }, new Set(), false, 'arch_bl'), { tooth: 32, site: 'DB' });
    assert.deepEqual(nextSite({ tooth: 17, site: 'DB' }, new Set(), false, 'arch_bl'), { tooth: 32, site: 'DL' });
    assert.equal(nextSite({ tooth: 17, site: 'DL' }, new Set(), false, 'arch_bl'), null);
  });

  it('quadrant script runs UR (B->L), UL (B->L), LL (B->L), LR (B->L) and skips missing teeth deterministically', () => {
    const skipped = new Set([9]);
    assert.deepEqual(nextSite({ tooth: 8, site: 'MB' }, skipped, false, 'quadrant'), { tooth: 8, site: 'ML' });
    assert.deepEqual(nextSite({ tooth: 1, site: 'DL' }, skipped, false, 'quadrant'), { tooth: 10, site: 'MB' });
    assert.deepEqual(nextSite({ tooth: 16, site: 'DB' }, skipped, false, 'quadrant'), { tooth: 16, site: 'DL' });
    assert.deepEqual(nextSite({ tooth: 10, site: 'ML' }, skipped, false, 'quadrant'), { tooth: 17, site: 'DB' });
    assert.deepEqual(nextSite({ tooth: 24, site: 'MB' }, skipped, false, 'quadrant'), { tooth: 24, site: 'ML' });
    assert.deepEqual(nextSite({ tooth: 17, site: 'DL' }, skipped, false, 'quadrant'), { tooth: 25, site: 'MB' });
  });

  it('custom pass sequence follows configured pass order and direction', () => {
    const customPasses: ProbePass[] = [
      { band: 'buccal', first: 16, last: 1 },
      { band: 'lingual', first: 1, last: 16 },
    ];
    const script = { id: 'custom' as const, customPasses };
    const path = probePath(new Set(), script);
    assert.equal(path.length, 96);
    assert.deepEqual(path[0], { tooth: 16, site: 'DB' });
    assert.deepEqual(nextSite({ tooth: 1, site: 'DB' }, new Set(), false, script), { tooth: 1, site: 'DL' });

    const state: ProbeState = {
      target: { tooth: 1, site: 'DB' },
      step: 'depth',
      negative: false,
      last: null,
      ended: false,
    };
    const outcome = probeKey(state, '3', { skipped: new Set(), alternate: false, reversed: false, script });
    assert.deepEqual(outcome.state.target, { tooth: 1, site: 'DL' });
  });

  it('formats Current -> Next cue text and resumes at last probed or last measured site', () => {
    const state: ProbeState = {
      target: { tooth: 8, site: 'MB' },
      step: 'depth',
      negative: false,
      last: { tooth: 8, site: 'B' },
      ended: false,
    };
    const next = upcomingSite(state, new Set(), false, 'standard');
    assert.deepEqual(next, { tooth: 9, site: 'MB' });
    assert.equal(probeCueText(state.target, next, false, false), 'Current #8 MB → Next #9 MB');
    assert.equal(probeCueText(state.target, null, false, true), 'Current #8 MB → End of path');

    assert.deepEqual(resumeSite(state, [], new Set(), 'standard'), { tooth: 8, site: 'B' });
    assert.deepEqual(
      resumeSite(
        null,
        [
          { tooth: 1, site: 'DB', depth_mm: 3, under_threshold: false, depth_provenance: 'measured' },
          { tooth: 2, site: 'MB', depth_mm: 4, under_threshold: false, depth_provenance: 'measured' },
        ],
        new Set(),
        'standard',
      ),
      { tooth: 2, site: 'MB' },
    );
  });

  it('persists and validates probing script preferences cleanly', () => {
    const saved = JSON.stringify({
      skipImplants: true,
      alternateRecession: false,
      scriptId: 'quadrant',
      customPasses: [{ band: 'lingual', first: 16, last: 1 }],
    });
    const parsed = parseProbePrefs(saved);
    assert.equal(parsed.skipImplants, true);
    assert.equal(parsed.scriptId, 'quadrant');
    assert.deepEqual(scriptFromPrefs(parsed), { id: 'quadrant' });

    const fallback = parseProbePrefs('{"scriptId":"unknown","customPasses":[{"band":"buccal","first":1,"last":32}]}');
    assert.equal(fallback.scriptId, DEFAULT_PROBE_PREFS.scriptId);
    assert.equal(fallback.customPasses.length, 4);
  });

  it('supports two-digit probeDepth (0..15) and toggleProbeStep for touch pad entry', () => {
    const start: ProbeState = {
      target: { tooth: 3, site: 'DB' },
      step: 'depth',
      negative: false,
      last: null,
      ended: false,
    };
    const twelve = probeDepth(start, 12, { skipped: new Set(), alternate: false, reversed: false });
    assert.deepEqual(twelve.post, { part: 'depth', tooth: 3, site: 'DB', mm: 12 });
    assert.deepEqual(twelve.state.target, { tooth: 3, site: 'B' });

    const outOfRange = probeDepth(start, 16, { skipped: new Set(), alternate: false, reversed: false });
    assert.equal(outOfRange.post, null);

    const rec = toggleProbeStep(twelve.state);
    assert.equal(rec.step, 'recession');
    assert.equal(toggleProbeStep(rec).step, 'depth');
  });
});
