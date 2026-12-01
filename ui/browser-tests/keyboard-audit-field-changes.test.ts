import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { RegistrationPayload, ReportPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-audit-changes', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PATIENT = 'Marisol Vega';
const CHART_NUMBER = 'C-1001';
const NEW_PREFERRED = 'Mari';
const SPANISH_TO_VIETNAMESE_KEY = '5';
const FRONT_DESK = 'Stock Front Desk';
const MANAGER = 'Office Manager';
const NO_SHOW_COLUMNS = 'Measure, Value, Numerator, Denominator';
const WORKING_BAR = '[data-testid="command-bar"][data-working="true"]';
const COLUMN_LABELS = ['When', 'User', 'Action', 'Record', 'Field', 'Before', 'After', 'Outcome', 'Missing permission'];

type Visit = { patient_id: string };

async function visitOfPatient(): Promise<Visit & Awaited<ReturnType<typeof liveBook>>['appointments'][number]> {
  const visit = (await liveBook(page)).appointments.find(
    (entry) => entry.patient_name === PATIENT && entry.chart_number === CHART_NUMBER && entry.status !== 'cancelled',
  );
  assert.ok(visit);
  return visit;
}

async function registration(patientId: string): Promise<RegistrationPayload> {
  const response = await pageJson(page, `/api/patients/${patientId}/registration`);
  assert.equal(response.ok, true);
  return response.body as RegistrationPayload;
}

async function shownRows(): Promise<string[][]> {
  return (
    await page.evalScript(
      `Array.from(document.querySelectorAll('[data-testid="report-row"]')).map((row) => Array.from(row.querySelectorAll('td')).map((cell) => cell.textContent))`,
    )
  ).result as string[][];
}

async function changeProviderAsFrontDesk(before: RegistrationPayload): Promise<string> {
  await pressSequence(page, ['Control+Space', 'p', 'v']);
  await expect(page.getByTestId('menu-title')).toHaveText('Provider of record');
  const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
  const index = labels.findIndex((label) => label !== 'None' && label !== before.provider_of_record?.name);
  assert.ok(index >= 0);
  const name = labels[index] as string;
  await page.press(String(index + 1));
  await confirmWithY(page, 'Set provider of record', `Set ${name} as provider of record for ${PATIENT}?`);
  await expect(page.getByTestId('registration-toast')).toHaveText(`Set ${name} as provider of record for ${PATIENT}.`);
  return name;
}

async function editDetailsAsFrontDesk(before: RegistrationPayload): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'u']);
  await expect(page.getByTestId('menu-title')).toHaveText('Preferred name');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), NEW_PREFERRED);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Sex');
  await page.press('f');
  await expect(page.getByTestId('menu-title')).toHaveText('Language');
  await page.press(SPANISH_TO_VIETNAMESE_KEY);
  await expect(page.getByTestId('menu-title')).toHaveText('Interpreter needed');
  await page.press('y');
  await confirmWithY(
    page,
    'Update details',
    `Update ${PATIENT}: goes by ${NEW_PREFERRED} · female · Vietnamese · interpreter needed?`,
  );
  await expect(page.getByTestId('registration-toast')).toHaveText(`Updated details for ${PATIENT}.`);
  const after = await registration((await visitOfPatient()).patient_id);
  assert.deepEqual(
    [before.preferred_name, before.language, before.interpreter_needed, after.preferred_name, after.language, after.interpreter_needed],
    [null, 'es', false, NEW_PREFERRED, 'vi', true],
  );
}

test('W18-02: the office manager reads each field a front desk edit changed with its value before and after, the patient export and the view, newest first', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();
  const visit = await visitOfPatient();
  await selectVisitWithKeys(page, visit);
  const before = await registration(visit.patient_id);
  await pressSequence(page, ['Control+Space', 'p']);
  await page.press('d');
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await editDetailsAsFrontDesk(before);
  const newProvider = await changeProviderAsFrontDesk(before);

  await page.endKeyboardOnly();
  await page.reset();
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, await visitOfPatient());
  await pressSequence(page, ['Control+Space', 't', 'n']);
  await expect(page.getByTestId('report-title')).toHaveText('No-shows');
  await page.press('f');
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await expect(page.locator(WORKING_BAR)).toHaveCount(0);
  await expect(page.getByTestId('report-subtitle')).toContainText(PATIENT);
  const exportedRows = (await shownRows()).length;
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    exportedRows === 1 ? 'Exported 1 row.' : `Exported ${exportedRows} rows.`,
  );
  await page.press('Escape');
  await expect(page.getByTestId('report-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 't', 'a']);
  await expect(page.getByTestId('report-title')).toHaveText('Patient audit trail');
  assert.deepEqual(await page.locator('[data-testid="report-column"] [data-field="label"]').allTextContents(), COLUMN_LABELS);
  const shown = await shownRows();
  const exportRow = [MANAGER, 'export_report', 'no_shows', NO_SHOW_COLUMNS, '—', exportedRows === 1 ? '1 row' : `${exportedRows} rows`, 'success', '—'];
  const nameRow = [FRONT_DESK, 'set_person_details', 'person', 'Preferred name', '—', NEW_PREFERRED, 'success', '—'];
  const languageRow = [FRONT_DESK, 'set_person_details', 'person', 'Language', 'es', 'vi', 'success', '—'];
  const interpreterRow = [FRONT_DESK, 'set_person_details', 'person', 'Interpreter needed', 'No', 'Yes', 'success', '—'];
  const providerRow = [FRONT_DESK, 'set_provider_of_record', 'patient', 'Provider of record', before.provider_of_record?.name ?? '—', newProvider, 'success', '—'];
  const viewRow = [FRONT_DESK, 'registration_view', 'patient', '—', '—', '—', 'success', '—'];
  const listed = shown.map((row) => row.slice(1));
  assert.deepEqual(listed.filter((row) => row[1] === 'export_report'), [exportRow]);
  assert.deepEqual(listed.filter((row) => row[0] === FRONT_DESK && row[1] === 'set_person_details'), [nameRow, languageRow, interpreterRow]);
  assert.deepEqual(listed.filter((row) => row[1] === 'set_provider_of_record').slice(0, 1), [providerRow]);
  const views = listed.filter((row) => row[0] === FRONT_DESK && row[1] === 'registration_view');
  assert.ok(views.length >= 1);
  assert.deepEqual(views, views.map(() => viewRow));
  const position = (row: string[]) => listed.findIndex((candidate) => candidate.join('|') === row.join('|'));
  assert.ok(position(exportRow) < position(nameRow));
  assert.equal(position(languageRow), position(nameRow) + 1);
  assert.equal(position(interpreterRow), position(languageRow) + 1);
  assert.ok(position(providerRow) < position(nameRow));
  assert.ok(position(languageRow) < listed.map((row) => row.join('|')).lastIndexOf(viewRow.join('|')));

  const restore = await pageJson(page, `/api/patients/${visit.patient_id}/details`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      preferred_name: before.preferred_name,
      sex: before.sex,
      language: before.language,
      interpreter_needed: before.interpreter_needed,
    },
  });
  assert.equal(restore.ok, true);
  const providerBack = await pageJson(page, `/api/patients/${visit.patient_id}/provider-of-record`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), provider_id: before.provider_of_record?.id ?? null },
  });
  assert.equal(providerBack.ok, true);
});
