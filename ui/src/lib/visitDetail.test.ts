import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  ageYears,
  alertPills,
  balanceText,
  identityLine,
  labText,
  patientEstimateCents,
  patientEstimateText,
  planBlock,
  visitProvider,
} from './visitDetail.ts';

const BOOK = '2026-11-17';
const BIRTH = '1988-11-17';
const DAY_BEFORE = '1988-11-18';

describe('visit detail lines', () => {
  it('counts whole years from the birth date to the book date and keeps the year on the birthday', () => {
    assert.equal(ageYears(BIRTH, BOOK), 38);
    assert.equal(ageYears(DAY_BEFORE, BOOK), 37);
    assert.equal(identityLine({ birth_date: BIRTH, chart_number: 'C-1001', plan_name: 'PPO' }, BOOK), '38 y · DOB 1988-11-17 · C-1001 · PPO');
  });

  it('omits a null birth date, plan and empty chart number and keeps the no-chart sentence', () => {
    assert.equal(identityLine({ birth_date: null, chart_number: 'C-1001', plan_name: null }, BOOK), 'C-1001');
    assert.equal(identityLine({ birth_date: null, chart_number: null, plan_name: null }, BOOK), 'No chart number');
    assert.equal(identityLine({ birth_date: BIRTH, chart_number: '', plan_name: null }, BOOK), '38 y · DOB 1988-11-17');
    assert.equal(identityLine({ birth_date: BIRTH, chart_number: null, plan_name: 'PPO' }, BOOK), '38 y · DOB 1988-11-17 · No chart number · PPO');
    assert.equal(identityLine({ birth_date: null, chart_number: '', plan_name: '' }, BOOK), '');
  });

  it('formats the balance in cents as dollars with two decimals and a leading minus', () => {
    assert.equal(balanceText(29500), 'Balance $295.00');
    assert.equal(balanceText(0), 'Balance $0.00');
    assert.equal(balanceText(-1250), 'Balance -$12.50');
  });

  it('reads Lab received for a received case and leaves the due date off', () => {
    assert.equal(labText({ stage: 'received', overdue: false, due_on: '2026-12-07' }, BOOK), 'Lab received');
    assert.equal(labText({ stage: 'received', overdue: true, due_on: '2026-12-07' }, BOOK), 'Lab received');
    assert.equal(labText({ stage: 'received', overdue: false, due_on: null }, BOOK), 'Lab received');
  });

  it('reads Lab sent with the due month and day when the case is out and not overdue', () => {
    assert.equal(labText({ stage: 'sent', overdue: false, due_on: '2026-12-07' }, BOOK), 'Lab sent · due Dec 7');
    assert.equal(labText({ stage: 'sent', overdue: false, due_on: null }, BOOK), 'Lab sent');
  });

  it('reads Lab at lab and Lab shipped with the due month and day when the case is out and not overdue', () => {
    assert.equal(labText({ stage: 'at_lab', overdue: false, due_on: '2026-12-07' }, BOOK), 'Lab at lab · due Dec 7');
    assert.equal(labText({ stage: 'at_lab', overdue: false, due_on: null }, BOOK), 'Lab at lab');
    assert.equal(labText({ stage: 'shipped', overdue: false, due_on: '2026-12-07' }, BOOK), 'Lab shipped · due Dec 7');
    assert.equal(labText({ stage: 'shipped', overdue: false, due_on: null }, BOOK), 'Lab shipped');
  });

  it('reads Lab not back with the items, lab contact and due date when overdue', () => {
    assert.equal(labText({ stage: 'sent', overdue: true, due_on: '2026-12-07' }, BOOK), 'Lab not back · due Dec 7');
    assert.equal(labText({ stage: 'sent', overdue: true, due_on: null }, BOOK), 'Lab not back');
    assert.equal(
      labText(
        {
          stage: 'shipped',
          overdue: true,
          due_on: '2026-12-03',
          items_text: '#12 #13 #14',
          lab_name: 'Dental Arts',
          lab_phone: '312-555-0142',
        },
        BOOK,
      ),
      'Lab not back · #12 #13 #14 · Dental Arts 312-555-0142 · due Dec 3',
    );
    assert.equal(
      labText(
        {
          stage: 'shipped',
          overdue: true,
          due_on: '2026-12-03',
          items_text: '#14',
          lab_name: 'Dental Arts',
          lab_phone: null,
        },
        BOOK,
      ),
      'Lab not back · #14 · Dental Arts · due Dec 3',
    );
  });

  it('prints the year when the due date is in another year than the book date', () => {
    assert.equal(labText({ stage: 'sent', overdue: false, due_on: '2027-01-15' }, BOOK), 'Lab sent · due Jan 15, 2027');
    assert.equal(labText({ stage: 'sent', overdue: true, due_on: '2027-01-15' }, BOOK), 'Lab not back · due Jan 15, 2027');
  });

  it('names an unknown stage and appends the due date only when one is present', () => {
    assert.equal(labText({ stage: 'ready', overdue: false, due_on: null }, BOOK), 'Lab ready');
    assert.equal(labText({ stage: 'ready', overdue: false, due_on: '2026-12-07' }, BOOK), 'Lab ready · due Dec 7');
  });

  it('shows one pill per alert and the generic medical alert only when the list is empty', () => {
    assert.deepEqual(alertPills(['Penicillin · Rash', 'Premed · Amoxicillin 2 g, 1 hour before'], true), [
      'Penicillin · Rash',
      'Premed · Amoxicillin 2 g, 1 hour before',
    ]);
    assert.deepEqual(alertPills([], true), ['Medical alert']);
    assert.deepEqual(alertPills([], false), []);
  });
});

const CROWN_NOTE = "Figured from the plan's one coinsurance rate for the porcelain crown.";
const FILLING_NOTE = "Figured from the plan's one coinsurance rate for the resin filling.";
const NO_FEE_NOTE = 'No fee for this code in the fee schedule in use.';
const CROWN_EOB = 'The payer stated 8000 cents on the crown.';
const FILLING_EOB = 'The payer stated 4000 cents on the filling.';

const crown = {
  target: '14',
  code: 'T8114',
  label: 'Porcelain crown',
  fee_cents: 12345,
  patient_cents: 2000,
};
const filling = {
  target: '3',
  code: 'T7203',
  label: 'Resin filling',
  fee_cents: 67890,
  patient_cents: 500,
};

describe('planned items on the visit', () => {
  it('hides the block when the visit has no items', () => {
    assert.equal(planBlock([]), null);
  });

  it('sums the patient amounts into the figure and keeps a zero sum', () => {
    assert.deepEqual(
      planBlock([
        { ...crown, estimate_basis: { kind: 'estimate', note: CROWN_NOTE } },
        { ...filling, estimate_basis: { kind: 'estimate', note: FILLING_NOTE } },
      ]),
      {
        lines: ['#14 · T8114 · Porcelain crown · $123.45', '#3 · T7203 · Resin filling · $678.90'],
        estimate: '$25.00',
        mark: { word: 'est.', title: `Estimate: ${CROWN_NOTE}` },
      },
    );
    assert.notEqual(CROWN_NOTE, FILLING_NOTE);
    const basis = { kind: 'estimate', note: CROWN_NOTE } as const;
    assert.equal(
      patientEstimateCents([
        { patient_cents: 0, estimate_basis: basis },
        { patient_cents: 0, estimate_basis: basis },
      ]),
      0,
    );
    assert.equal(patientEstimateText(0), '$0.00');
    assert.equal(patientEstimateText(-1250), '-$12.50');
  });

  it('lists each item and hides the estimate when every patient amount is unknown', () => {
    assert.deepEqual(
      planBlock([
        { target: null, code: 'T9444', label: 'Bitewing series', fee_cents: 4400, patient_cents: null, estimate_basis: null },
        { target: 'UL', code: 'T7203', label: 'Resin filling', fee_cents: null, patient_cents: null, estimate_basis: null },
      ]),
      {
        lines: ['T9444 · Bitewing series · $44.00', 'UL · T7203 · Resin filling'],
        estimate: null,
        mark: null,
      },
    );
  });

  it('hides the summed figure when every basis is null even if patient amounts are present', () => {
    assert.deepEqual(planBlock([{ ...crown, estimate_basis: null }, { ...filling, estimate_basis: null }]), {
      lines: ['#14 · T8114 · Porcelain crown · $123.45', '#3 · T7203 · Resin filling · $678.90'],
      estimate: null,
      mark: null,
    });
  });

  it('shows unknown and no figure when a later item is unknown, using that item note', () => {
    assert.deepEqual(
      planBlock([
        { ...crown, estimate_basis: { kind: 'estimate', note: CROWN_NOTE } },
        { ...filling, patient_cents: 500, estimate_basis: { kind: 'unknown', note: NO_FEE_NOTE } },
      ]),
      {
        lines: ['#14 · T8114 · Porcelain crown · $123.45', '#3 · T7203 · Resin filling · $678.90'],
        estimate: null,
        mark: { word: 'unknown', title: `Unknown: ${NO_FEE_NOTE}` },
      },
    );
  });

  it('sums only the items whose basis is present, since a null basis means the server withheld the figure', () => {
    assert.deepEqual(
      planBlock([
        { ...crown, estimate_basis: null },
        { ...filling, estimate_basis: { kind: 'estimate', note: FILLING_NOTE } },
      ]),
      {
        lines: ['#14 · T8114 · Porcelain crown · $123.45', '#3 · T7203 · Resin filling · $678.90'],
        estimate: '$5.00',
        mark: { word: 'est.', title: `Estimate: ${FILLING_NOTE}` },
      },
    );
  });

  it('marks a visit of from-eob items with EOB and the first note, and prefers est. when one item is only an estimate', () => {
    assert.deepEqual(
      planBlock([
        { ...crown, estimate_basis: { kind: 'from_eob', note: CROWN_EOB } },
        { ...filling, estimate_basis: { kind: 'from_eob', note: FILLING_EOB } },
      ]),
      {
        lines: ['#14 · T8114 · Porcelain crown · $123.45', '#3 · T7203 · Resin filling · $678.90'],
        estimate: '$25.00',
        mark: { word: 'EOB', title: `From EOB: ${CROWN_EOB}` },
      },
    );
    assert.deepEqual(
      planBlock([
        { ...crown, patient_cents: 2000, estimate_basis: { kind: 'from_eob', note: CROWN_EOB } },
        { ...filling, patient_cents: 500, estimate_basis: { kind: 'estimate', note: FILLING_NOTE } },
      ]).mark,
      { word: 'est.', title: `Estimate: ${FILLING_NOTE}` },
    );
    assert.equal(
      planBlock([
        { ...crown, estimate_basis: { kind: 'from_eob', note: CROWN_EOB } },
        { ...filling, estimate_basis: { kind: 'estimate', note: FILLING_NOTE } },
      ]).estimate,
      '$25.00',
    );
  });

  it('shows unknown and no figure for a single unknown item that carries a patient amount', () => {
    assert.deepEqual(planBlock([{ ...crown, patient_cents: 2000, estimate_basis: { kind: 'unknown', note: NO_FEE_NOTE } }]), {
      lines: ['#14 · T8114 · Porcelain crown · $123.45'],
      estimate: null,
      mark: { word: 'unknown', title: `Unknown: ${NO_FEE_NOTE}` },
    });
  });

  it('shows unknown, not est., when the unknown item has a null patient amount beside an estimate with one', () => {
    assert.deepEqual(
      planBlock([
        { ...crown, patient_cents: null, estimate_basis: { kind: 'unknown', note: NO_FEE_NOTE } },
        { ...filling, estimate_basis: { kind: 'estimate', note: FILLING_NOTE } },
      ]).mark,
      { word: 'unknown', title: `Unknown: ${NO_FEE_NOTE}` },
    );
  });

  it('keeps the est. mark when every patient amount on an estimate is null', () => {
    assert.deepEqual(
      planBlock([{ ...crown, patient_cents: null, estimate_basis: { kind: 'estimate', note: CROWN_NOTE } }]),
      {
        lines: ['#14 · T8114 · Porcelain crown · $123.45'],
        estimate: null,
        mark: { word: 'est.', title: `Estimate: ${CROWN_NOTE}` },
      },
    );
  });
});

describe('visit provider', () => {
  it('names the dentists and leaves the hygienist out while a dentist is reserved', () => {
    assert.equal(
      visitProvider([
        { role: 'hygienist', provider_name: 'Mei Tanaka' },
        { role: 'dentist', provider_name: 'Dr. Naomi Abernathy' },
        { role: 'dentist', provider_name: 'Dr. Naomi Abernathy' },
        { role: 'dentist', provider_name: 'Dr. Luis Ortega' },
      ]),
      'Dr. Naomi Abernathy, Dr. Luis Ortega',
    );
    assert.equal(visitProvider([{ role: 'hygienist', provider_name: 'Mei Tanaka' }]), 'Mei Tanaka');
    assert.equal(visitProvider([]), '');
  });
});
