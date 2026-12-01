import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { SummaryLabCasePayload } from '../api/types.ts';
import { labLines } from './labCase.ts';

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
    visit_date: '2026-11-18',
    visit_date_withheld: false,
    seat_visits: [],
    overdue: false,
    allowed_actions: ['acknowledge', 'ship', 'receive', 'invoice', 'link_visit'],
    ...overrides,
  };
}

const TODAY = '2026-11-11';
const KEY = 'l1';

describe('lab case lines', () => {
  it('reads a case in the lab as the item, the lab, the due day and Sent', () => {
    assert.deepEqual(labLines([labCase({})], TODAY), [
      { key: KEY, text: 'Lab · #14 D2740 Crown · Dental Arts · due Nov 20 · Sent', warning: false },
    ]);
  });

  it('reads a received case as the day it came back and the item', () => {
    const received = labCase({ stage: 'received', received_on: '2026-11-18' });
    assert.deepEqual(labLines([received], TODAY), [{ key: 'l1', text: 'Lab back Nov 18 · #14 D2740 Crown', warning: false }]);
  });

  it('reads an overdue case as a warning with the item and the due day and no lab name', () => {
    assert.deepEqual(labLines([labCase({ due_on: '2026-11-11', overdue: true })], TODAY), [
      { key: 'l1', text: 'Lab not back · #14 D2740 Crown · due Nov 11', warning: true },
    ]);
  });

  it('draws the same line whether or not the case has a visit date', () => {
    assert.deepEqual(labLines([labCase({ visit_date: null })], TODAY), labLines([labCase({ visit_date: '2026-11-18' })], TODAY));
    assert.equal(labLines([labCase({ visit_date: null })], TODAY)[0]?.text.includes('null'), false);
  });

  it('shows the year of a date that is not in the current office year, on the in-lab, back and overdue lines', () => {
    const sent = labCase({ due_on: '2099-01-15' });
    assert.equal(labLines([sent], TODAY)[0]?.text, 'Lab · #14 D2740 Crown · Dental Arts · due Jan 15, 2099 · Sent');
    const back = labCase({ stage: 'received', received_on: '2025-12-30' });
    assert.equal(labLines([back], TODAY)[0]?.text, 'Lab back Dec 30, 2025 · #14 D2740 Crown');
    const late = labCase({ due_on: '2025-12-30', overdue: true });
    assert.equal(labLines([late], TODAY)[0]?.text, 'Lab not back · #14 D2740 Crown · due Dec 30, 2025');
  });
});
