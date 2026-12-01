import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { SummaryPerioExamPayload } from '../api/types.ts';
import { bleedingDetail, bleedingScore, perioFacts, romanStage, sparkPoints, summaryFigures } from './perioSummary.ts';

function exam(overrides: Partial<SummaryPerioExamPayload>): SummaryPerioExamPayload {
  return {
    id: 'x',
    exam_on: '2026-10-21',
    worst_depth_mm: 5,
    worst_site: { tooth: 3, site: 'B' },
    worst_cal_mm: 7,
    worst_cal_site: { tooth: 30, site: 'MB' },
    bleeding_pct_tenths: 111,
    bleeding_sites: 1,
    sites_assessed: 9,
    sites_eligible: 192,
    coverage: 'partial',
    worst_mobility: null,
    mobility_teeth: [],
    worst_furcation: null,
    furcation_sites: [],
    stage: null,
    grade: null,
    ...overrides,
  };
}

describe('perio summary figures', () => {
  it('shows the server figures as they came, naming each worst site by tooth and site, in the order sent', () => {
    assert.deepEqual(summaryFigures([exam({}), exam({ id: 'older', exam_on: '2026-04-01' })]), [
      {
        examId: 'x',
        examOn: '2026-10-21',
        worstDepthMm: 5,
        worstSite: '#3 B',
        worstCalMm: 7,
        worstCalSite: '#30 MB',
        bleedingSites: 1,
        sitesAssessed: 9,
        sitesEligible: 192,
        bleedingTenths: 111,
        coverage: 'partial',
        worstMobility: null,
        mobilityTeeth: [],
        worstFurcation: null,
        furcationSites: [],
        stage: null,
        grade: null,
      },
      {
        examId: 'older',
        examOn: '2026-04-01',
        worstDepthMm: 5,
        worstSite: '#3 B',
        worstCalMm: 7,
        worstCalSite: '#30 MB',
        bleedingSites: 1,
        sitesAssessed: 9,
        sitesEligible: 192,
        bleedingTenths: 111,
        coverage: 'partial',
        worstMobility: null,
        mobilityTeeth: [],
        worstFurcation: null,
        furcationSites: [],
        stage: null,
        grade: null,
      },
    ]);
  });

  it('has no worst site and no bleeding share before any depth is measured', () => {
    const [figures] = summaryFigures([
      exam({ worst_depth_mm: null, worst_site: null, worst_cal_mm: null, worst_cal_site: null, bleeding_pct_tenths: null, sites_assessed: 0, bleeding_sites: 0 }),
    ]);
    assert.equal(figures.worstSite, null);
    assert.equal(figures.worstCalSite, null);
    assert.equal(figures.bleedingTenths, null);
  });

  it('writes the score with one decimal from the tenths sent and never shows 0.0% without a score', () => {
    const score = (tenths: number | null) => bleedingScore(summaryFigures([exam({ bleeding_pct_tenths: tenths })])[0]);
    assert.equal(score(375), '37.5%');
    assert.equal(score(250), '25.0%');
    assert.equal(score(63), '6.3%');
    assert.equal(score(1000), '100.0%');
    assert.equal(score(null), '–');
  });

  it('names the probed sites over the bleeding ones and says partial only when coverage is partial', () => {
    const detail = (overrides: Partial<SummaryPerioExamPayload>) => bleedingDetail(summaryFigures([exam(overrides)])[0]);
    assert.equal(detail({ bleeding_sites: 3, sites_assessed: 8, coverage: 'partial' }), '3/8 probed sites · partial');
    assert.equal(detail({ bleeding_sites: 3, sites_assessed: 12, coverage: 'complete' }), '3/12 probed sites');
  });
});

describe('perio trend', () => {
  it('spreads the points across the width, scaled to the ceiling, and skips missing values', () => {
    assert.equal(sparkPoints([0, 5, 10], 100, 20, 10), '0,20 50,10 100,0');
    assert.equal(sparkPoints([4, null, 8], 100, 20, 8), '0,10 100,0');
    assert.equal(sparkPoints([3], 100, 20, 6), '50,10');
    assert.equal(sparkPoints([], 100, 20, 6), '');
  });
});

describe('perio facts line', () => {
  const facts = (...exams: Partial<SummaryPerioExamPayload>[]) => perioFacts(summaryFigures(exams.map(exam)));

  it('writes mobility and furcation in digits with their teeth and sites, and the stage in roman numerals', () => {
    assert.equal(
      facts({
        exam_on: '2026-10-21',
        worst_mobility: 2,
        mobility_teeth: [30, 31],
        worst_furcation: 3,
        furcation_sites: [{ tooth: 19, site: 'L' }],
        stage: 3,
        grade: 'B',
      }),
      'Mobility 2 · #30, #31 · Furcation 3 · #19 L · Stage III · Grade B',
    );
  });

  it('leaves out every fragment that has no fact', () => {
    assert.equal(facts({ worst_mobility: 1, mobility_teeth: [14] }), 'Mobility 1 · #14');
    assert.equal(facts({ worst_furcation: 2, furcation_sites: [{ tooth: 2, site: 'ML' }, { tooth: 3, site: 'DL' }] }), 'Furcation 2 · #2 ML, #3 DL');
    assert.equal(facts({ stage: 4, grade: 'C' }), 'Stage IV · Grade C');
  });

  it('is absent when nothing is recorded', () => {
    assert.equal(facts({}), null);
    assert.equal(perioFacts([]), null);
  });

  it('takes the stage from the newest exam that has one and shows its date only when it is not the latest exam', () => {
    assert.equal(
      facts({ id: 'now', exam_on: '2026-10-21' }, { id: 'mid', exam_on: '2026-07-03', stage: 2, grade: 'A' }, { id: 'old', exam_on: '2026-02-14', stage: 1, grade: 'C' }),
      'Stage II · Grade A (2026-07-03)',
    );
    assert.equal(
      facts({ id: 'now', exam_on: '2026-10-21', stage: 3, grade: 'B' }, { id: 'old', exam_on: '2026-02-14', stage: 1, grade: 'C' }),
      'Stage III · Grade B',
    );
  });

  it('reads mobility and furcation from the latest exam only', () => {
    assert.equal(facts({ id: 'now', exam_on: '2026-10-21' }, { id: 'old', exam_on: '2026-02-14', worst_mobility: 3, mobility_teeth: [8] }), null);
  });

  it('names the four stages', () => {
    assert.deepEqual([1, 2, 3, 4].map(romanStage), ['I', 'II', 'III', 'IV']);
  });
});
