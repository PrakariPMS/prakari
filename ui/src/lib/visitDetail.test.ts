import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { BasisPayload } from './api/types.ts';
import { planBlock } from './visitDetail.ts';

const SELF_PAY: BasisPayload = {
  kind: 'self_pay',
  note: "No insurance coverage on file for this date; full fee is the patient's.",
};

const ESTIMATE: BasisPayload = {
  kind: 'estimate',
  note: 'Estimated from plan terms.',
};

const NO_COVERAGE: BasisPayload = {
  kind: 'unknown',
  note: 'No coverage on file for this date.',
};

const NO_FEE: BasisPayload = {
  kind: 'unknown',
  note: 'No fee for this code in the fee schedule in use.',
};

const TERMS_UNKNOWN: BasisPayload = {
  kind: 'unknown',
  note: "The plan's deductible, coinsurance or annual max is not on file.",
};

describe('planBlock', () => {
  it('shows self-pay total when uninsured priced items share the visit with unpriced tracking codes', () => {
    const block = planBlock([
      { target: null, code: '6 MRC', label: '6 MRC', fee_cents: null, patient_cents: null, estimate_basis: NO_COVERAGE },
      { target: null, code: 'D1110', label: 'Prophy', fee_cents: 18300, patient_cents: 18300, estimate_basis: SELF_PAY },
      { target: null, code: 'OCS', label: 'Oral Cancer Screening', fee_cents: null, patient_cents: null, estimate_basis: NO_COVERAGE },
      { target: null, code: 'CHART', label: 'Perio Measurements', fee_cents: null, patient_cents: null, estimate_basis: NO_COVERAGE },
      { target: null, code: 'D0274.', label: '4BWX and 2 PA', fee_cents: 10900, patient_cents: 10900, estimate_basis: SELF_PAY },
      { target: null, code: 'D0120', label: 'Periodic Eval', fee_cents: 7400, patient_cents: 7400, estimate_basis: SELF_PAY },
      { target: null, code: 'D0431', label: 'Adjunctive Test', fee_cents: 3000, patient_cents: 3000, estimate_basis: SELF_PAY },
      { target: null, code: 'D1330', label: 'OHI', fee_cents: null, patient_cents: null, estimate_basis: NO_COVERAGE },
      { target: null, code: 'D1999', label: 'Unspecified', fee_cents: 0, patient_cents: 0, estimate_basis: SELF_PAY },
    ]);
    assert.deepEqual(block?.estimate, '$396.00');
    assert.equal(block?.mark, null);
  });

  it('shows estimated total when insured priced items share the visit with unpriced tracking codes', () => {
    const block = planBlock([
      { target: null, code: 'CHART', label: 'Perio Measurements', fee_cents: null, patient_cents: null, estimate_basis: NO_FEE },
      { target: null, code: 'D1110', label: 'Prophy', fee_cents: 18300, patient_cents: 0, estimate_basis: ESTIMATE },
      { target: null, code: 'D0431', label: 'Adjunctive Test', fee_cents: 3000, patient_cents: 1500, estimate_basis: ESTIMATE },
    ]);
    assert.equal(block?.estimate, '$15.00');
    assert.equal(block?.mark?.word, 'est.');
  });

  it('keeps unknown basis when a priced item has an unknown estimate alongside estimated items', () => {
    const block = planBlock([
      { target: null, code: 'D1110', label: 'Prophy', fee_cents: 18300, patient_cents: 0, estimate_basis: ESTIMATE },
      { target: '30', code: 'D2740', label: 'Crown', fee_cents: 120000, patient_cents: null, estimate_basis: TERMS_UNKNOWN },
    ]);
    assert.equal(block?.estimate, null);
    assert.equal(block?.mark?.word, 'unknown');
  });

  it('keeps unknown basis when every item on the visit is unpriced', () => {
    const block = planBlock([
      { target: null, code: 'OCS', label: 'Oral Cancer Screening', fee_cents: null, patient_cents: null, estimate_basis: NO_FEE },
      { target: null, code: 'CHART', label: 'Perio Measurements', fee_cents: null, patient_cents: null, estimate_basis: NO_FEE },
    ]);
    assert.equal(block?.estimate, null);
    assert.equal(block?.mark?.word, 'unknown');
  });

  it('hides estimate and basis mark when estimate_basis is null (withheld)', () => {
    const block = planBlock([
      { target: null, code: 'D1110', label: 'Prophy', fee_cents: 18300, patient_cents: null, estimate_basis: null },
    ]);
    assert.equal(block?.estimate, null);
    assert.equal(block?.mark, null);
  });
});
