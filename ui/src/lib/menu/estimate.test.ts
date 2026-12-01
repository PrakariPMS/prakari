import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { EstimateCoveragePayload } from '../api/types.ts';
import {
  coverageLine,
  coverageVerificationLabel,
  estimateBasisNotes,
  hasUnconfirmedCoverage,
  procedureLabel,
} from './estimate.ts';

const baseCoverage: EstimateCoveragePayload = {
  coverage_id: 'cov-1',
  ordinal: 'primary',
  carrier_name: 'Delta Dental',
  plan_name: 'PPO 50',
  member_id: 'MB-10',
  in_network: true,
  verified_on: null,
  verification_outcome: null,
  annual_max_source: null,
  annual_max_source_detail: null,
  annual_max_used_cents: null,
  annual_max_remaining_cents: null,
  family_annual_max_cents: null,
  family_annual_max_used_cents: null,
  family_annual_max_remaining_cents: null,
};

describe('estimate helpers', () => {
  it('prefixes numeric tooth targets with hash and leaves region or empty targets plain', () => {
    assert.equal(procedureLabel({ code: 'DEMO-CRN', target: '14', label: 'Crown' }), 'DEMO-CRN · #14 · Crown');
    assert.equal(procedureLabel({ code: 'DEMO-SCAL', target: 'upper_right', label: 'Scaling and root planing' }), 'DEMO-SCAL · upper_right · Scaling and root planing');
    assert.equal(procedureLabel({ code: 'DEMO-BLD', target: null, label: 'Core buildup' }), 'DEMO-BLD · Core buildup');
    assert.equal(procedureLabel({ code: 'DEMO-BLD', target: '', label: 'Core buildup' }), 'DEMO-BLD · Core buildup');
  });

  it('formats coverage verification status and flags unconfirmed active coverages', () => {
    assert.equal(coverageVerificationLabel(baseCoverage), 'Not verified');
    assert.equal(
      coverageLine(baseCoverage),
      'Primary · Delta Dental · PPO 50 · Member MB-10 · Not verified',
    );
    const confirmed: EstimateCoveragePayload = {
      ...baseCoverage,
      verified_on: '2026-11-02',
      verification_outcome: 'benefits_confirmed',
    };
    const unconfirmed: EstimateCoveragePayload = {
      ...baseCoverage,
      coverage_id: 'cov-2',
      ordinal: 'secondary',
      member_id: null,
      verified_on: '2026-11-01',
      verification_outcome: 'benefits_not_confirmed',
    };
    assert.equal(
      coverageLine(confirmed),
      'Primary · Delta Dental · PPO 50 · Member MB-10 · Verified 2026-11-02',
    );
    assert.equal(
      coverageLine(unconfirmed),
      'Secondary · Delta Dental · PPO 50 · Benefits not confirmed (2026-11-01)',
    );
    assert.equal(
      coverageLine({ ...baseCoverage, in_network: false }),
      'Primary · Delta Dental · PPO 50 · Member MB-10 · Out of network · Not verified',
    );
    assert.equal(hasUnconfirmedCoverage([]), false);
    assert.equal(hasUnconfirmedCoverage([confirmed]), false);
    assert.equal(hasUnconfirmedCoverage([baseCoverage]), true);
    assert.equal(hasUnconfirmedCoverage([confirmed, unconfirmed]), true);
  });

  it('deduplicates non-null line basis notes in order of appearance', () => {
    assert.deepEqual(
      estimateBasisNotes([
        { basis: null },
        { basis: { kind: 'estimate', note: 'Figured from plan terms.' } },
        { basis: { kind: 'estimate', note: 'Figured from plan terms.' } },
        { basis: { kind: 'unknown', note: 'No allowed fee for this code.' } },
      ]),
      ['Figured from plan terms.', 'No allowed fee for this code.'],
    );
  });
});
