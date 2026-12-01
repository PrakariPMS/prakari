import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type {
  ChartSummaryPayload,
  SummaryLabCasePayload,
  SummaryPredeterminationPayload,
  SummaryPredeterminationRequestPayload,
  SummaryPlanItemPayload as SummaryPlanItem,
} from '../api/types.ts';
import {
  NO_NEXT_VISIT,
  declinedNote,
  itemPrice,
  itemState,
  planFooter,
  planPhases,
  predeterminationLine,
  predeterminationRequestLine,
} from './planCard.ts';

function predeterminationRequest(
  overrides: Partial<SummaryPredeterminationRequestPayload>,
): SummaryPredeterminationRequestPayload {
  return {
    id: 'r1',
    carrier: 'Delta',
    plan_name: 'PPO',
    sent_on: '2026-11-11',
    submitted_cents: 485000,
    days_outstanding: 0,
    plan_item_ids: ['a', 'b', 'c'],
    document_count: 1,
    ...overrides,
  };
}

function predetermination(overrides: Partial<SummaryPredeterminationPayload>): SummaryPredeterminationPayload {
  return {
    id: 'p1',
    number: '123456',
    plan_name: 'Delta PPO',
    approved_cents: 94400,
    expires_on: '2027-05-11',
    expired: false,
    plan_item_ids: ['a', 'b'],
    ...overrides,
  };
}

function item(overrides: Partial<SummaryPlanItem>): SummaryPlanItem {
  return {
    plan_item_id: 'i',
    code: 'D2740',
    label: 'Crown',
    phase: 1,
    fee_cents: 118000,
    status: 'proposed',
    decision: null,
    estimate: null,
    estimate_basis: null,
    allowed_actions: ['accept', 'decline'],
    completed_on: null,
    specialist_completed_on: null,
    specialist_completed_by: null,
    target: '14',
    alternative_to: null,
    longevity_note: null,
    counted: true,
    ...overrides,
  };
}

function decided(decision: string): SummaryPlanItem['decision'] {
  return { decision, reason: null, follow_up_on: null, decided_on: '2026-11-11' };
}

function summary(overrides: Partial<ChartSummaryPayload>): ChartSummaryPayload {
  return {
    identity: { birth_date: null, preferred_name: null, sex: null, language: null, interpreter_needed: false, provider_of_record: null, responsible_party: null },
    visit: null,
    visit_withheld: false,
    coverage: [],
    money: null,
    recall: null,
    next_visit: null,
    next_visit_withheld: false,
    perio_exams: [],
    plan: null,
    lab_cases: [],
    outgoing_referrals: [],
    predeterminations: [],
    predetermination_requests: [],
    conditions: [],
    ...overrides,
  };
}

const TODAY = '2026-11-11';

function shown(items: SummaryPlanItem[]) {
  const order = [...new Set(items.map((row) => row.phase))].sort((left, right) => left - right);
  return planPhases({
    items,
    phases: order.map((phase) => ({
      phase,
      fee_cents: items.filter((row) => row.phase === phase).reduce((sum, row) => sum + (row.fee_cents ?? 0), 0),
      target_on: null,
      writeoff_cents: null,
      insurer_cents: null,
      patient_cents: null,
    })),
  });
}

function labCase(overrides: Partial<SummaryLabCasePayload>): SummaryLabCasePayload {
  return {
    id: 'l1',
    items: [{ plan_item_id: 'i1', item_text: '#14 D2740 Crown' }],
    lab_id: 'lab-1',
    lab_name: 'Dental Arts',
    provider_name: 'Dr. Naomi Abernathy',
    material: 'Zirconia',
    shade: null,
    impression_on: '2026-11-04',
    impression_method: 'impression',
    stage: 'sent',
    due_on: '2026-11-20',
    sent_on: '2026-11-05',
    at_lab_on: null,
    shipped_on: null,
    received_on: null,
    cost_cents: null,
    invoice_number: null,
    invoiced_on: null,
    fee_cents: null,
    margin_cents: null,
    visit_date: null,
    visit_date_withheld: false,
    seat_visits: [],
    overdue: false,
    allowed_actions: ['acknowledge', 'ship', 'receive', 'invoice', 'link_visit'],
    ...overrides,
  };
}

describe('plan card', () => {
  it('names each item by tooth, code, label and fee, grouped by phase', () => {
    const phases = shown([
      item({ plan_item_id: 'a', phase: 2, target: '30', code: 'D6010', label: 'Implant', fee_cents: 234000 }),
      item({ plan_item_id: 'b' }),
      item({ plan_item_id: 'c', target: null, fee_cents: null, code: 'D1110', label: 'Prophylaxis' }),
      item({ plan_item_id: 'u', target: 'UR', fee_cents: null, code: 'D4341', label: 'Scaling' }),
    ]);
    assert.deepEqual(
      phases.map((phase) => [phase.phase, phase.lines.map((line) => line.text)]),
      [
        [1, ['#14 · D2740 Crown · $1,180', 'D1110 Prophylaxis', 'UR · D4341 Scaling']],
        [2, ['#30 · D6010 Implant · $2,340']],
      ],
    );
  });

  it('labels completion over acceptance, and a decline over a proposed status', () => {
    assert.equal(itemState(item({ completed_on: '2026-11-11', decision: decided('accepted') })), 'completed');
    assert.equal(itemState(item({ decision: decided('declined') })), 'declined');
    assert.equal(itemState(item({ decision: decided('accepted') })), 'accepted');
    assert.equal(itemState(item({ status: 'accepted' })), 'accepted');
    assert.equal(itemState(item({})), 'planned');
    assert.deepEqual(
      shown([
        item({ plan_item_id: 'c', completed_on: '2026-11-11', decision: decided('accepted') }),
        item({ plan_item_id: 'a1', decision: { decision: 'accepted', reason: null, follow_up_on: null, decided_on: '2026-11-09' } }),
        item({ plan_item_id: 'a2', status: 'accepted', decision: null }),
        item({ plan_item_id: 'd', decision: decided('declined') }),
        item({ plan_item_id: 'p' }),
      ])[0].lines.map((line) => line.stateText),
      ['Completed 2026-11-11', 'Accepted Nov 9', 'Accepted', 'Declined', 'Planned'],
    );
  });

  it('marks an estimate with est. and the server note, and leaves the word out of the line', () => {
    const note = "Figured from the plan's one coinsurance rate, its deductible and annual max, after what is on file as used in the benefit year. The payer's EOB decides.";
    const row = item({
      estimate: { writeoff_cents: 0, insurer_cents: 94400, patient_cents: 23600 },
      estimate_basis: { kind: 'estimate', note },
    });
    assert.deepEqual(itemPrice(row), {
      parts: ['$1,180', 'patient $236'],
      mark: { word: 'est.', title: `Estimate: ${note}` },
    });
    const line = shown([row])[0]?.lines[0];
    assert.equal(line?.text, '#14 · D2740 Crown · $1,180 · patient $236');
    assert.equal(line?.text.includes('est.'), false);
    assert.deepEqual(line?.mark, { word: 'est.', title: `Estimate: ${note}` });
  });

  it('reads patient unknown with no figure even when an estimate amount is present', () => {
    const note = 'No fee for this code in the fee schedule in use.';
    const row = item({
      estimate: { writeoff_cents: 9, insurer_cents: 1, patient_cents: 424242 },
      estimate_basis: { kind: 'unknown', note },
    });
    assert.deepEqual(itemPrice(row), {
      parts: ['$1,180'],
      mark: { word: 'unknown', title: `Unknown: ${note}` },
    });
    assert.equal(itemPrice(row).parts.some((part) => part.includes('424242') || part.includes('patient')), false);
    const line = shown([row])[0]?.lines[0];
    assert.equal(line?.text, '#14 · D2740 Crown · $1,180 · patient');
    assert.equal(line?.text.includes('unknown'), false);
    assert.deepEqual(line?.mark, { word: 'unknown', title: `Unknown: ${note}` });
  });

  it('marks an estimate with est. and no patient figure when the estimate amount is null', () => {
    const note = "Figured from the plan's one coinsurance rate.";
    const row = item({ estimate: null, estimate_basis: { kind: 'estimate', note } });
    assert.deepEqual(itemPrice(row), { parts: ['$1,180'], mark: { word: 'est.', title: `Estimate: ${note}` } });
    const line = shown([row])[0]?.lines[0];
    assert.equal(line?.text, '#14 · D2740 Crown · $1,180');
    assert.deepEqual(line?.mark, { word: 'est.', title: `Estimate: ${note}` });
  });

  it('shows the patient figure with no mark when the server sends no basis', () => {
    const row = item({
      estimate: { writeoff_cents: 0, insurer_cents: 94400, patient_cents: 23600 },
      estimate_basis: null,
    });
    assert.deepEqual(itemPrice(row), { parts: ['$1,180', 'patient $236'], mark: null });
    assert.equal(shown([row])[0]?.lines[0]?.mark, null);
  });

  it('marks a from-eob figure with EOB and that note', () => {
    const note = 'The payer stated 8000 cents on the crown.';
    const row = item({
      estimate: { writeoff_cents: 100, insurer_cents: 80000, patient_cents: 25000 },
      estimate_basis: { kind: 'from_eob', note },
    });
    assert.deepEqual(itemPrice(row), {
      parts: ['$1,180', 'patient $250'],
      mark: { word: 'EOB', title: `From EOB: ${note}` },
    });
    assert.notEqual(itemPrice(row).mark?.word, 'est.');
    assert.equal(shown([row])[0]?.lines[0]?.text.includes('EOB'), false);
  });

  it('shows the patient portion after the fee only when the estimate is known', () => {
    const estimate = { writeoff_cents: 0, insurer_cents: 94400, patient_cents: 23600 };
    const lines = shown([item({ plan_item_id: 'a', estimate }), item({ plan_item_id: 'b', estimate: null })])[0].lines;
    assert.deepEqual(
      lines.map((line) => line.text),
      ['#14 · D2740 Crown · $1,180 · patient $236', '#14 · D2740 Crown · $1,180'],
    );
  });

  it('adds a declined line with the day, the reason and the follow-up month, and none to other rows', () => {
    const declined = { decision: 'declined', reason: 'finances', follow_up_on: '2027-03-15', decided_on: '2026-11-11' };
    assert.equal(declinedNote(declined), 'Declined Nov 11 · finances · follow up Mar 2027');
    assert.equal(declinedNote({ ...declined, reason: null, follow_up_on: null }), 'Declined Nov 11');
    assert.equal(declinedNote(decided('accepted')), null);
    assert.equal(declinedNote(null), null);
    const lines = shown([item({ plan_item_id: 'd', decision: declined }), item({ plan_item_id: 'p' })])[0].lines;
    assert.deepEqual(
      lines.map((line) => line.declinedNote),
      ['Declined Nov 11 · finances · follow up Mar 2027', null],
    );
  });

  it('prints each phase heading from the server fee, not from the item fees', () => {
    const items = [
      item({ plan_item_id: 'a', phase: 1, fee_cents: 100 }),
      item({ plan_item_id: 'b', phase: 2, fee_cents: 200 }),
      item({ plan_item_id: 'c', phase: 3, target: '30', code: 'D6010', label: 'Implant', fee_cents: 300 }),
    ];
    const phases = planPhases({
      items,
      phases: [
        { phase: 1, fee_cents: 98000, target_on: null, writeoff_cents: null, insurer_cents: null, patient_cents: null },
        { phase: 2, fee_cents: 118000, target_on: null, writeoff_cents: null, insurer_cents: null, patient_cents: null },
        { phase: 3, fee_cents: 269000, target_on: null, writeoff_cents: null, insurer_cents: null, patient_cents: null },
      ],
    });
    assert.deepEqual(
      phases.map((phase) => phase.heading),
      ['Phase 1 · $980', 'Phase 2 · $1,180', 'Phase 3 · $2,690'],
    );
    assert.deepEqual(
      phases.map((phase) => phase.lines.map((line) => line.text)),
      [['#14 · D2740 Crown · $1'], ['#14 · D2740 Crown · $2'], ['#30 · D6010 Implant · $3']],
    );
  });

  it('closes with the case total beside the unaccepted amount, each lab case line and the next visit', () => {
    const lines = planFooter(
      summary({
        plan: { version_id: 'v', items: [item({ fee_cents: 100 })], fee_cents: 485000, phases: [], max_note: null, unaccepted_cents: 460500 },
        lab_cases: [labCase({ visit_date: '2026-11-20' })],
        next_visit: { appointment_id: 'a', office_id: 'o', date: '2026-11-20', starts_local: '2026-11-20T14:00:00' },
      }),
      TODAY,
    );
    assert.deepEqual(lines, [
      { key: 'unaccepted', text: 'Total $4,850 · Accepted $0 · Deferred $0 · Unaccepted $4,605', warning: false },
      { key: 'l1', text: 'Lab · #14 D2740 Crown · Dental Arts · due Nov 20 · Sent', warning: false },
      { key: 'next-visit', text: 'Next visit 2026-11-20 14:00', warning: false },
    ]);
    assert.deepEqual(planFooter(summary({}), TODAY), [{ key: 'next-visit', text: NO_NEXT_VISIT, warning: false }]);
  });

  it('sums accepted items and deferred declines with follow-up dates separately from declines without follow-up and completed items', () => {
    const items = [
      item({ plan_item_id: 'a1', phase: 1, fee_cents: 48000, decision: decided('accepted') }),
      item({ plan_item_id: 'a2', phase: 2, fee_cents: 145000, status: 'accepted', decision: null }),
      item({ plan_item_id: 'a3', phase: 2, fee_cents: null, decision: decided('accepted') }),
      item({
        plan_item_id: 'def1',
        phase: 3,
        fee_cents: 21000,
        decision: { decision: 'declined', reason: 'budget', follow_up_on: '2027-06-15', decided_on: '2026-11-11' },
      }),
      item({
        plan_item_id: 'def2',
        phase: 3,
        fee_cents: 73250,
        decision: { decision: 'declined', reason: null, follow_up_on: '2027-07-01', decided_on: '2026-11-11' },
      }),
      item({
        plan_item_id: 'dec-no-followup',
        phase: 3,
        fee_cents: 35000,
        decision: { decision: 'declined', reason: 'no', follow_up_on: null, decided_on: '2026-11-11' },
      }),
      item({ plan_item_id: 'planned', phase: 1, fee_cents: 29500 }),
      item({ plan_item_id: 'done', phase: 1, fee_cents: 98000, completed_on: '2026-11-10', decision: decided('accepted') }),
    ];
    const lines = planFooter(
      summary({
        plan: { version_id: 'v', items, fee_cents: 485000, phases: [], max_note: null, unaccepted_cents: 158750 },
        next_visit_withheld: true,
      }),
      TODAY,
    );
    assert.deepEqual(lines, [
      { key: 'unaccepted', text: 'Total $4,850 · Accepted $1,930 · Deferred $942.50 · Unaccepted $1,587.50', warning: false },
    ]);
  });

  it('prints a lab case with no visit date without the word null', () => {
    const lines = planFooter(summary({ lab_cases: [labCase({ visit_date: null })], next_visit_withheld: true }), TODAY);
    assert.deepEqual(lines, [{ key: 'l1', text: 'Lab · #14 D2740 Crown · Dental Arts · due Nov 20 · Sent', warning: false }]);
  });

  it('hides the next visit line when next_visit_withheld is true and shows No next visit booked when not withheld and null', () => {
    assert.deepEqual(planFooter(summary({ next_visit: null, next_visit_withheld: true }), TODAY), []);
    assert.deepEqual(
      planFooter(
        summary({
          next_visit: { appointment_id: 'a', office_id: 'o', date: '2026-11-20', starts_local: '2026-11-20T14:00:00' },
          next_visit_withheld: true,
        }),
        TODAY,
      ),
      [],
    );
    assert.deepEqual(planFooter(summary({ next_visit: null, next_visit_withheld: false }), TODAY), [
      { key: 'next-visit', text: NO_NEXT_VISIT, warning: false },
    ]);
  });

  it('keys the lab lines on the case, so two lines with the same text do not collide', () => {
    const lines = planFooter(
      summary({ lab_cases: [labCase({ id: 'a' }), labCase({ id: 'b', sent_on: '2026-11-06' })], next_visit_withheld: true }),
      TODAY,
    );
    assert.equal(lines[0]?.text, lines[1]?.text);
    assert.equal(new Set(lines.map((line) => line.key)).size, 2);
  });

  it('keeps the lab lines when the next visit is withheld', () => {
    const lines = planFooter(summary({ lab_cases: [labCase({})], next_visit_withheld: true }), TODAY);
    assert.equal(lines.length, 1);
  });

  it('reads a live predetermination as number, item count, approved amount and expiry with the year when it is not this year', () => {
    const row = predetermination({});
    assert.deepEqual(predeterminationLine(row, TODAY), {
      key: 'predetermination-p1',
      text: 'Predetermination 123456 · 2 items · approved $944 · expires May 11, 2027',
      warning: false,
    });
    assert.equal(
      predeterminationLine({ ...row, plan_item_ids: ['a'], approved_cents: 94450, expires_on: '2026-12-02' }, TODAY).text,
      'Predetermination 123456 · 1 item · approved $944.50 · expires Dec 2',
    );
  });

  it('turns an expired predetermination into a warning line without the amount', () => {
    assert.deepEqual(predeterminationLine(predetermination({ expired: true, expires_on: '2026-10-01' }), TODAY), {
      key: 'predetermination-p1',
      text: 'Predetermination 123456 expired Oct 1',
      warning: true,
    });
  });

  it('puts the predetermination lines after the lab lines and before the next visit, keyed on the predetermination id', () => {
    const lines = planFooter(
      summary({
        lab_cases: [labCase({})],
        predeterminations: [predetermination({ id: 'p1' }), predetermination({ id: 'p2' })],
      }),
      TODAY,
    );
    assert.deepEqual(
      lines.map((line) => line.key),
      ['l1', 'predetermination-p1', 'predetermination-p2', 'next-visit'],
    );
  });

  it('formats an outstanding predetermination request with carrier, plan, submitted amount, sent date, attachment count and days outstanding', () => {
    assert.deepEqual(predeterminationRequestLine(predeterminationRequest({}), TODAY), {
      key: 'predetermination-request-r1',
      text: 'Awaiting predetermination · Delta PPO · $4850.00 · Sent Nov 11 · 1 attachment · 0 days',
      warning: false,
      testId: 'plan-predet-request',
    });
    assert.equal(
      predeterminationRequestLine(
        predeterminationRequest({
          carrier: 'Aetna',
          plan_name: 'Select',
          submitted_cents: 135050,
          sent_on: '2026-11-10',
          document_count: 2,
          days_outstanding: 1,
        }),
        TODAY,
      ).text,
      'Awaiting predetermination · Aetna Select · $1350.50 · Sent Nov 10 · 2 attachments · 1 day',
    );
    assert.equal(
      predeterminationRequestLine(
        predeterminationRequest({
          sent_on: '2025-12-28',
          document_count: 0,
          days_outstanding: 14,
        }),
        TODAY,
      ).text,
      'Awaiting predetermination · Delta PPO · $4850.00 · Sent Dec 28, 2025 · 14 days',
    );
  });

  it('places predetermination request lines after lab lines and before predetermination responses and next visit', () => {
    const lines = planFooter(
      summary({
        lab_cases: [labCase({})],
        predetermination_requests: [predeterminationRequest({ id: 'r1' }), predeterminationRequest({ id: 'r2' })],
        predeterminations: [predetermination({ id: 'p1' })],
      }),
      TODAY,
    );
    assert.deepEqual(
      lines.map((line) => [line.key, line.testId]),
      [
        ['l1', undefined],
        ['predetermination-request-r1', 'plan-predet-request'],
        ['predetermination-request-r2', 'plan-predet-request'],
        ['predetermination-p1', undefined],
        ['next-visit', undefined],
      ],
    );
  });
});
