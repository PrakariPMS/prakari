import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { confirmedPending, probeEntry, selectedConditionEntries, type ProbeReading, type ProbeSite } from './probePath.ts';

type Site = ProbeSite['site'];

function reading(tooth: number, site: Site, extra: Partial<ProbeReading> = {}): ProbeReading {
  return { tooth, site, bleeding: false, suppuration: false, bleeding_provenance: 'measured', ...extra };
}

function entry(tooth: number, site: Site, extra: object) {
  return { teeth: { first: tooth, last: tooth }, sites: [site], depth_mm: null, bleeding: null, ...extra };
}

describe('the entries a probe key posts', () => {
  it('writes one depth at its own site and leaves every other part alone', () => {
    assert.deepEqual(probeEntry({ part: 'depth', tooth: 3, site: 'MB', mm: 4 }, []), {
      entries: [entry(3, 'MB', { depth_mm: 4 })],
      preview: 'Perio #3 MB: depth 4 mm',
      posted: new Map(),
    });
  });

  it('writes under threshold without a depth', () => {
    assert.deepEqual(probeEntry({ part: 'under', tooth: 3, site: 'B' }, []), {
      entries: [entry(3, 'B', { under_threshold: true })],
      preview: 'Perio #3 B: under threshold',
      posted: new Map(),
    });
  });

  it('writes a signed recession without a depth', () => {
    assert.deepEqual(probeEntry({ part: 'recession', tooth: 14, site: 'DL', mm: -2 }, []), {
      entries: [entry(14, 'DL', { recession_mm: -2 })],
      preview: 'Perio #14 DL: recession -2 mm',
      posted: new Map(),
    });
  });

  it('turns bleeding on when the site has none and off when it has measured bleeding', () => {
    const post = { part: 'bleeding', tooth: 3, site: 'DB' } as const;
    assert.deepEqual(probeEntry(post, [reading(3, 'DB')]).entries, [entry(3, 'DB', { bleeding: true })]);
    assert.deepEqual(probeEntry(post, []).entries, [entry(3, 'DB', { bleeding: true })]);
    const off = probeEntry(post, [reading(3, 'DB', { bleeding: true })]);
    assert.deepEqual(off.entries, [entry(3, 'DB', { bleeding: false })]);
    assert.equal(off.preview, 'Perio #3 DB: bleeding cleared');
  });

  it('reads the bleeding of the toggled site, not of another site on the same tooth', () => {
    const post = { part: 'bleeding', tooth: 3, site: 'DB' } as const;
    assert.deepEqual(probeEntry(post, [reading(3, 'B', { bleeding: true })]).entries, [entry(3, 'DB', { bleeding: true })]);
  });

  it('treats carried bleeding as not yet measured', () => {
    const post = { part: 'bleeding', tooth: 3, site: 'DB' } as const;
    const carried = reading(3, 'DB', { bleeding: true, bleeding_provenance: 'carried' });
    assert.deepEqual(probeEntry(post, [carried]).entries, [entry(3, 'DB', { bleeding: true })]);
  });

  it('toggles suppuration on its own, leaving bleeding alone', () => {
    const post = { part: 'suppuration', tooth: 3, site: 'DB' } as const;
    const bleedingOnly = reading(3, 'DB', { bleeding: true });
    assert.deepEqual(probeEntry(post, [bleedingOnly]).entries, [entry(3, 'DB', { suppuration: true })]);
    const off = probeEntry(post, [reading(3, 'DB', { suppuration: true })]);
    assert.deepEqual(off.entries, [entry(3, 'DB', { suppuration: false })]);
    assert.equal(off.preview, 'Perio #3 DB: suppuration cleared');
  });

  it('sets a condition only at the selected cells', () => {
    const cells: ProbeSite[] = [
      { tooth: 3, site: 'MB' },
      { tooth: 3, site: 'B' },
      { tooth: 3, site: 'DB' },
    ];
    assert.deepEqual(selectedConditionEntries('bleeding', cells), {
      entries: [entry(3, 'MB', { bleeding: true }), entry(3, 'B', { bleeding: true }), entry(3, 'DB', { bleeding: true })],
      preview: 'Perio #3 MB, #3 B, #3 DB: bleeding',
      posted: new Map([
        ['3:MB:bleeding', true],
        ['3:B:bleeding', true],
        ['3:DB:bleeding', true],
      ]),
    });
    assert.deepEqual(selectedConditionEntries('suppuration', [cells[1]]).entries, [entry(3, 'B', { suppuration: true })]);
  });

  it('flips the value the probe last posted, not the stored one, so a quick second press turns bleeding off again', () => {
    const post = { part: 'bleeding', tooth: 3, site: 'DB' } as const;
    const first = probeEntry(post, []);
    assert.deepEqual(first.entries, [entry(3, 'DB', { bleeding: true })]);
    const second = probeEntry(post, [], first.posted);
    assert.deepEqual(second.entries, [entry(3, 'DB', { bleeding: false })]);
    assert.deepEqual([...second.posted], [['3:DB:bleeding', false]]);
    const third = probeEntry(post, [], new Map([...first.posted, ...second.posted]));
    assert.deepEqual(third.entries, [entry(3, 'DB', { bleeding: true })]);
  });

  it('keeps bleeding and suppuration pending apart, and sites apart', () => {
    const pending = new Map([['3:DB:bleeding', true]]);
    assert.deepEqual(probeEntry({ part: 'suppuration', tooth: 3, site: 'DB' }, [], pending).entries, [entry(3, 'DB', { suppuration: true })]);
    assert.deepEqual(probeEntry({ part: 'bleeding', tooth: 3, site: 'B' }, [], pending).entries, [entry(3, 'B', { bleeding: true })]);
  });

  it('drops a pending value once the server shows it and keeps one the server has not reached', () => {
    const pending = new Map([
      ['3:DB:bleeding', true],
      ['3:B:bleeding', false],
    ]);
    const stored = [reading(3, 'DB', { bleeding: true }), reading(3, 'B', { bleeding: true })];
    assert.deepEqual([...confirmedPending(pending, stored)], [['3:B:bleeding', false]]);
  });
});
