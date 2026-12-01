import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import type { PerioComparedSitePayload, PerioComparisonPayload, PerioDepthStatePayload } from '../api/types.ts';
import {
  compareBlock,
  compareCellLabel,
  compareDates,
  compareLegend,
  cellConditions,
  compareStatus,
  comparedSite,
  comparedSites,
  countsLine,
  depthWords,
  previousFigure,
  signedChange,
  toothChange,
  toothChangeLabel,
} from './perioCompare.ts';
import { UNDER_THRESHOLD_LABEL, UNDER_THRESHOLD_MARK, perioCell, type PerioReading } from './perioGrid.ts';

const DATES = { shown: '2026-11-13', previous: '2026-01-12' };
const MINUS = '−';

function site(extra: Partial<PerioComparedSitePayload>): PerioComparedSitePayload {
  return {
    tooth: 3,
    site: 'MB',
    depth_mm: 6,
    depth_state: 'measured',
    previous_depth_mm: 4,
    previous_depth_state: 'measured',
    change_mm: 2,
    ...extra,
  };
}

describe('signedChange', () => {
  it('puts a plus sign on a deeper site, a minus sign on a shallower one, and none on zero', () => {
    assert.equal(signedChange(2), '+2');
    assert.equal(signedChange(15), '+15');
    assert.equal(signedChange(-2), `${MINUS}2`);
    assert.equal(signedChange(-15), `${MINUS}15`);
    assert.equal(signedChange(0), '0');
  });

  it('is blank when no change is available, never a zero', () => {
    assert.equal(signedChange(null), '');
  });
});

describe('depthWords', () => {
  it('names each state in words', () => {
    const words: Array<[PerioDepthStatePayload, number | null, string]> = [
      ['measured', 4, '4 mm'],
      ['under', null, UNDER_THRESHOLD_LABEL],
      ['carried', 4, '4 mm carried, not remeasured'],
      ['carried', null, `${UNDER_THRESHOLD_LABEL}, carried, not remeasured`],
      ['not_recorded', null, 'not recorded'],
      ['tooth_absent', null, 'tooth absent'],
      ['tooth_differs', null, 'tooth changed'],
    ];
    for (const [state, depth, expected] of words) assert.equal(depthWords(state, depth), expected, `${state} ${depth}`);
  });
});

describe('previousFigure', () => {
  it('draws a measured depth as its number in plain ink', () => {
    assert.deepEqual(previousFigure(site({ previous_depth_state: 'measured', previous_depth_mm: 7 })), { text: '7', carried: false });
  });

  it('draws an under-threshold mark as the existing dash in plain ink', () => {
    assert.deepEqual(previousFigure(site({ previous_depth_state: 'under', previous_depth_mm: null })), {
      text: UNDER_THRESHOLD_MARK,
      carried: false,
    });
  });

  it('draws a carried depth as its number marked carried, and a carried under mark as the dash marked carried', () => {
    assert.deepEqual(previousFigure(site({ previous_depth_state: 'carried', previous_depth_mm: 5 })), { text: '5', carried: true });
    assert.deepEqual(previousFigure(site({ previous_depth_state: 'carried', previous_depth_mm: null })), {
      text: UNDER_THRESHOLD_MARK,
      carried: true,
    });
  });

  it('leaves the figure blank for a site not recorded, a tooth absent and a tooth changed', () => {
    for (const state of ['not_recorded', 'tooth_absent', 'tooth_differs'] as const) {
      assert.deepEqual(previousFigure(site({ previous_depth_state: state, previous_depth_mm: null, change_mm: null })), {
        text: '',
        carried: false,
      });
    }
  });
});

describe('countsLine', () => {
  it('reads plain counts with no threshold and no evaluative word', () => {
    const line = countsLine({ sites_eligible: 168, compared: 150, deeper: 14, shallower: 9, unchanged: 127 });
    assert.equal(line, '150 of 168 sites compared · 14 deeper · 9 shallower · 127 same');
    assert.doesNotMatch(line, /improv|worse|worsen|better|stable|progress|regress|decline/i);
  });

  it('fits the 64 characters the left legend slot is measured to hold', () => {
    const widest = countsLine({ sites_eligible: 192, compared: 192, deeper: 100, shallower: 70, unchanged: 22 });
    assert.ok(widest.length <= 64, `${widest.length} characters`);
  });
});

describe('compareLegend', () => {
  it('names both dates, the shown exam first, and says the next row is the change and the mean by each tooth number', () => {
    assert.equal(
      compareLegend(DATES),
      'PD mm: Nov 13, 2026; under it Jan 12, 2026; change; by each tooth number: mean change',
    );
  });

  it('uses that same sentence for the longest measured dates', () => {
    assert.equal(
      compareLegend({ shown: '2026-09-30', previous: '2026-05-28' }),
      'PD mm: Sep 30, 2026; under it May 28, 2026; change; by each tooth number: mean change',
    );
  });
});

describe('toothChange', () => {
  it('writes tenths as a signed tenth of a millimetre, zero as 0.0, and nothing when there is no mean', () => {
    assert.equal(toothChange(3), '+0.3');
    assert.equal(toothChange(-15), `${MINUS}1.5`);
    assert.equal(toothChange(0), '0.0');
    assert.equal(toothChange(null), '');
  });
});

describe('toothChangeLabel', () => {
  it('names the tooth, the figure and how many sites were compared', () => {
    assert.equal(
      toothChangeLabel({ tooth: 3, compared: 3, mean_change_tenths: 3 }),
      'Tooth 3, mean probing depth change +0.3 mm over 3 compared sites',
    );
  });

  it('says no change shown when no site was compared', () => {
    assert.equal(toothChangeLabel({ tooth: 3, compared: 0, mean_change_tenths: null }), 'Tooth 3, no change shown');
  });
});

describe('compareCellLabel', () => {
  it('names the site, both depths with their dates and the signed change', () => {
    assert.equal(
      compareCellLabel(site({}), DATES),
      'Tooth 3 MB, probing depth 4 mm on Jan 12, 2026, 6 mm on Nov 13, 2026, change +2 mm',
    );
  });

  it('says change unavailable and names the missing value when a side is not recorded', () => {
    assert.equal(
      compareCellLabel(
        site({ site: 'DB', depth_mm: 5, previous_depth_mm: null, previous_depth_state: 'not_recorded', change_mm: null }),
        DATES,
      ),
      'Tooth 3 DB, probing depth not recorded on Jan 12, 2026, 5 mm on Nov 13, 2026, change unavailable',
    );
  });

  it('writes a shallower site with a minus sign and an unchanged site with a bare zero', () => {
    assert.match(compareCellLabel(site({ depth_mm: 3, previous_depth_mm: 5, change_mm: -2 }), DATES), new RegExp(`change ${MINUS}2 mm$`));
    assert.match(compareCellLabel(site({ depth_mm: 4, change_mm: 0 }), DATES), /change 0 mm$/);
  });

  it('names a carried value, an under mark, a tooth absent and a tooth changed in words and never a change', () => {
    const none = { change_mm: null };
    assert.equal(
      compareCellLabel(site({ previous_depth_state: 'carried', ...none }), DATES),
      'Tooth 3 MB, probing depth 4 mm carried, not remeasured on Jan 12, 2026, 6 mm on Nov 13, 2026, change unavailable',
    );
    assert.equal(
      compareCellLabel(site({ depth_mm: null, depth_state: 'under', ...none }), DATES),
      `Tooth 3 MB, probing depth 4 mm on Jan 12, 2026, ${UNDER_THRESHOLD_LABEL} on Nov 13, 2026, change unavailable`,
    );
    assert.equal(
      compareCellLabel(site({ previous_depth_mm: null, previous_depth_state: 'tooth_absent', ...none }), DATES),
      'Tooth 3 MB, probing depth tooth absent on Jan 12, 2026, 6 mm on Nov 13, 2026, change unavailable',
    );
    assert.equal(
      compareCellLabel(site({ previous_depth_mm: null, previous_depth_state: 'tooth_differs', ...none }), DATES),
      'Tooth 3 MB, probing depth tooth changed on Jan 12, 2026, 6 mm on Nov 13, 2026, change unavailable',
    );
  });

  it('says the conditions the cell shows belong to the shown exam, after the change', () => {
    assert.equal(
      compareCellLabel(site({}), DATES, ['bleeding', 'furcation 2']),
      'Tooth 3 MB, probing depth 4 mm on Jan 12, 2026, 6 mm on Nov 13, 2026, change +2 mm; this exam: bleeding, furcation 2',
    );
  });

  it('words a carried under mark as the under-threshold label carried, not remeasured', () => {
    assert.equal(
      compareCellLabel(site({ previous_depth_mm: null, previous_depth_state: 'carried', change_mm: null }), DATES),
      `Tooth 3 MB, probing depth ${UNDER_THRESHOLD_LABEL}, carried, not remeasured on Jan 12, 2026, 6 mm on Nov 13, 2026, change unavailable`,
    );
  });
});

describe('compareStatus', () => {
  it('reads both dates, both depths and the signed change', () => {
    assert.equal(compareStatus(site({}), DATES), 'Compare · #3 MB · Jan 12, 2026: 4 mm · Nov 13, 2026: 6 mm · change +2 mm');
    assert.equal(
      compareStatus(site({ depth_mm: 3, previous_depth_mm: 5, change_mm: -2 }), DATES),
      `Compare · #3 MB · Jan 12, 2026: 5 mm · Nov 13, 2026: 3 mm · change ${MINUS}2 mm`,
    );
  });

  it('says no change shown, with the word for each unavailable side', () => {
    assert.equal(
      compareStatus(site({ previous_depth_mm: null, previous_depth_state: 'not_recorded', change_mm: null }), DATES),
      'Compare · #3 MB · Jan 12, 2026: not recorded · Nov 13, 2026: 6 mm · no change shown',
    );
    assert.equal(
      compareStatus(site({ previous_depth_state: 'carried', change_mm: null }), DATES),
      'Compare · #3 MB · Jan 12, 2026: 4 mm carried, not remeasured · Nov 13, 2026: 6 mm · no change shown',
    );
    assert.equal(
      compareStatus(site({ previous_depth_mm: null, previous_depth_state: 'tooth_differs', change_mm: null }), DATES),
      'Compare · #3 MB · Jan 12, 2026: tooth changed · Nov 13, 2026: 6 mm · no change shown',
    );
  });
});

describe('compareBlock', () => {
  it('names the previous exam and what to do', () => {
    assert.equal(compareBlock('2026-01-12'), 'Comparing with the Jan 12, 2026 exam. Turn Compare off to enter readings.');
  });
});

describe('comparison payload helpers', () => {
  const comparison: PerioComparisonPayload = {
    exam_id: 'now',
    exam_on: '2026-11-13',
    previous: { exam_id: 'then', exam_on: '2026-01-12' },
    counts: { sites_eligible: 2, compared: 1, deeper: 1, shallower: 0, unchanged: 0 },
    sites: [site({}), site({ site: 'B', change_mm: null, previous_depth_state: 'not_recorded', previous_depth_mm: null })],
    teeth: [{ tooth: 3, compared: 1, mean_change_tenths: 20 }],
  };

  it('finds a site by tooth and name, and nothing for a site the payload does not list', () => {
    const sites = comparedSites(comparison);
    assert.equal(comparedSite(sites, 3, 'MB')?.change_mm, 2);
    assert.equal(comparedSite(sites, 3, 'B')?.previous_depth_state, 'not_recorded');
    assert.equal(comparedSite(sites, 4, 'MB'), null);
  });

  it('takes both dates from the payload, and none when there is no previous exam', () => {
    assert.deepEqual(compareDates(comparison), DATES);
    assert.equal(compareDates({ ...comparison, previous: null }), null);
  });
});

describe('cellConditions', () => {
  const reading: PerioReading = { tooth: 3, site: 'MB', depth_mm: 4, bleeding: true, suppuration: true, furcation: 2 };

  it('lists bleeding, suppuration and furcation in the order the cell label names them', () => {
    assert.deepEqual(cellConditions(perioCell(3, 'MB', new Set(), [reading])), ['bleeding', 'suppuration', 'furcation 2']);
  });

  it('lists nothing for a cell with only a depth', () => {
    assert.deepEqual(cellConditions(perioCell(3, 'MB', new Set(), [{ ...reading, bleeding: false, suppuration: false, furcation: null }])), []);
  });
});
