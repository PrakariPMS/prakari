import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ChartSummaryPayload, SummaryCoveragePayload, SummaryPlanItemPayload } from '../api/types.ts';
import { dollars } from './banner.ts';
import { ANNUAL_MAX_LABEL, BOOK_LABEL, GLANCE_TITLE, NONE_BOOKED, atAGlance, glanceRecall } from './glance.ts';

const TODAY = '2026-11-11';
const VIEW = 'schedule.view';
const BOOK = 'schedule.book';
const BOTH = [VIEW, BOOK];

function summary(overrides: Partial<ChartSummaryPayload> = {}): ChartSummaryPayload {
  return {
    identity: {
      birth_date: null,
      preferred_name: null,
      sex: null,
      language: null,
      interpreter_needed: false,
      provider_of_record: null,
      responsible_party: null,
    },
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

function planItem(overrides: Partial<SummaryPlanItemPayload>): SummaryPlanItemPayload {
  return {
    plan_item_id: overrides.plan_item_id ?? 'item',
    code: 'D1110',
    label: 'Prophylaxis',
    phase: 1,
    fee_cents: 10000,
    status: 'proposed',
    decision: null,
    estimate: null,
    estimate_basis: null,
    allowed_actions: [],
    completed_on: null,
    specialist_completed_on: null,
    specialist_completed_by: null,
    target: '3',
    alternative_to: null,
    longevity_note: null,
    counted: true,
    ...overrides,
  };
}

function decided(decision: string): SummaryPlanItemPayload['decision'] {
  return { decision, reason: null, follow_up_on: null, decided_on: '2026-11-01' };
}

function coverage(overrides: Partial<SummaryCoveragePayload>): SummaryCoveragePayload {
  return {
    plan_name: 'PPO',
    carrier: 'Cigna',
    ordinal: 'primary',
    annual_max_kind: 'amount',
    annual_max_cents: 150000,
    deductible_kind: 'unknown',
    deductible_cents: null,
    ...overrides,
  };
}

function figure(model: ReturnType<typeof atAGlance>, key: string) {
  const found = model.figures.find((item) => item.key === key);
  assert.ok(found);
  return found;
}

describe('at a glance', () => {
  it('names the card and lays the four figures out in a fixed order', () => {
    const model = atAGlance(summary(), BOTH, TODAY);
    assert.equal(GLANCE_TITLE, 'At a glance');
    assert.equal(NONE_BOOKED, 'None booked');
    assert.equal(BOOK_LABEL, 'Book');
    assert.equal(ANNUAL_MAX_LABEL, 'Annual max');
    assert.deepEqual(
      model.figures.map((item) => [item.key, item.label]),
      [
        ['balance', 'Balance'],
        ['annual-max', 'Annual max'],
        ['unaccepted', 'Unaccepted'],
        ['next-visit', 'Next visit'],
      ],
    );
  });

  it('shows the balance even at zero or below, with only the non-zero parts in the detail and every part in the title', () => {
    const held = atAGlance(
      summary({
        money: { balance_cents: 121750, patient_due_cents: 15000, insurance_pending_cents: 73250, write_off_pending_cents: 33500 },
      }),
      [],
      TODAY,
    );
    const balance = figure(held, 'balance');
    assert.equal(balance.value, '$1,217.50');
    assert.equal(balance.detail, 'due $150 · awaiting ins. $732.50 · write-off pending $335');
    assert.equal(balance.title, 'Balance $1,217.50 · due $150 · ins. pending $732.50 · write-off pending $335');
    assert.equal(balance.quiet, false);
    const named = [...(balance.title ?? '').matchAll(/-?\$([0-9,]+)(?:\.(\d{2}))?/g)].map((match) => {
      const whole = Number(match[1].replaceAll(',', ''));
      const cents = match[2] === undefined ? 0 : Number(match[2]);
      const amount = whole * 100 + cents;
      return match[0].startsWith('-') ? -amount : amount;
    });
    assert.deepEqual(named, [121750, 15000, 73250, 33500]);
    assert.equal(named[1] + named[2] + named[3], named[0]);
    const classic = figure(
      atAGlance(
        summary({ money: { balance_cents: 106750, patient_due_cents: 0, insurance_pending_cents: 73250, write_off_pending_cents: 33500 } }),
        [],
        TODAY,
      ),
      'balance',
    );
    assert.equal(classic.value, '$1,067.50');
    assert.equal(classic.detail, 'awaiting ins. $732.50 · write-off pending $335');
    assert.equal(classic.title, 'Balance $1,067.50 · due $0 · ins. pending $732.50 · write-off pending $335');

    const zero = figure(
      atAGlance(summary({ money: { balance_cents: 0, patient_due_cents: 0, insurance_pending_cents: 0, write_off_pending_cents: 0 } }), [], TODAY),
      'balance',
    );
    assert.equal(zero.value, '$0');
    assert.equal(zero.detail, '');
    assert.equal(zero.title, 'Balance $0 · due $0 · ins. pending $0');

    const credit = figure(
      atAGlance(summary({ money: { balance_cents: -2000, patient_due_cents: 0, insurance_pending_cents: 0, write_off_pending_cents: 0 } }), [], TODAY),
      'balance',
    );
    assert.equal(credit.value, '-$20');
    assert.equal(credit.detail, '');
  });

  it('balance figure is blank when money is withheld and still shows when the section is present with an empty permission list', () => {
    const withheld = figure(atAGlance(summary({ money: null }), ['money.view_ledger'], TODAY), 'balance');
    assert.equal(withheld.value, '');
    assert.equal(withheld.detail, '');
    assert.equal(withheld.title, undefined);
    const present = figure(
      atAGlance(summary({ money: { balance_cents: 29500, patient_due_cents: 0, insurance_pending_cents: 29500, write_off_pending_cents: 0 } }), [], TODAY),
      'balance',
    );
    assert.equal(present.value, dollars(29500));
    assert.equal(present.detail, 'awaiting ins. $295');
    assert.equal(present.title, 'Balance $295 · due $0 · ins. pending $295');
  });

  it('shows the primary plan maximum and name, and lists every plan in the title', () => {
    const secondary = coverage({
      plan_name: 'HMO',
      carrier: 'Aetna',
      ordinal: 'secondary',
      annual_max_kind: 'unlimited',
      annual_max_cents: null,
    });
    const primary = coverage({ plan_name: 'PPO', carrier: 'Cigna', ordinal: 'primary', annual_max_cents: 150000 });
    const model = atAGlance(summary({ coverage: [secondary, primary] }), [], TODAY);
    const max = figure(model, 'annual-max');
    assert.equal(max.value, '$1,500');
    assert.equal(max.detail, 'Cigna PPO');
    assert.equal(max.title, 'Aetna HMO · secondary · no annual max; Cigna PPO · primary · max $1,500/yr');
    assert.equal(max.value === dollars(secondary.annual_max_cents ?? 0), false);

    const unlimited = figure(atAGlance(summary({ coverage: [secondary] }), [], TODAY), 'annual-max');
    assert.equal(unlimited.value, 'No annual max');
    assert.equal(unlimited.detail, 'Aetna HMO');

    const unknown = coverage({ annual_max_kind: 'unknown', annual_max_cents: 99000, plan_name: 'DHMO', carrier: 'Guardian' });
    const missing = figure(atAGlance(summary({ coverage: [unknown] }), [], TODAY), 'annual-max');
    assert.equal(missing.value, '');
    assert.equal(missing.detail, 'Guardian DHMO');

    const none = figure(atAGlance(summary({ coverage: [] }), [], TODAY), 'annual-max');
    assert.equal(none.value, '');
    assert.equal(none.detail, '');
    assert.equal(none.title, undefined);
  });

  it('shows the server unaccepted amount and counts only planned and declined items', () => {
    const items = [
      planItem({ plan_item_id: 'planned-a', code: 'D1110', label: 'Prophylaxis', fee_cents: 10000, target: '3' }),
      planItem({ plan_item_id: 'planned-b', code: 'D0120', label: 'Periodic exam', fee_cents: 20000, target: '4' }),
      planItem({ plan_item_id: 'declined', code: 'D2740', label: 'Crown', fee_cents: 30000, target: '14', decision: decided('declined') }),
      planItem({ plan_item_id: 'accepted-decision', code: 'D0150', label: 'Comprehensive exam', fee_cents: 40000, target: '5', decision: decided('accepted') }),
      planItem({ plan_item_id: 'accepted-status', code: 'D0210', label: 'Full mouth series', fee_cents: 80000, target: '6', status: 'accepted' }),
      planItem({ plan_item_id: 'completed', code: 'D1110', label: 'Prophylaxis', fee_cents: 50000, target: '8', completed_on: '2026-10-01' }),
    ];
    const card = figure(atAGlance(summary({ plan: { version_id: 'v1', items, fee_cents: 100, phases: [], unaccepted_cents: 329000 } }), [], TODAY), 'unaccepted');
    assert.equal(card.value, '$3,290');
    assert.equal(card.detail, '3 plan items');
    assert.equal(card.value === dollars(10000 + 20000 + 30000), false);

    const one = figure(
      atAGlance(summary({ plan: { version_id: 'v2', items: [items[0]], fee_cents: 999, phases: [], unaccepted_cents: 10000 } }), [], TODAY),
      'unaccepted',
    );
    assert.equal(one.detail, '1 plan item');

    const acceptedOnly = figure(
      atAGlance(
        summary({ plan: { version_id: 'v3', items: [items[3]], fee_cents: 50, phases: [], unaccepted_cents: 0 } }),
        [],
        TODAY,
      ),
      'unaccepted',
    );
    assert.equal(acceptedOnly.value, '$0');
    assert.equal(acceptedOnly.detail, '0 plan items');

    const absent = figure(atAGlance(summary({ plan: null }), [], TODAY), 'unaccepted');
    assert.equal(absent.value, '');
    assert.equal(absent.detail, '');
  });

  it('leaves the next visit blank when withheld, says None booked when unwithheld and null, and offers Book only when unwithheld, null and bookable', () => {
    const visit = { appointment_id: 'apt-9', office_id: 'office-2', date: '2026-12-01', starts_local: '2026-11-30T14:30:00' };
    const cases: Array<[string, ChartSummaryPayload | null, readonly string[], string, boolean]> = [
      ['withheld with both permissions', summary({ next_visit: null, next_visit_withheld: true }), BOTH, '', false],
      ['withheld with view only', summary({ next_visit: null, next_visit_withheld: true }), [VIEW], '', false],
      ['withheld even with visit present', summary({ next_visit: visit, next_visit_withheld: true }), BOTH, '', false],
      ['view only and nothing booked', summary(), [VIEW], NONE_BOOKED, false],
      ['book only and nothing booked', summary(), [BOOK], NONE_BOOKED, true],
      ['neither permission and nothing booked', summary(), [], NONE_BOOKED, false],
      ['both and nothing booked', summary(), BOTH, NONE_BOOKED, true],
      ['both and a visit', summary({ next_visit: visit }), BOTH, 'Dec 1 · 2:30 PM', false],
      ['no permissions and a visit', summary({ next_visit: visit }), [], 'Dec 1 · 2:30 PM', false],
      ['summary missing', null, BOTH, '', false],
    ];
    assert.deepEqual(
      cases.map(([label, body, held]) => {
        const next = figure(atAGlance(body, held, TODAY), 'next-visit');
        return [label, next.value, next.quiet, atAGlance(body, held, TODAY).book];
      }),
      cases.map(([label, , , value, book]) => [label, value, value === NONE_BOOKED, book]),
    );
    const later = figure(
      atAGlance(
        summary({ next_visit: { appointment_id: 'apt-1', office_id: 'office-1', date: '2027-01-05', starts_local: '2027-01-05T09:00:00' } }),
        BOTH,
        TODAY,
      ),
      'next-visit',
    );
    assert.equal(later.value, 'Jan 5, 2027 · 9:00 AM');
    assert.equal(later.quiet, false);
  });

  it('puts the recall date in the card head and warns only once it is due', () => {
    assert.deepEqual(glanceRecall('2026-12-01', TODAY), { text: 'Recall Dec 1', title: 'Recall due 2026-12-01', warning: false });
    assert.deepEqual(glanceRecall(TODAY, TODAY), { text: 'Recall Nov 11', title: 'Recall due 2026-11-11', warning: true });
    assert.deepEqual(glanceRecall('2027-01-05', TODAY), { text: 'Recall Jan 5, 2027', title: 'Recall due 2027-01-05', warning: false });
    assert.deepEqual(glanceRecall('2025-11-01', TODAY), { text: 'Recall Nov 1, 2025', title: 'Recall due 2025-11-01', warning: true });
    assert.equal(glanceRecall(null, TODAY), null);

    const future = atAGlance(summary({ recall: { last_trigger_date: '2026-06-01', due_date: '2026-12-01' } }), [], TODAY);
    assert.deepEqual(future.recall, { text: 'Recall Dec 1', title: 'Recall due 2026-12-01', warning: false });
    const due = atAGlance(summary({ recall: { last_trigger_date: '2025-11-11', due_date: TODAY } }), [], TODAY);
    assert.equal(due.recall?.warning, true);
    assert.equal(due.recall?.text, 'Recall Nov 11');
    assert.equal(atAGlance(summary({ recall: { last_trigger_date: '2026-06-01', due_date: null } }), BOTH, TODAY).recall, null);
    assert.equal(atAGlance(null, BOTH, TODAY).recall, null);
  });
});
