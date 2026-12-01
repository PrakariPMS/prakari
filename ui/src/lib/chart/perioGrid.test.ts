import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { COL_W, toothArt } from './geometry.ts';
import {
  BUCCAL_SITES,
  LINGUAL_SITES,
  LOWER_TEETH,
  PERIO_LEGEND_LEFT,
  PERIO_LEGEND_RIGHT,
  UPPER_TEETH,
  depthBand,
  firstPerioFocus,
  missingPermanentTeeth,
  missingTeethInSpans,
  movePerioFocus,
  mobilityOf,
  perioAbsentFor,
  perioAbsentTeeth,
  implantTeeth,
  noReadingsReasons,
  perioCell,
  perioCellLabel,
  pendingCell,
  perioRecessionLabel,
  carriedLegend,
  perioCalFigure,
  PERIO_CAL_FORMULA,
  perioColumnRows,
  perioFocusGrid,
  perioLayout,
  perioSilhouetteFrames,
  signedMm,
  siteOrder,
  sitesFor,
  skipMissingEntries,
  type PerioReading,
  type PerioSiteName,
} from './perioGrid.ts';

const PRESENCES = [
  { tooth: '1', presence: { kind: 'missing' } },
  { tooth: '6', presence: { kind: 'pontic' } },
  { tooth: '16', presence: { kind: 'unerupted' } },
  { tooth: '30', presence: { kind: 'implant' } },
  { tooth: '31', presence: { kind: 'erupted' } },
  { tooth: 'A', presence: { kind: 'missing' } },
  { tooth: '99', presence: { kind: 'missing' } },
];

const ALL_SITES: PerioSiteName[] = [...BUCCAL_SITES, ...LINGUAL_SITES];

function depths(first: number, last: number, depth: number): PerioReading[] {
  const readings: PerioReading[] = [];
  for (let tooth = first; tooth <= last; tooth += 1) {
    for (const site of ALL_SITES) {
      readings.push({ tooth, site, depth_mm: depth, bleeding: false });
    }
  }
  return readings;
}

function shown(readings: readonly PerioReading[], missing: ReadonlySet<number>): Array<number | null> {
  const values: Array<number | null> = [];
  for (const arch of perioLayout()) {
    for (const tooth of arch.teeth) {
      for (const site of [...sitesFor(arch.above), ...sitesFor(arch.below)]) {
        values.push(perioCell(tooth, site, missing, readings).depthMm);
      }
    }
  }
  return values;
}

describe('perio grid', () => {
  it('labels arch rows from upper buccal through lower buccal', () => {
    assert.deepEqual(
      perioLayout().flatMap((arch) => [arch.aboveLabel, arch.belowLabel]),
      ['Upper buccal', 'Upper lingual', 'Lower lingual', 'Lower buccal'],
    );
  });

  it('names each half with mesial toward the midline', () => {
    assert.equal(PERIO_LEGEND_RIGHT, 'DB B MB / DL L ML');
    assert.equal(PERIO_LEGEND_LEFT, 'MB B DB / ML L DL');
    assert.notEqual(PERIO_LEGEND_LEFT, PERIO_LEGEND_RIGHT);
  });

  it('stacks the face between the site bands so another row has a place', () => {
    const [upper, lower] = perioLayout();
    assert.deepEqual(perioColumnRows(upper), [
      { kind: 'sites', band: 'buccal' },
      { kind: 'face' },
      { kind: 'sites', band: 'lingual' },
    ]);
    assert.deepEqual(perioColumnRows(lower), [
      { kind: 'sites', band: 'lingual' },
      { kind: 'face' },
      { kind: 'sites', band: 'buccal' },
    ]);
  });

  it('lays 32 permanent teeth out with buccal away from the tongue', () => {
    const [upper, lower] = perioLayout();
    assert.deepEqual(upper.teeth, [...UPPER_TEETH]);
    assert.deepEqual(lower.teeth, [...LOWER_TEETH]);
    assert.equal(upper.teeth.length + lower.teeth.length, 32);
    assert.equal(upper.above, 'buccal');
    assert.equal(upper.below, 'lingual');
    assert.equal(lower.above, 'lingual');
    assert.equal(lower.below, 'buccal');
    assert.deepEqual(sitesFor('buccal'), ['DB', 'B', 'MB']);
    assert.deepEqual(sitesFor('lingual'), ['DL', 'L', 'ML']);
  });

  it('maps a stored site onto that tooth and leaves an unmeasured site empty', () => {
    const readings: PerioReading[] = [{ tooth: 12, site: 'B', depth_mm: 0, bleeding: true }];
    const buccal = perioCell(12, 'B', new Set(), readings);
    const distal = perioCell(12, 'DB', new Set(), readings);
    assert.deepEqual(buccal, {
      tooth: 12,
      site: 'B',
      depthMm: 0,
      underThreshold: false,
      bleeding: true,
      suppuration: false,
      recessionMm: null,
      calMm: null,
      calInconsistent: false,
      furcation: null,
      mgjMm: null,
      mucogingivalDefect: false,
      depthCarried: false,
      recessionCarried: false,
      bleedingCarried: false,
      carried: false,
      missing: false,
      pending: false,
    });
    assert.deepEqual(distal, {
      tooth: 12,
      site: 'DB',
      depthMm: null,
      underThreshold: false,
      bleeding: false,
      suppuration: false,
      recessionMm: null,
      calMm: null,
      calInconsistent: false,
      furcation: null,
      mgjMm: null,
      mucogingivalDefect: false,
      depthCarried: false,
      recessionCarried: false,
      bleedingCarried: false,
      carried: false,
      missing: false,
      pending: false,
    });
  });

  it('greys a missing tooth and shows neither depth nor bleeding on it', () => {
    const readings: PerioReading[] = [{ tooth: 1, site: 'DB', depth_mm: 2, bleeding: true }];
    assert.deepEqual(perioCell(1, 'DB', new Set([1]), readings), {
      tooth: 1,
      site: 'DB',
      depthMm: null,
      underThreshold: false,
      bleeding: false,
      suppuration: false,
      recessionMm: null,
      calMm: null,
      calInconsistent: false,
      furcation: null,
      mgjMm: null,
      mucogingivalDefect: false,
      depthCarried: false,
      recessionCarried: false,
      bleedingCarried: false,
      carried: false,
      missing: true,
      pending: false,
    });
  });

  it('carries suppuration, recession and the core-derived CAL onto the cell without computing', () => {
    const readings: PerioReading[] = [
      { tooth: 12, site: 'B', depth_mm: 4, bleeding: false, suppuration: true, recession_mm: -1, cal_mm: 99 },
    ];
    const cell = perioCell(12, 'B', new Set(), readings);
    assert.equal(cell.suppuration, true);
    assert.equal(cell.recessionMm, -1);
    assert.equal(cell.calMm, 99);
  });

  it('shows no suppuration, recession or CAL on a missing tooth', () => {
    const readings: PerioReading[] = [
      { tooth: 1, site: 'DB', depth_mm: 4, bleeding: false, suppuration: true, recession_mm: 2, cal_mm: 6 },
    ];
    const cell = perioCell(1, 'DB', new Set([1]), readings);
    assert.deepEqual([cell.suppuration, cell.recessionMm, cell.calMm], [false, null, null]);
  });

  it('carries a recorded furcation onto its cell, including a recorded zero, and shows none on a missing tooth', () => {
    const readings: PerioReading[] = [
      { tooth: 19, site: 'L', depth_mm: null, bleeding: false, furcation: 2 },
      { tooth: 19, site: 'B', depth_mm: 3, bleeding: false, furcation: 0 },
    ];
    assert.equal(perioCell(19, 'L', new Set(), readings).furcation, 2);
    assert.equal(perioCell(19, 'B', new Set(), readings).furcation, 0);
    assert.equal(perioCell(19, 'ML', new Set(), readings).furcation, null);
    assert.equal(perioCell(19, 'L', new Set([19]), readings).furcation, null);
  });

  it('carries an under-threshold reading as a mark with no depth, never a number, and a depth reading as no mark', () => {
    const readings: PerioReading[] = [
      { tooth: 3, site: 'B', depth_mm: null, under_threshold: true, bleeding: false, recession_mm: 2, cal_mm: null },
      { tooth: 3, site: 'MB', depth_mm: 4, under_threshold: false, bleeding: false },
    ];
    const under = perioCell(3, 'B', new Set(), readings);
    assert.deepEqual([under.underThreshold, under.depthMm, under.calMm], [true, null, null]);
    assert.equal(perioCell(3, 'MB', new Set(), readings).underThreshold, false);
    assert.equal(perioCell(3, 'L', new Set(), readings).underThreshold, false);
    assert.equal(perioCell(3, 'B', new Set([3]), readings).underThreshold, false);
  });

  it('labels an under-threshold cell with its tooth and site first, then the protocol sentence, then its marks', () => {
    const readings: PerioReading[] = [
      { tooth: 3, site: 'B', depth_mm: null, under_threshold: true, bleeding: true, furcation: 1 },
      { tooth: 3, site: 'MB', depth_mm: null, under_threshold: false, bleeding: false },
    ];
    assert.equal(
      perioCellLabel(perioCell(3, 'B', new Set(), readings)),
      'Tooth 3 B, assessed, exact depth not recorded under threshold protocol, bleeding, furcation 1',
    );
    assert.equal(perioCellLabel(perioCell(3, 'MB', new Set(), readings)), 'Tooth 3 MB, not measured');
  });

  it('reads a tooth mobility from the exam, a recorded zero included, and nothing for an unset tooth', () => {
    const teeth = [{ tooth: 30, mobility: 3 }, { tooth: 31, mobility: 0 }];
    assert.equal(mobilityOf(teeth, 30), 3);
    assert.equal(mobilityOf(teeth, 31), 0);
    assert.equal(mobilityOf(teeth, 29), null);
  });

  it('formats a signed recession and an empty value for the secondary rows', () => {
    assert.deepEqual([2, 0, -1, null].map(signedMm), ['2', '0', '-1', '']);
  });

  it('treats only permanent teeth marked missing as missing', () => {
    assert.deepEqual(missingPermanentTeeth(PRESENCES), [1]);
  });

  it('treats a permanent tooth as absent from the perio grid unless it is erupted or an implant, as the server counts eligible teeth', () => {
    assert.deepEqual(perioAbsentTeeth(PRESENCES), [1, 6, 16]);
  });

  it('names why each absent tooth takes no readings, as the server does', () => {
    assert.deepEqual(noReadingsReasons([1, 6, 16, 22], PRESENCES), {
      1: 'That tooth is shown missing. Choose a tooth that is present.',
      6: '#6 is a pontic and takes no perio readings.',
      16: '#16 is unerupted and takes no perio readings.',
      22: 'That tooth is shown missing. Choose a tooth that is present.',
    });
  });

  it('lists only permanent implants, so an implant is never also absent', () => {
    assert.deepEqual(implantTeeth(PRESENCES), [30]);
    assert.equal(perioAbsentTeeth(PRESENCES).includes(30), false);
  });

  it('uses a past exam\'s own absent teeth only while the perio tab shows, and the current chart otherwise', () => {
    assert.deepEqual(perioAbsentFor([2, 3], true, PRESENCES), [2, 3]);
    assert.deepEqual(perioAbsentFor([2, 3], false, PRESENCES), [1, 6, 16]);
    assert.deepEqual(perioAbsentFor(null, true, PRESENCES), [1, 6, 16]);
  });

  it('labels a measured site with its tooth, site, depth and each condition', () => {
    const readings: PerioReading[] = [
      { tooth: 3, site: 'MB', depth_mm: 4, bleeding: true, suppuration: true, furcation: 2 },
      { tooth: 3, site: 'B', depth_mm: 5, bleeding: false },
    ];
    assert.equal(perioCellLabel(perioCell(3, 'MB', new Set(), readings)), 'Tooth 3 MB, 4 mm, bleeding, suppuration, furcation 2');
    assert.equal(perioCellLabel(perioCell(3, 'B', new Set(), readings)), 'Tooth 3 B, 5 mm');
  });

  it('labels an empty site as not measured and a bleeding-only site with its condition', () => {
    const readings: PerioReading[] = [{ tooth: 3, site: 'L', depth_mm: null, bleeding: true }];
    assert.equal(perioCellLabel(perioCell(3, 'DL', new Set(), readings)), 'Tooth 3 DL, not measured');
    assert.equal(perioCellLabel(perioCell(3, 'L', new Set(), readings)), 'Tooth 3 L, not measured, bleeding');
  });

  it('labels a site on an absent tooth as absent', () => {
    assert.equal(perioCellLabel(perioCell(5, 'ML', new Set([5]), [])), 'Tooth 5 ML, tooth absent');
  });

  it('shows an inconsistent CAL as an exclamation mark that names the depth and recession', () => {
    const readings: PerioReading[] = [
      { tooth: 3, site: 'MB', depth_mm: 1, bleeding: false, recession_mm: -2, cal_mm: null, cal_inconsistent: true },
      { tooth: 3, site: 'B', depth_mm: 2, bleeding: false, recession_mm: 3, cal_mm: 5, cal_inconsistent: false },
    ];
    assert.deepEqual(perioCalFigure(perioCell(3, 'MB', new Set(), readings)), {
      text: '!',
      label: 'Tooth 3 MB CAL, inconsistent: depth 1, recession \u22122',
    });
    assert.deepEqual(perioCalFigure(perioCell(3, 'B', new Set(), readings)), { text: '5', label: 'Tooth 3 B CAL' });
    assert.deepEqual(perioCalFigure(perioCell(3, 'ML', new Set(), readings)), { text: '', label: 'Tooth 3 ML CAL' });
  });

  it('names the CAL formula with the apical-positive convention', () => {
    assert.equal(PERIO_CAL_FORMULA, 'CAL = depth + recession; recession positive apical');
  });

  it('buccal and lingual depths on teeth 1 through 8 are 48 values', () => {
    const values = shown(depths(1, 8, 2), new Set());
    assert.equal(values.filter((depth) => depth === 2).length, 48);
  });

  it('the same lines with tooth 1 missing show 42 values and no depth on tooth 1', () => {
    const values = shown(depths(1, 8, 2), new Set([1]));
    assert.equal(values.filter((depth) => depth === 2).length, 42);
    assert.equal(perioCell(1, 'MB', new Set([1]), depths(1, 8, 2)).depthMm, null);
  });
});

describe('depth bands', () => {
  it('bands 1 to 3 mm as neutral, 4 to 5 mm as warn, and 6 mm or more as alert', () => {
    assert.equal(depthBand(1), 'neutral');
    assert.equal(depthBand(2), 'neutral');
    assert.equal(depthBand(3), 'neutral');
    assert.equal(depthBand(4), 'warn');
    assert.equal(depthBand(5), 'warn');
    assert.equal(depthBand(6), 'alert');
    assert.equal(depthBand(15), 'alert');
  });

  it('leaves an unmeasured site unbanded and treats 0 mm as a measured neutral pocket', () => {
    assert.equal(depthBand(null), 'empty');
    assert.equal(depthBand(0), 'neutral');
  });
});

describe('site order points mesial toward the midline', () => {
  it('keeps mesial on the right for the upper right and lower right', () => {
    for (const tooth of [1, 8, 25, 32]) {
      assert.deepEqual(siteOrder(tooth, 'buccal'), ['DB', 'B', 'MB']);
      assert.deepEqual(siteOrder(tooth, 'lingual'), ['DL', 'L', 'ML']);
    }
  });

  it('puts mesial on the left for the upper left and lower left', () => {
    for (const tooth of [9, 16, 17, 24]) {
      assert.deepEqual(siteOrder(tooth, 'buccal'), ['MB', 'B', 'DB']);
      assert.deepEqual(siteOrder(tooth, 'lingual'), ['ML', 'L', 'DL']);
    }
  });

  it('does not rewrite the canonical site list', () => {
    siteOrder(9, 'buccal');
    siteOrder(9, 'lingual');
    assert.deepEqual(sitesFor('buccal'), ['DB', 'B', 'MB']);
    assert.deepEqual(sitesFor('lingual'), ['DL', 'L', 'ML']);
  });
});

describe('perio ranges skip missing teeth', () => {
  const entry = (first: number, last: number) => ({
    teeth: { first, last },
    sites: ['DB', 'B', 'MB'] as PerioSiteName[],
    depth_mm: 2,
    bleeding: null,
  });

  it('drops a missing tooth inside a range and keeps one run when the gap is at the end', () => {
    assert.deepEqual(skipMissingEntries([entry(1, 8)], new Set([1])), [entry(2, 8)]);
    assert.deepEqual(missingTeethInSpans([{ first: 1, last: 8 }], new Set([1])), [1]);
  });

  it('splits a range around a missing tooth instead of refusing the other teeth', () => {
    assert.deepEqual(skipMissingEntries([entry(1, 8)], new Set([4])), [entry(1, 3), entry(5, 8)]);
    assert.deepEqual(skipMissingEntries([entry(1, 8)], new Set([1, 4, 8])), [entry(2, 3), entry(5, 7)]);
  });

  it('drops a range whose teeth are all missing and leaves a clear range unchanged', () => {
    assert.deepEqual(skipMissingEntries([entry(1, 1)], new Set([1])), []);
    assert.deepEqual(skipMissingEntries([entry(9, 12)], new Set([1])), [entry(9, 12)]);
  });

  it('does not rewrite the entry it was given', () => {
    const original = entry(1, 8);
    skipMissingEntries([original], new Set([1]));
    assert.deepEqual(original.teeth, { first: 1, last: 8 });
  });
});

describe('one silhouette scale', () => {
  it('frames both arches with one width and height that covers every tooth', () => {
    const frames = perioSilhouetteFrames();
    assert.equal(frames.upper.width, COL_W);
    assert.equal(frames.lower.width, frames.upper.width);
    assert.equal(frames.lower.height, frames.upper.height);
    const canine = toothArt('6', null);
    const molar = toothArt('1', null);
    assert.ok(canine);
    assert.ok(molar);
    const canineHeight = canine.facialSpan.bottom - canine.facialSpan.top;
    const molarHeight = molar.facialSpan.bottom - molar.facialSpan.top;
    assert.ok(canineHeight > molarHeight);
    assert.ok(frames.upper.height > molarHeight + 10);
    for (const tooth of [...UPPER_TEETH, ...LOWER_TEETH]) {
      const art = toothArt(String(tooth), null);
      assert.ok(art);
      const frame = tooth <= 16 ? frames.upper : frames.lower;
      const [minX, minY, width, height] = frame.viewBox.split(' ').map(Number);
      assert.equal(minX, 0);
      assert.equal(width, frame.width);
      assert.equal(height, frame.height);
      assert.ok(art.facialSpan.top >= minY - 0.05, `${tooth} top`);
      assert.ok(art.facialSpan.bottom <= minY + height + 0.05, `${tooth} bottom`);
    }
  });
});

describe('roving perio focus', () => {
  it('starts on the first present cell and skips a missing tooth', () => {
    const grid = perioFocusGrid(new Set([1]));
    assert.equal(grid[0][0], null);
    assert.equal(grid[0][1], null);
    assert.equal(grid[0][2], null);
    const first = firstPerioFocus(grid);
    assert.ok(first);
    assert.deepEqual(grid[first.row][first.column], { tooth: 2, site: 'DB' });
    assert.deepEqual(movePerioFocus(grid, first, 'ArrowLeft'), first);
    assert.deepEqual(movePerioFocus(grid, first, 'ArrowUp'), first);
  });

  it('moves across a row and down the same visual column', () => {
    const grid = perioFocusGrid(new Set());
    const start = firstPerioFocus(grid);
    assert.ok(start);
    assert.deepEqual(grid[start.row][start.column], { tooth: 1, site: 'DB' });
    const right = movePerioFocus(grid, start, 'ArrowRight');
    assert.deepEqual(grid[right.row][right.column], { tooth: 1, site: 'B' });
    const down = movePerioFocus(grid, right, 'ArrowDown');
    assert.equal(down.column, right.column);
    assert.deepEqual(grid[down.row][down.column], { tooth: 1, site: 'L' });
  });

  it('crosses the midline into the reversed left half', () => {
    const grid = perioFocusGrid(new Set());
    const mesial = { row: 0, column: 23 };
    assert.deepEqual(grid[0][23], { tooth: 8, site: 'MB' });
    const next = movePerioFocus(grid, mesial, 'ArrowRight');
    assert.deepEqual(grid[next.row][next.column], { tooth: 9, site: 'MB' });
    assert.deepEqual(movePerioFocus(grid, next, 'ArrowLeft'), mesial);
  });

  it('stops before a missing tooth at the end of the row', () => {
    const grid = perioFocusGrid(new Set([1, 16]));
    const last = grid[0].length - 1;
    assert.equal(grid[0][last], null);
    assert.equal(grid[0][last - 1], null);
    assert.equal(grid[0][last - 2], null);
    const present = { row: 0, column: last - 3 };
    assert.deepEqual(grid[present.row][present.column], { tooth: 15, site: 'DB' });
    assert.deepEqual(movePerioFocus(grid, present, 'ArrowRight'), present);
    const cells = grid.flat().filter((cell) => cell !== null);
    assert.equal(cells.length, 30 * 6);
    assert.ok(firstPerioFocus(grid));
  });
});

describe('carried values', () => {
  const carriedOnly: PerioReading[] = [
    {
      tooth: 3,
      site: 'MB',
      depth_mm: 5,
      bleeding: true,
      recession_mm: 2,
      cal_mm: null,
      depth_provenance: 'carried',
      recession_provenance: 'carried',
      bleeding_provenance: 'carried',
    },
    {
      tooth: 3,
      site: 'B',
      depth_mm: 3,
      bleeding: false,
      recession_mm: 2,
      cal_mm: null,
      depth_provenance: 'measured',
      recession_provenance: 'carried',
      bleeding_provenance: 'measured',
    },
    {
      tooth: 3,
      site: 'DB',
      depth_mm: 4,
      bleeding: true,
      recession_mm: 1,
      cal_mm: 5,
      depth_provenance: 'measured',
      recession_provenance: 'measured',
      bleeding_provenance: 'measured',
    },
  ];

  it('marks each part by where its value came from', () => {
    const cell = (site: PerioSiteName) => perioCell(3, site, new Set(), carriedOnly);
    assert.deepEqual(
      [cell('MB').depthCarried, cell('MB').recessionCarried, cell('MB').bleedingCarried],
      [true, true, true],
    );
    assert.deepEqual(
      [cell('B').depthCarried, cell('B').recessionCarried, cell('B').bleedingCarried],
      [false, true, false],
    );
    assert.deepEqual(
      [cell('DB').depthCarried, cell('DB').recessionCarried, cell('DB').bleedingCarried],
      [false, false, false],
    );
    assert.deepEqual([cell('MB').carried, cell('B').carried, cell('DB').carried], [true, false, false]);
  });

  it('treats a site with no reading, and an old payload without provenance, as measured', () => {
    const none = perioCell(3, 'L', new Set(), carriedOnly);
    assert.deepEqual([none.depthCarried, none.recessionCarried, none.bleedingCarried], [false, false, false]);
    const old = perioCell(3, 'L', new Set(), [{ tooth: 3, site: 'L', depth_mm: 4, bleeding: true, recession_mm: 1 }]);
    assert.deepEqual([old.depthCarried, old.recessionCarried, old.bleedingCarried], [false, false, false]);
  });

  it('labels a carried cell with its tooth and site first and the source exam last', () => {
    assert.equal(
      perioCellLabel(perioCell(3, 'MB', new Set(), carriedOnly), 'Nov 9'),
      'Tooth 3 MB, 5 mm, bleeding, carried from Nov 9 exam, not remeasured',
    );
  });

  it('adds no carried words to a cell whose depth and bleeding were measured, even when its recession was carried', () => {
    assert.equal(perioCellLabel(perioCell(3, 'B', new Set(), carriedOnly), 'Nov 9'), 'Tooth 3 B, 3 mm');
    assert.equal(perioCellLabel(perioCell(3, 'DB', new Set(), carriedOnly), 'Nov 9'), 'Tooth 3 DB, 4 mm, bleeding');
  });

  it('adds no carried words to a cell whose only carried part is a recession, because its cell shows nothing carried', () => {
    const recessionOnly: PerioReading[] = [
      {
        tooth: 3,
        site: 'L',
        depth_mm: null,
        bleeding: false,
        recession_mm: 2,
        cal_mm: null,
        depth_provenance: 'measured',
        recession_provenance: 'carried',
        bleeding_provenance: 'carried',
      },
    ];
    const cell = perioCell(3, 'L', new Set(), recessionOnly);
    assert.equal(cell.carried, false);
    assert.equal(perioCellLabel(cell, 'Nov 9'), 'Tooth 3 L, not measured');
    assert.equal(perioRecessionLabel(cell, 'Nov 9'), 'Tooth 3 L recession, carried from Nov 9 exam, not remeasured');
  });

  it('labels a carried recession with its tooth and site, and a measured one without the carried words', () => {
    assert.equal(
      perioRecessionLabel(perioCell(3, 'B', new Set(), carriedOnly), 'Nov 9'),
      'Tooth 3 B recession, carried from Nov 9 exam, not remeasured',
    );
    assert.equal(perioRecessionLabel(perioCell(3, 'DB', new Set(), carriedOnly), 'Nov 9'), 'Tooth 3 DB recession');
  });

  it('names the carried exam in the legend', () => {
    assert.equal(carriedLegend('Nov 9'), 'grey italic = carried from the Nov 9 exam, not remeasured');
  });

  it('keeps the CAL empty for a carried site because the server sends none', () => {
    assert.deepEqual(perioCalFigure(perioCell(3, 'MB', new Set(), carriedOnly)), {
      text: '',
      label: 'Tooth 3 MB CAL',
    });
  });
});

describe('pending cell', () => {
  const stored: PerioReading[] = [
    { tooth: 3, site: 'B', depth_mm: 2, bleeding: true, depth_provenance: 'carried', bleeding_provenance: 'carried', recession_mm: 1 },
  ];

  it('draws a pending depth over the stored one as a measured value and labels the cell not saved yet', () => {
    const cell = pendingCell(perioCell(3, 'B', new Set(), stored), { depthMm: 5, underThreshold: false });
    assert.equal(cell.depthMm, 5);
    assert.equal(cell.depthCarried, false);
    assert.equal(cell.carried, true);
    assert.equal(cell.pending, true);
    assert.equal(perioCellLabel(cell), 'Tooth 3 B, 5 mm, bleeding, not saved yet');
  });

  it('works CAL out from the pending depth and the measured recession, and leaves it out for an under mark, a carried recession or a negative sum', () => {
    const measured: PerioReading[] = [{ tooth: 3, site: 'B', depth_mm: 2, bleeding: false, recession_mm: 1, cal_mm: 3 }];
    const base = perioCell(3, 'B', new Set(), measured);
    assert.deepEqual(perioCalFigure(pendingCell(base, { depthMm: 6, underThreshold: false })), { text: '7', label: 'Tooth 3 B CAL' });
    assert.equal(perioCalFigure(pendingCell(base, { depthMm: null, underThreshold: true })).text, '');
    const negative = perioCell(3, 'B', new Set(), [{ ...measured[0], recession_mm: -3, cal_mm: null }]);
    const inconsistent = pendingCell(negative, { depthMm: 1, underThreshold: false });
    assert.equal(inconsistent.calMm, null);
    assert.equal(inconsistent.calInconsistent, true);
    const carriedRecession = perioCell(3, 'B', new Set(), [{ ...measured[0], recession_provenance: 'carried', cal_mm: null }]);
    assert.equal(pendingCell(carriedRecession, { depthMm: 6, underThreshold: false }).calMm, null);
    const noRecession = perioCell(3, 'B', new Set(), [{ ...measured[0], recession_mm: null, cal_mm: null }]);
    assert.equal(pendingCell(noRecession, { depthMm: 6, underThreshold: false }).calMm, null);
  });

  it('draws a pending under mark in place of the stored depth', () => {
    const cell = pendingCell(perioCell(3, 'B', new Set(), stored), { depthMm: null, underThreshold: true });
    assert.equal(cell.depthMm, null);
    assert.equal(cell.underThreshold, true);
    assert.equal(cell.pending, true);
  });

  it('keeps the stored figure for a pending recession, bleeding or suppuration and only marks the cell', () => {
    const base = perioCell(3, 'B', new Set(), stored);
    const cell = pendingCell(base, { depthMm: null, underThreshold: false });
    assert.deepEqual({ ...cell, pending: false }, { ...base, pending: false });
    assert.equal(cell.pending, true);
    assert.equal(perioCellLabel(cell), 'Tooth 3 B, 2 mm, bleeding, not saved yet');
  });

  it('marks nothing on an absent tooth and nothing without a pending reading', () => {
    const absent = perioCell(3, 'B', new Set([3]), stored);
    assert.equal(pendingCell(absent, { depthMm: 5, underThreshold: false }).pending, false);
    assert.equal(pendingCell(perioCell(3, 'B', new Set(), stored), undefined).pending, false);
    assert.equal(perioCellLabel(perioCell(3, 'B', new Set(), stored)), 'Tooth 3 B, 2 mm, bleeding');
  });
});
