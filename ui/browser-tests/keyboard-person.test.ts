import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { OfficePayload, OfficeProviderPayload, RegistrationPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import {
  assertHeaderRule,
  chartIdNamed,
  differentId,
  headerRows,
  resizeChartViewport,
  openChartAsClinician,
  pageJson,
  signInClinician,
} from './chart.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-person', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const PATIENT = 'Dmitri Kowalczyk';
const PREFERRED = 'Dima';
const NEW_PREFERRED = 'Dimka';

async function patientId(): Promise<string> {
  const response = await pageJson(page, `/api/people?q=${encodeURIComponent(PATIENT)}`);
  assert.equal(response.ok, true);
  const people = response.body as Array<{ display_name: string; patient_id: string | null }>;
  const found = people.find((person) => person.display_name.startsWith(PATIENT))?.patient_id;
  assert.ok(found);
  return found;
}

async function registration(): Promise<RegistrationPayload> {
  const response = await pageJson(page, `/api/patients/${await patientId()}/registration`);
  assert.equal(response.ok, true);
  return response.body as RegistrationPayload;
}

async function restore(before: RegistrationPayload): Promise<void> {
  const id = await patientId();
  const details = await pageJson(page, `/api/patients/${id}/details`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      preferred_name: before.preferred_name,
      sex: before.sex,
      language: before.language,
      interpreter_needed: before.interpreter_needed,
    },
  });
  assert.equal(details.ok, true);
  const provider = await pageJson(page, `/api/patients/${id}/provider-of-record`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), provider_id: before.provider_of_record?.id ?? null },
  });
  assert.equal(provider.ok, true);
}

async function postsSince(cursor: number, fragment: string): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes(fragment)).length;
}

async function openDmitri(): Promise<void> {
  await signInClinician(page);
  await resizeChartViewport(page, 1600, 950);
  await openChartAsClinician(page, PATIENT);
  await page.startKeyboardOnly();
  await expect(page.getByTestId('banner-interpreter')).toBeVisible();
}

async function expectStep(title: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
}

async function officeProviders(): Promise<OfficeProviderPayload[]> {
  const offices = (await pageJson(page, '/api/offices')).body as OfficePayload[];
  const response = await pageJson(page, `/api/providers?office_id=${encodeURIComponent(offices[0].id)}`);
  assert.equal(response.ok, true);
  return response.body as OfficeProviderPayload[];
}

test('p u changes the preferred name, sex, language and interpreter on four steps, names every part in the confirm and the open chart shows the result without a reload', async () => {
  await openDmitri();
  const before = await registration();
  assert.deepEqual(
    [before.preferred_name, before.sex, before.language, before.interpreter_needed],
    [PREFERRED, 'male', 'ru', true],
  );
  try {
    await pressSequence(page, ['Control+k', 'p', 'u']);
    await expectStep('Preferred name');
    await expect(page.getByTestId('menu-filter')).toHaveValue(PREFERRED);
    for (const _ of PREFERRED) await page.press('Backspace');
    await typeIntoFocused(page, page.getByTestId('menu-filter'), NEW_PREFERRED);
    await page.press('Enter');
    await expectStep('Sex');
    await page.press('o');
    await expectStep('Language');
    await page.press('5');
    await expectStep('Interpreter needed');
    await page.press('n');
    await confirmWithY(
      page,
      'Update details',
      `Update ${PATIENT}: goes by ${NEW_PREFERRED} · other · Vietnamese · no interpreter?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(`Updated details for ${PATIENT}.`);
    const after = await registration();
    assert.deepEqual(
      [after.preferred_name, after.sex, after.language, after.interpreter_needed],
      [NEW_PREFERRED, 'other', 'vi', false],
    );
    await expect(page.getByTestId('banner-interpreter')).toHaveCount(0);
    await expect(page.getByTestId('banner-identity')).toContainText(`“${NEW_PREFERRED}”`);
    await expect(page.locator('.who')).toHaveAttribute('title', 'other · Vietnamese');
  } finally {
    await restore(before);
  }
});

test('p u skips the interpreter step when the language is none and saves the interpreter as not needed', async () => {
  await openDmitri();
  const before = await registration();
  try {
    await pressSequence(page, ['Control+k', 'p', 'u']);
    await answer(page, 'Preferred name', '');
    await expectStep('Sex');
    await page.press('n');
    await expectStep('Language');
    await page.press('n');
    await confirmWithY(
      page,
      'Update details',
      `Update ${PATIENT}: goes by ${PREFERRED} · sex not recorded · no language · no interpreter?`,
    );
    await expect(page.getByTestId('registration-toast')).toHaveText(`Updated details for ${PATIENT}.`);
    const after = await registration();
    assert.deepEqual(
      [after.preferred_name, after.sex, after.language, after.interpreter_needed],
      [PREFERRED, null, null, false],
    );
    await expect(page.getByTestId('banner-interpreter')).toHaveCount(0);
  } finally {
    await restore(before);
  }
});

test('p u posts nothing when Esc is pressed at the interpreter step', async () => {
  await openDmitri();
  const before = await registration();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p', 'u']);
  await answer(page, 'Preferred name', '');
  await expectStep('Sex');
  await page.press('f');
  await expectStep('Language');
  await page.press('2');
  await expectStep('Interpreter needed');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(await postsSince(cursor, '/details'), 0);
  assert.deepEqual(await registration(), before);
});

test('p v lists dentists first, offers n for none, confirms before posting and sets then clears the provider of record', async () => {
  await openDmitri();
  const before = await registration();
  assert.equal(before.provider_of_record, null);
  const listed = await officeProviders();
  const dentists = listed.filter((provider) => provider.provider_role === 'dentist');
  assert.equal(dentists.length > 0 && dentists.length < listed.length, true);
  const chosen = dentists[0];
  try {
    await pressSequence(page, ['Control+k', 'p', 'v']);
    await expectStep('Provider of record');
    const labels = await page.locator('[data-testid^="menu-row-"] .label').allTextContents();
    assert.deepEqual(labels, [...dentists.map((provider) => provider.name), ...listed.filter((provider) => provider.provider_role !== 'dentist').map((provider) => provider.name), 'None']);
    await page.press('1');
    await confirmWithY(page, 'Set provider of record', `Set ${chosen.name} as provider of record for ${PATIENT}?`);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Set ${chosen.name} as provider of record for ${PATIENT}.`);
    assert.equal((await registration()).provider_of_record?.name, chosen.name);
    await expect(page.locator('.who')).toHaveAttribute('title', `male · Russian · Provider of record ${chosen.name}`);
    await pressSequence(page, ['Control+k', 'p', 'v']);
    await expectStep('Provider of record');
    await page.press('n');
    await confirmWithY(page, 'Set provider of record', `Clear the provider of record for ${PATIENT}?`);
    await expect(page.getByTestId('registration-toast')).toHaveText(`Cleared the provider of record for ${PATIENT}.`);
    assert.equal((await registration()).provider_of_record, null);
  } finally {
    await restore(before);
  }
});

test('p v posts nothing when Esc is pressed at the provider step and at the confirm', async () => {
  await openDmitri();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p', 'v']);
  await expectStep('Provider of record');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await pressSequence(page, ['Control+k', 'p', 'v']);
  await expectStep('Provider of record');
  await page.press('1');
  await expectStep('Set provider of record');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(await postsSince(cursor, '/provider-of-record'), 0);
  assert.equal((await registration()).provider_of_record, null);
});

test('the interpreter chip sits first among the warnings on Dmitri\'s single header row at 1600x950', async () => {
  await openDmitri();
  const rows = await headerRows(page);
  assertHeaderRule(rows);
  assert.deepEqual(rows.overflowChips, []);
  assert.deepEqual(rows.rowOneChips, ['banner-allergy-unknown', 'banner-interpreter', 'banner-review', 'banner-forms-missing']);
  assert.deepEqual(rows.rowOneKinds, ['alert-unknown', 'warning', 'warning', 'warning']);
});

test('p v is dimmed naming schedule.view when it is held only at another office than the patient\'s visit office, nothing is read or posted, and p u stays enabled', async () => {
  await signInClinician(page);
  const offices = (await pageJson(page, '/api/offices')).body as Array<{ id: string; name: string; timezone: string }>;
  const here = offices[0];
  const second = { ...here, id: differentId(here.id), name: 'Second office' };
  const visit = await pageJson(page, `/api/charts/${await chartIdNamed(page, 'Marisol Vega')}/today-visit`);
  assert.equal(visit.ok, true);
  const permissions = await pageJson(page, `/api/permissions?office_id=${here.id}`);
  assert.equal((permissions.body as { held: string[] }).held.includes('schedule.view'), true);
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { status: 200, body: [here, second] } },
    { urlIncludes: '/today-visit', method: 'GET', respond: { status: 200, body: { ...(visit.body as object), office_id: second.id } } },
    { urlIncludes: `/api/permissions?office_id=${second.id}`, method: 'GET', respond: { status: 200, body: { ...(permissions.body as object), held: [] } } },
  ]);
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p']);
  await expect(page.getByTestId('menu-row-patient.provider')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.provider')).toContainText('Needs schedule access');
  await expect(page.getByTestId('menu-row-patient.update')).not.toHaveClass(/dimmed/);
  await page.press('v');
  await expect(page.getByTestId('menu-title')).toHaveText('Patient');
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /\/api\/providers|provider-of-record/.test(entry.url));
  assert.deepEqual(touched, []);
});

test('on the day book a user who holds patient.edit only at another office than the shown one sees p i, p e and p u enabled, while p v dims naming schedule.view held only elsewhere', async () => {
  await signInClinician(page);
  const offices = (await pageJson(page, '/api/offices')).body as OfficePayload[];
  const here = offices[0];
  const second = { ...here, id: differentId(here.id), name: 'Second office' };
  const permissions = await pageJson(page, `/api/permissions?office_id=${here.id}`);
  const full = (permissions.body as { held: string[] }).held;
  assert.equal(full.includes('patient.edit') && full.includes('schedule.view'), true);
  const narrowed = full.filter((name) => name !== 'patient.edit' && name !== 'schedule.view');
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { status: 200, body: [here, second] } },
    {
      urlIncludes: `/api/permissions?office_id=${here.id}`,
      method: 'GET',
      respond: { status: 200, body: { ...(permissions.body as object), held: narrowed } },
    },
    { urlIncludes: `/api/permissions?office_id=${second.id}`, method: 'GET', respond: { status: 200, body: permissions.body } },
  ]);
  await page.reload();
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await page.startKeyboardOnly();
  await page.press('/');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), PATIENT);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(PATIENT) })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('current-patient-name')).toHaveText(PATIENT);
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+k', 'p']);
  for (const row of ['patient.insurance', 'patient.predetermination', 'patient.update']) {
    await expect(page.getByTestId(`menu-row-${row}`)).not.toHaveClass(/dimmed/);
  }
  await expect(page.getByTestId('menu-row-patient.provider')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.provider')).toContainText('Needs schedule access');
  await page.press('u');
  await expectStep('Preferred name');
  await page.press('Escape');
  await pressSequence(page, ['Control+k', 'p', 'v']);
  await expect(page.getByTestId('menu-title')).toHaveText('Patient');
  const touched = (await page.fetchLog()).slice(cursor).filter((entry) => /\/api\/providers|provider-of-record/.test(entry.url));
  assert.deepEqual(touched, []);
});
