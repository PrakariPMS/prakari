import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { ChartSummaryPayload, SummaryPlanItemPayload } from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, openMarisolAsClinician, pageJson, PLANNED_EXTRACTION, signInClinician } from './chart.ts';
import { bindKeyboardTests, pressSequence, selectVisitWithKeys, typeIntoFocused, visitAllowing, visitNamed } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-chairside', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function enterLine(line: string, preview: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('quick-line'), line);
  await expect(page.getByTestId('quick-line-preview')).toHaveText(preview);
  await page.press('Enter');
}

test('chairside staff seat an arrived patient without touching a pointer', async () => {
  await signInClinician(page);
  const visit = await visitAllowing(page, 'seat', 'arrived');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await expect(page.getByTestId('panel-name')).toHaveText(visit.patient_name);
  await pressSequence(page, ['Control+Space', 'a', 's']);
  await expect(page.getByTestId('appointment-toast')).toContainText(`Seated: ${visit.patient_name}`);
  await page.getByRole('button', { name: new RegExp(`^${visit.patient_name},`) }).matches("result.found && result.node.textContent.includes('In chair')");
});

test('chairside staff open the chart of the selected visit without touching a pointer', async () => {
  await signInClinician(page);
  const visit = await visitNamed(page, 'Marisol Vega', 'seat');
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await pressSequence(page, ['Control+Space', 'g', 'c']);
  await expect(page.getByTestId('chart')).toBeVisible();
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
});

test('chairside staff chart an existing crown and a completed root canal without touching a pointer', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await expect(page.getByTestId('quick-line')).toBeFocused();
  await expect(page.getByTestId('glyph-29-crown')).toHaveCount(0);
  await expect(page.getByTestId('glyph-9-root_canal')).toHaveCount(0);
  await enterLine('e 29 crown gold', 'Existing gold crown #29');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Existing gold crown #29');
  await expect(page.getByTestId('glyph-29-crown')).toHaveAttribute('data-legend', 'existing');
  await enterLine('d 9 rc', 'Done root canal #9');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Done root canal #9');
  await expect(page.getByTestId('glyph-9-root_canal')).toHaveAttribute('data-legend', 'completed');
});

test('chairside staff complete a planned extraction after the confirmation without touching a pointer', async () => {
  await openMarisolAsClinician(page);
  await expect(page.getByTestId('glyph-32-extraction')).toHaveAttribute('stroke-dasharray', '4 2');
  await page.startKeyboardOnly();
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), 'd 32');
  await expect(page.getByTestId('quick-line-preview')).toHaveText('Complete planned extraction #32');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toHaveText(PLANNED_EXTRACTION);
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Complete planned extraction #32');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveCount(0);
  await expect(page.getByTestId('tooth-32')).toContainText('MISS');
});

const RETAINER_20 = '#20 DEMO-RET Bridge retainer';
const PONTIC_21 = '#21 DEMO-PON Pontic';
const EXTRACTION_32 = '#32 DEMO-EXT Extraction';
const STALE_REFUSAL = 'That plan item cannot be accepted.';

async function livePlanItems(): Promise<SummaryPlanItemPayload[]> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/summary`);
  assert.equal(response.ok, true);
  return (response.body as ChartSummaryPayload).plan?.items ?? [];
}

function itemAt(items: SummaryPlanItemPayload[], tooth: string): SummaryPlanItemPayload {
  const found = items.find((item) => item.target === tooth);
  assert.ok(found, `no plan item on ${tooth}`);
  return found;
}

function positionIn(items: SummaryPlanItemPayload[], tooth: string, action: string): number {
  const offered = items.filter((item) => item.allowed_actions.includes(action));
  const index = offered.findIndex((item) => item.target === tooth);
  assert.notEqual(index, -1, `${tooth} is not offered ${action}`);
  return index + 1;
}

function planRow(items: SummaryPlanItemPayload[], tooth: string) {
  return page.getByTestId('plan-item').nth(items.findIndex((item) => item.target === tooth));
}

test('chairside staff accept one plan item with the price in the confirm and the card shows it accepted with the unaccepted total reduced', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const before = await livePlanItems();
  await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
    'Total $3,290 · Accepted $0 · Deferred $0 · Unaccepted $3,290',
  );
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press(String(positionIn(before, '20', 'accept')));
  await confirmWithY(page, 'Accept', `Accept ${RETAINER_20} ($1,050, patient $210) for Marisol Vega?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Accepted ${RETAINER_20} for Marisol Vega`);
  const after = await livePlanItems();
  const decision = itemAt(after, '20').decision;
  assert.equal(decision?.decision, 'accepted');
  assert.equal(itemAt(after, '21').decision, null);
  const acceptedDay = shortDate(decision?.decided_on ?? '').replace(/, \d{4}$/, '');
  await expect(planRow(after, '20')).toHaveAttribute('data-state', 'accepted');
  await expect(
    page.locator('[data-testid="plan-item"] .state .label').nth(after.findIndex((item) => item.target === '20')),
  ).toHaveText(`Accepted ${acceptedDay}`);
  await expect(planRow(after, '21')).toHaveAttribute('data-state', 'planned');
  await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
    'Total $3,290 · Accepted $1,050 · Deferred $0 · Unaccepted $2,240',
  );
});

test('chairside staff decline an accepted item with a reason and a follow-up date and the card shows the declined line and the raised unaccepted total', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const before = await livePlanItems();
  assert.equal(itemAt(before, '20').decision?.decision, 'accepted');
  await pressSequence(page, ['Control+k', 'r', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to decline');
  await page.press(String(positionIn(before, '20', 'decline')));
  await answer(page, 'Reason', 'finances');
  await answer(page, 'Follow up', '2027-03-15');
  await confirmWithY(page, 'Decline', `Decline ${RETAINER_20} ($1,050, patient $210) for Marisol Vega?`);
  await expect(page.getByTestId('chart-toast')).toContainText(`Declined ${RETAINER_20} for Marisol Vega`);
  const after = await livePlanItems();
  const decision = itemAt(after, '20').decision;
  assert.equal(decision?.decision, 'declined');
  assert.equal(decision?.reason, 'finances');
  assert.equal(decision?.follow_up_on, '2027-03-15');
  const decidedDay = shortDate(decision?.decided_on ?? '').replace(/, \d{4}$/, '');
  await expect(planRow(after, '20')).toHaveAttribute('data-state', 'declined');
  await expect(planRow(after, '20').getByTestId('plan-declined')).toHaveText(`Declined ${decidedDay} · finances · follow up Mar 2027`);
  await expect(planRow(after, '21')).not.toContainText('Declined');
  await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
    'Total $3,290 · Accepted $0 · Deferred $1,050 · Unaccepted $3,290',
  );
});

test('a completed plan item is not offered to accept or decline', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  await page.press('Space');
  await typeIntoFocused(page, page.getByTestId('quick-line'), 'd 32');
  await page.press('Enter');
  await expect(page.getByTestId('quick-line-confirm')).toHaveText(PLANNED_EXTRACTION);
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Complete planned extraction #32');
  await expect(page.getByTestId('glyph-32-extraction')).toHaveCount(0);
  await expect(page.getByTestId('tooth-32')).toContainText('MISS');
  assert.deepEqual(itemAt(await livePlanItems(), '32').allowed_actions, []);
  await page.press('Escape');
  await page.press('Escape');
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveCount(5);
  await expect(page.getByTestId('menu-row-phase:1')).toContainText('Phase 1 · 3 items · $3,080');
  await expect(page.getByTestId('menu-row-all')).toContainText('All 3 items');
  await page.press('Escape');
  await pressSequence(page, ['Control+k', 'r', 'd']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to decline');
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveCount(4);
  await expect(page.getByTestId('menu-row-phase:1')).toContainText('Phase 1 · 2 items · $2,030');
  await expect(page.getByTestId('menu-row-all')).toContainText('All 2 items');
});

test('accepting an item that was decided elsewhere after the sentence was shown shows the server sentence and the card catches up', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const before = await livePlanItems();
  const position = positionIn(before, '21', 'accept');
  await expect(planRow(before, '21')).toHaveAttribute('data-state', 'planned');
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press(String(position));
  await expect(page.getByTestId('menu-title')).toHaveText('Accept');
  const elsewhere = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command: 'accept_plan_item', plan_item_id: itemAt(before, '21').plan_item_id }],
    },
  });
  assert.equal(elsewhere.ok, true);
  await expect(page.locator('[data-testid^="menu-row-"] .label')).toHaveText(`Accept ${PONTIC_21} ($980, patient $196) for Marisol Vega?`);
  await page.press('y');
  await expect(page.getByTestId('chart-status')).toHaveText(STALE_REFUSAL);
  await expect(planRow(before, '21')).toHaveAttribute('data-state', 'accepted');
});

test('chairside staff accept every offered item at once and the unaccepted total falls to zero', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  const before = await livePlanItems();
  assert.deepEqual(
    before.filter((item) => item.allowed_actions.includes('accept')).map((item) => item.target),
    ['20', '22', '32'],
  );
  await pressSequence(page, ['Control+k', 'r', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
  await page.press('a');
  await confirmWithY(page, 'Accept', 'Accept 3 items ($2,310, patient $1,470) for Marisol Vega? Other items rise by $280.');
  await expect(page.getByTestId('chart-toast')).toContainText('Accepted 3 items for Marisol Vega');
  const after = await livePlanItems();
  assert.deepEqual(after.map((item) => item.decision?.decision), ['accepted', 'accepted', 'accepted', 'accepted']);
  for (const tooth of ['20', '21', '22', '32']) await expect(planRow(after, tooth)).toHaveAttribute('data-state', 'accepted');
  assert.deepEqual(
    after.map((item) => item.estimate?.patient_cents),
    [21_000, 47_600, 105_000, 21_000],
  );
  await expect(page.locator('[data-testid="plan-footer"] [data-key="unaccepted"]')).toHaveText(
    'Total $3,290 · Accepted $3,290 · Deferred $0 · Unaccepted $0',
  );
});

async function decideViaApi(command: 'accept_plan_item' | 'decline_plan_item', tooth: string): Promise<void> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [{ command, plan_item_id: itemAt(await livePlanItems(), tooth).plan_item_id }],
    },
  });
  assert.equal(response.ok, true, JSON.stringify(response.body));
}

async function ensureDeclined(tooth: string): Promise<void> {
  if (itemAt(await livePlanItems(), tooth).decision?.decision !== 'declined') await decideViaApi('decline_plan_item', tooth);
}

async function acceptAgain(tooth: string): Promise<void> {
  if (itemAt(await livePlanItems(), tooth).decision?.decision !== 'accepted') await decideViaApi('accept_plan_item', tooth);
}

test('accepting a declined item tells that the other open items rise by the sum of their changed patient portions', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  try {
    await ensureDeclined('20');
    const before = await livePlanItems();
    assert.equal(itemAt(before, '20').decision?.decision, 'declined');
    assert.deepEqual(
      ['21', '22'].map((tooth) => itemAt(before, tooth).estimate?.patient_cents),
      [19_600, 49_000],
    );
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await page.press(String(positionIn(before, '20', 'accept')));
    await confirmWithY(
      page,
      'Accept',
      `Accept ${RETAINER_20} ($1,050, patient $210) for Marisol Vega? Other items rise by $840.`,
    );
    await expect(page.getByTestId('chart-toast')).toContainText(`Accepted ${RETAINER_20} for Marisol Vega`);
    const after = await livePlanItems();
    assert.deepEqual(
      ['21', '22'].map((tooth) => itemAt(after, tooth).estimate?.patient_cents),
      [47_600, 105_000],
    );
  } finally {
    await acceptAgain('20');
  }
});

test('accepting a declined referred item adds nothing about the other items because they are priced the same', async () => {
  await openMarisolAsClinician(page);
  await page.startKeyboardOnly();
  try {
    await ensureDeclined('32');
    const before = await livePlanItems();
    assert.equal(itemAt(before, '32').decision?.decision, 'declined');
    await pressSequence(page, ['Control+k', 'r', 'a']);
    await expect(page.getByTestId('menu-title')).toHaveText('Item to accept');
    await page.press(String(positionIn(before, '32', 'accept')));
    await confirmWithY(page, 'Accept', `Accept ${EXTRACTION_32} ($210, patient $210) for Marisol Vega?`);
    await expect(page.getByTestId('chart-toast')).toContainText(`Accepted ${EXTRACTION_32} for Marisol Vega`);
    const after = await livePlanItems();
    assert.deepEqual(
      ['21', '22'].map((tooth) => itemAt(after, tooth).estimate?.patient_cents),
      ['21', '22'].map((tooth) => itemAt(before, tooth).estimate?.patient_cents),
    );
  } finally {
    await acceptAgain('32');
  }
});
