import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { PrescriptionPayload } from '../src/lib/api/types.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdOf, openChartAsClinician, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-prescriptions', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function livePrescriptions(): Promise<PrescriptionPayload[]> {
  const response = await pageJson(page, `/api/charts/${await chartIdOf(page)}/prescriptions`);
  assert.equal(response.ok, true);
  return response.body as PrescriptionPayload[];
}

async function acceptDefaultInput(title: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  await page.press('Enter');
}

test('penicillin anaphylaxis blocks amoxicillin naming allergy and reaction, cancel posts nothing, and override stores the required reason', async () => {
  await openChartAsClinician(page, 'Owen Mbeki');
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+k', 'r', 'h', 'a']);
  await answer(page, 'Allergen', 'Penicillin');
  await answer(page, 'Reaction', 'Anaphylaxis');
  await confirmWithY(page, 'Record allergy', 'Record allergy Penicillin for Owen Mbeki?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');

  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'z', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Medication');
  await page.press('a');

  await expect(page.getByTestId('menu-title')).toHaveText('Allergy block: Penicillin (Anaphylaxis)');
  await expect(page.getByTestId('menu-note')).toContainText('Penicillin');
  await expect(page.getByTestId('menu-note')).toContainText('Anaphylaxis');
  await expect(page.getByTestId('menu-row-cancel')).toContainText('Cancel prescription');

  await page.press('c');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const afterCancel = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.endsWith('/prescriptions'));
  assert.deepEqual(afterCancel, []);

  await pressSequence(page, ['Control+k', 'r', 'z', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Medication');
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('Allergy block: Penicillin (Anaphylaxis)');
  await page.press('o');

  const reason = 'Allergist skin test negative; cleared for oral beta-lactams';
  await answer(page, 'Override reason', reason);
  await acceptDefaultInput('Strength');
  await acceptDefaultInput('Directions');
  await acceptDefaultInput('Quantity');
  await acceptDefaultInput('Refills');

  await expect(page.getByTestId('menu-title')).toHaveText('Sign prescription');
  await expect(page.getByTestId('menu-note')).toContainText(`Allergy override reason: ${reason}`);
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Prescription signed and transmitted');

  const stored = await livePrescriptions();
  assert.equal(stored.length, 1);
  assert.equal(stored[0].drug_name, 'Amoxicillin');
  assert.equal(stored[0].allergy_override_allergen, 'Penicillin');
  assert.equal(stored[0].allergy_override_reaction, 'Anaphylaxis');
  assert.equal(stored[0].allergy_override_reason, reason);

  const row = page.locator(`[data-testid="prescription-row"][data-prescription-id="${stored[0].id}"]`);
  await expect(row.getByTestId('prescription-drug')).toHaveText('Amoxicillin 500 mg');
  await expect(row.getByTestId('prescription-override')).toContainText('Penicillin');
  await expect(row.getByTestId('prescription-override')).toContainText('Anaphylaxis');
  await expect(row.getByTestId('prescription-override')).toContainText(reason);
});

test('pregnant patient receives visible category D risk warning before signing and records acknowledgment', async () => {
  await openChartAsClinician(page, 'Beatrix Hollis');
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+k', 'r', 'h', 'f']);
  await expect(page.getByTestId('menu-title')).toHaveText('Risk flag');
  await page.press('2');
  await answer(page, 'Due date or weeks', '24 weeks');
  await confirmWithY(page, 'Record risk flag', 'Record pregnancy for Beatrix Hollis?');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: History saved');

  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'r', 'z', 'w']);
  await expect(page.getByTestId('menu-title')).toHaveText('Medication');
  await page.press('d');

  await expect(page.getByTestId('menu-title')).toHaveText('Strength');
  await expect(page.getByTestId('menu-note')).toContainText('Pregnancy risk (Category D)');
  await page.press('Enter');
  await acceptDefaultInput('Directions');
  await acceptDefaultInput('Quantity');
  await acceptDefaultInput('Refills');

  await expect(page.getByTestId('menu-title')).toHaveText('Sign prescription');
  await expect(page.getByTestId('menu-note')).toContainText('Pregnancy risk (Category D)');
  await expect(page.getByTestId('menu-note')).toContainText('tooth discoloration');
  await expect(page.getByTestId('menu-row-sign')).toContainText('Acknowledge pregnancy risk and sign');
  const beforeSign = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && entry.url.endsWith('/prescriptions'));
  assert.deepEqual(beforeSign, []);

  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Prescription signed and transmitted');

  const stored = await livePrescriptions();
  assert.equal(stored.length, 1);
  assert.equal(stored[0].drug_name, 'Doxycycline');
  assert.equal(stored[0].pregnancy_category, 'D');
  assert.equal(stored[0].pregnancy_warning_acknowledged, true);

  const row = page.locator(`[data-testid="prescription-row"][data-prescription-id="${stored[0].id}"]`);
  await expect(row.getByTestId('prescription-drug')).toHaveText('Doxycycline 100 mg');
  await expect(row.getByTestId('prescription-pregnancy')).toContainText('Pregnancy risk acknowledged');
  await expect(row.getByTestId('prescription-pregnancy')).toContainText('Category D');
});

test('transmitted fourteen-month-old controlled substance prescription can only be annotated and is flagged for review in the prescribing report', async () => {
  await openChartAsClinician(page, 'Priya Nandakumar');
  await page.startKeyboardOnly();

  const existing = await livePrescriptions();
  const controlled = existing.find((rx) => rx.drug_name === 'Hydrocodone/Acetaminophen');
  assert.ok(controlled);
  assert.equal(controlled.dea_schedule, 'II');

  const cardRow = page.locator(`[data-testid="prescription-row"][data-prescription-id="${controlled.id}"]`);
  await expect(cardRow.getByTestId('prescription-drug')).toHaveText('Hydrocodone/Acetaminophen 5-325 mg');
  await expect(cardRow.getByTestId('prescription-controlled')).toHaveText('Schedule II');

  await pressSequence(page, ['Control+k', 'r', 'z', 'a']);
  await expect(page.getByTestId('menu-title')).toHaveText('Prescription to annotate');
  await page.press('1');
  const note = 'PDMP verified; pharmacy confirmed pickup';
  await answer(page, 'Annotation', note);
  await expect(page.getByTestId('menu-title')).toHaveText('Add annotation');
  await page.press('y');
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Prescription annotated');
  await expect(cardRow.getByTestId('prescription-annotation')).toContainText(note);

  await page.reset();
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 't']);
  await expect(page.getByTestId('menu-title')).toHaveText('Reports');
  await expect(page.getByTestId('menu-row-prescriptions')).toContainText('Prescribing');
  await expect(page.getByTestId('menu-row-prescriptions')).toContainText('1');
  await page.press('1');

  await expect(page.getByTestId('report-card')).toBeVisible();
  await expect(page.getByTestId('report-title')).toHaveText('Prescribing');
  const reportRow = page.locator(`[data-testid="report-row"][data-key="${controlled.id}"]`);
  await expect(reportRow).toContainText(shortDate(controlled.written_on));
  await expect(reportRow).toContainText('Dr. Naomi Abernathy');
  await expect(reportRow).toContainText('Priya Nandakumar');
  await expect(reportRow).toContainText('Hydrocodone/Acetaminophen 5-325 mg');
  await expect(reportRow).toContainText('12 tablets');
  await expect(reportRow).toContainText('Review — Schedule II');
  await expect(reportRow).toContainText(`1: ${note}`);
});

test('dental assistant sees prescription write dimmed naming note.sign while annotate stays enabled', async () => {
  await openDayBook(page, DEMO_USERS.dentalAssistant);
  const people = await pageJson(page, '/api/people?q=Priya');
  assert.equal(people.ok, true);
  const chartId = (people.body as Array<{ chart_id: string }>)[0].chart_id;
  await page.open(`/#chart=${encodeURIComponent(chartId)}`);
  await expect(page.getByTestId('chart-patient')).toContainText('Priya Nandakumar');
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+k', 'r', 'z']);
  await expect(page.getByTestId('menu-row-record.prescription.write')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-record.prescription.write')).toContainText('Needs note signing access');
  await expect(page.getByTestId('menu-row-record.prescription.annotate')).not.toHaveClass(/dimmed/);
});
