import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type { ReferralSourcePayload, RegisteredPatientPayload, RegistrationPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { findPatientByKeys } from './emergency.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { answer, confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-referral-sources', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const SOURCE_STEP = 'How did they hear about us?';
const NOTE_STEP = 'Anything else they mentioned (optional)';
const SET_TITLE = 'Set referral source';
const ADULT_BIRTH = '1984-03-09';
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  return text[0].toUpperCase() + text.slice(1);
}

function toast() {
  return page.getByTestId('registration-toast');
}

function menuTitle() {
  return page.getByTestId('menu-title');
}

async function sources(): Promise<ReferralSourcePayload[]> {
  const response = await pageJson(page, '/api/referral-sources');
  assert.equal(response.status, 200);
  return response.body as ReferralSourcePayload[];
}

async function sourceNamed(name: string): Promise<ReferralSourcePayload> {
  const found = (await sources()).find((source) => source.name === name);
  assert.ok(found, `no referral source named ${name}`);
  return found;
}

async function postSource(body: { id?: string; name: string; retired: boolean }): Promise<void> {
  const response = await pageJson(page, '/api/referral-sources', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), ...body },
  });
  assert.equal(response.status, 200);
}

async function retireThroughApi(source: ReferralSourcePayload): Promise<void> {
  await postSource({ id: source.id, name: source.name, retired: true });
}

async function registerThroughApi(): Promise<{ id: string; name: string }> {
  const first = letters(7);
  const last = letters(8);
  const response = await pageJson(page, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: (await liveBook(page)).office_id,
      person: { first_name: first, last_name: last, birth_date: ADULT_BIRTH, mobile_phone: null },
      responsible_person_id: null,
    },
  });
  assert.equal(response.status, 201);
  return { id: (response.body as RegisteredPatientPayload).patient_id, name: `${first} ${last}` };
}

async function setReferralThroughApi(patientId: string, source: ReferralSourcePayload, note: string | null): Promise<void> {
  const response = await pageJson(page, `/api/patients/${patientId}/referral`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), referral_source_id: source.id, note },
  });
  assert.equal(response.status, 200);
}

async function referralOf(patientId: string): Promise<RegistrationPayload['referral']> {
  const response = await pageJson(page, `/api/patients/${patientId}/registration`);
  assert.equal(response.status, 200);
  return (response.body as RegistrationPayload).referral;
}

async function openSources(): Promise<void> {
  await pressSequence(page, ['Control+Space', 's', 'r']);
  await expect(menuTitle()).toHaveText('Referral sources');
}

async function pickSource(name: string): Promise<void> {
  await typeIntoFocused(page, page.getByTestId('menu-filter'), name);
  await page.press('Enter');
  await expect(menuTitle()).toHaveText(name);
}

async function startReferral(name: string): Promise<void> {
  await findPatientByKeys(page, name);
  await expect(page.getByTestId('current-patient-name')).toHaveText(name);
  await pressSequence(page, ['Control+Space', 'p', 'a']);
  await expect(menuTitle()).toHaveText(SOURCE_STEP);
}

async function openCard(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
}

async function closeCard(): Promise<void> {
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
}

async function postsSince(cursor: number, fragment: string): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.method === 'POST' && entry.url.includes(fragment)).length;
}

async function requestsSince(cursor: number, fragment: string): Promise<number> {
  const log = await page.fetchLog();
  return log.slice(cursor).filter((entry) => entry.url.includes(fragment)).length;
}

test('the office manager adds, renames, retires and restores a referral source in Setup by keys', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const name = `Yelp ${letters(5)}`;
  const renamed = `Maps ${letters(5)}`;
  try {
    await openSources();
    await page.press('a');
    await answer(page, 'Referral source name', name);
    await confirmWithY(page, 'Add referral source', `Add “${name}” to the referral sources?`);
    await expect(toast()).toHaveText(`Added “${name}” to the referral sources.`);
    const added = (await sources()).at(-1);
    assert.deepEqual([added?.name, added?.retired], [name, false]);

    await openSources();
    await pickSource(name);
    await expect(page.getByTestId('menu-row-restore')).toHaveCount(0);
    await page.press('r');
    await answer(page, 'New name', renamed);
    await confirmWithY(page, 'Rename referral source', `Rename “${name}” to “${renamed}”?`);
    await expect(toast()).toHaveText(`Renamed “${name}” to “${renamed}”.`);
    assert.deepEqual(await sourceNamed(renamed), { id: added?.id, name: renamed, retired: false });

    await openSources();
    await pickSource(renamed);
    await expect(page.getByTestId('menu-row-retire')).toBeVisible();
    await page.press('t');
    await confirmWithY(page, 'Retire referral source', `Retire “${renamed}”? Patients who already have it keep it.`);
    await expect(toast()).toHaveText(`Retired “${renamed}”.`);
    assert.equal((await sourceNamed(renamed)).retired, true);

    await openSources();
    await expect(page.getByTestId(`menu-row-${added?.id}`)).toContainText('Retired');
    await pickSource(renamed);
    await expect(page.getByTestId('menu-row-retire')).toHaveCount(0);
    await page.press('u');
    await confirmWithY(page, 'Restore referral source', `Restore “${renamed}”?`);
    await expect(toast()).toHaveText(`Restored “${renamed}”.`);
    assert.equal((await sourceNamed(renamed)).retired, false);
  } finally {
    const stored = (await sources()).find((source) => source.name === renamed || source.name === name);
    if (stored !== undefined) await retireThroughApi(stored);
  }
});

test('adding a referral source with a blank name stops with the naming sentence and posts nothing', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await openSources();
  await page.press('a');
  await expect(menuTitle()).toHaveText('Referral source name');
  await page.press('Enter');
  await expect(toast()).toHaveText('Name the referral source.');
  assert.equal(await postsSince(cursor, '/api/referral-sources'), 0);
});

test('a referral source name that is taken in another letter case is refused and the list keeps one', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  const before = (await sources()).length;
  await openSources();
  await page.press('a');
  await answer(page, 'Referral source name', 'google');
  await confirmWithY(page, 'Add referral source', 'Add “google” to the referral sources?');
  await expect(toast()).toHaveText('A referral source with that name already exists.');
  assert.equal((await sources()).length, before);
});

test('a retired referral source is not offered at registration while the live ones and Not asked are', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const retiredName = `Old ad ${letters(5)}`;
  await postSource({ name: retiredName, retired: true });
  const retired = await sourceNamed(retiredName);
  const live = (await sources()).filter((source) => !source.retired);
  assert.equal(live.length >= 5, true);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'r']);
  await answer(page, 'Name', 'Probe Person');
  await answer(page, 'Birth date', ADULT_BIRTH);
  await answer(page, 'Mobile', '');
  await expect(menuTitle()).toHaveText('Responsible party');
  await page.press('s');
  await expect(menuTitle()).toHaveText(SOURCE_STEP);
  await expect(page.getByTestId(`menu-row-${retired.id}`)).toHaveCount(0);
  assert.deepEqual(await page.locator('[data-testid^="menu-row-"] .label').allTextContents(), [
    ...live.map((source) => source.name),
    'Not asked',
  ]);
  await page.press('1');
  await answer(page, NOTE_STEP, '');
  await expect(page.getByTestId('menu-row-register')).toContainText(
    `Register Probe Person, born ${ADULT_BIRTH}, no mobile, responsible: self, source: ${live[0].name}?`,
  );
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(await postsSince(cursor, '/api/patients'), 0);
});

test('p a sets a patient referral source with a note, confirms the sentence, and the card shows the source and the note', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const patient = await registerThroughApi();
  const google = await sourceNamed('Google');
  const dentist = await sourceNamed('Another dentist');
  await page.startKeyboardOnly();
  await startReferral(patient.name);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Google');
  await page.press('Enter');
  await answer(page, NOTE_STEP, 'Maps listing');
  await confirmWithY(page, SET_TITLE, `Set ${patient.name}'s referral source to Google (also: Maps listing)?`);
  await expect(toast()).toHaveText(`Set referral source for ${patient.name}.`);
  assert.deepEqual(await referralOf(patient.id), { source_id: google.id, source: 'Google', note: 'Maps listing' });
  await openCard();
  await expect(page.getByTestId('patient-card-referral')).toHaveText('Google · also: Maps listing');
  await closeCard();

  await pressSequence(page, ['Control+Space', 'p', 'a']);
  await expect(menuTitle()).toHaveText(SOURCE_STEP);
  await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Another');
  await page.press('Enter');
  await answer(page, NOTE_STEP, '');
  await confirmWithY(page, SET_TITLE, `Set ${patient.name}'s referral source to Another dentist?`);
  await expect(toast()).toHaveText(`Set referral source for ${patient.name}.`);
  assert.deepEqual(await referralOf(patient.id), { source_id: dentist.id, source: 'Another dentist', note: null });
  await openCard();
  await expect(page.getByTestId('patient-card-referral')).toHaveText('Another dentist');
});

test('p a then n clears a patient referral source, skips the note step and the card shows a dash', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const patient = await registerThroughApi();
  await setReferralThroughApi(patient.id, await sourceNamed('Walk-by'), 'Saw the sign');
  await page.startKeyboardOnly();
  await startReferral(patient.name);
  await page.press('n');
  await confirmWithY(page, SET_TITLE, `Clear ${patient.name}'s referral source?`);
  await expect(toast()).toHaveText(`Cleared the referral source for ${patient.name}.`);
  assert.equal(await referralOf(patient.id), null);
  await openCard();
  await expect(page.getByTestId('patient-card-referral')).toHaveText('—');
});

test('p a posts nothing when Esc is pressed at the source, the note and the confirm', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  const patient = await registerThroughApi();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await startReferral(patient.name);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'a']);
  await page.press('1');
  await expect(menuTitle()).toHaveText(NOTE_STEP);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await pressSequence(page, ['Control+Space', 'p', 'a']);
  await page.press('1');
  await page.press('Enter');
  await expect(menuTitle()).toHaveText(SET_TITLE);
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  assert.equal(await postsSince(cursor, '/referral'), 0);
  assert.equal(await referralOf(patient.id), null);
});

test('the hygienist without patient.edit sees p a dimmed naming it and nothing is read or posted', async () => {
  await openDayBook(page, DEMO_USERS.hygienist);
  await page.startKeyboardOnly();
  await findPatientByKeys(page, 'Marisol Vega');
  await expect(page.getByTestId('current-patient-name')).toHaveText('Marisol Vega');
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p']);
  await expect(page.getByTestId('menu-row-patient.referral')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-patient.referral')).toContainText('Needs patient editing access');
  await page.press('a');
  await expect(menuTitle()).toHaveText('Patient');
  assert.equal(await requestsSince(cursor, '/referral'), 0);
  assert.equal(await requestsSince(cursor, '/api/referral-sources'), 0);
});

test('the front desk without setup.catalog sees s r dimmed naming it and nothing is read or posted', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 's']);
  await expect(page.getByTestId('menu-row-setup.referral_sources')).toHaveClass(/dimmed/);
  await expect(page.getByTestId('menu-row-setup.referral_sources')).toContainText('Needs practice catalog setup access');
  await page.press('r');
  await expect(menuTitle()).toHaveText('Setup');
  assert.equal(await requestsSince(cursor, '/api/referral-sources'), 0);
});
