import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  CreatedPersonPayload,
  DuplicatePatientPayload,
  ReferralSourcePayload,
  RegisterPatientRequest,
  RegisteredPatientPayload,
  RegistrationPayload,
} from '../src/lib/api/types.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, pageJson, signIn, signInClinician } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, selectVisitWithKeys, typeIntoFocused } from './keyboard.ts';
import { confirmWithY } from './notes.ts';

const page = new Browser('prakari-keyboard-register', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

const ADULT_BIRTH = '1984-03-09';
const MINOR_AGE_YEARS = 9;
const LETTERS = 'abcdefghijklmnopqrstuvwxyz';

function letters(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) text += LETTERS[Math.floor(Math.random() * LETTERS.length)];
  return text[0].toUpperCase() + text.slice(1);
}

function digits(length: number): string {
  let text = '';
  for (let index = 0; index < length; index += 1) text += String(Math.floor(Math.random() * 10));
  return text;
}

function phone(): string {
  return `555${digits(7)}`;
}

async function shownYear(): Promise<number> {
  const shown = await page.getByTestId('date-label').attribute('data-date');
  assert.ok(shown);
  return Number(shown.slice(0, 4));
}

async function minorBirth(olderBy = 0): Promise<string> {
  return `${(await shownYear()) - MINOR_AGE_YEARS + olderBy}-06-15`;
}

async function api<T>(path: string, init?: { method?: string; body?: unknown }): Promise<{ status: number; body: T }> {
  const response = await pageJson(page, path, init);
  return { status: response.status, body: response.body as T };
}

async function homeOfficeId(): Promise<string> {
  return (await liveBook(page)).office_id;
}

async function registerThroughApi(input: {
  first: string;
  last: string;
  birth: string;
  mobile: string | null;
  responsible?: string | null;
}): Promise<RegisteredPatientPayload> {
  const body: RegisterPatientRequest = {
    idempotency_key: crypto.randomUUID(),
    home_office_id: await homeOfficeId(),
    person: { first_name: input.first, last_name: input.last, birth_date: input.birth, mobile_phone: input.mobile },
    responsible_person_id: input.responsible ?? null,
  };
  const response = await api<RegisteredPatientPayload>('/api/patients', { method: 'POST', body });
  assert.equal(response.status, 201);
  return response.body;
}

async function registrationOf(patientId: string): Promise<RegistrationPayload> {
  const response = await api<RegistrationPayload>(`/api/patients/${patientId}/registration`);
  assert.equal(response.status, 200);
  return response.body;
}

const SOURCE_STEP = 'How did they hear about us?';
const NOTE_STEP = 'Anything else they mentioned (optional)';

async function skipSource(): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(SOURCE_STEP);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Confirm');
}

const DR_PATEL = 'Dr. Patel';
const REFERRAL_NOTE = 'Google';

async function referralSources(): Promise<ReferralSourcePayload[]> {
  const response = await api<ReferralSourcePayload[]>('/api/referral-sources');
  assert.equal(response.status, 200);
  return response.body;
}

async function addSourceByKeys(name: string): Promise<void> {
  await pressSequence(page, ['Control+Space', 's', 'r']);
  await expect(page.getByTestId('menu-title')).toHaveText('Referral sources');
  await page.press('a');
  await typeStep('Referral source name', name);
  await confirmWithY(page, 'Add referral source', `Add “${name}” to the referral sources?`);
  await expect(page.getByTestId('registration-toast')).toHaveText(`Added “${name}” to the referral sources.`);
}

async function retireThroughApi(source: ReferralSourcePayload): Promise<void> {
  await page.signInAs(DEMO_USERS.manager);
  const response = await api<unknown>('/api/referral-sources', {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID(), id: source.id, name: source.name, retired: true },
  });
  assert.equal(response.status, 200);
}

async function typeStep(title: string, text: string): Promise<void> {
  await expect(page.getByTestId('menu-title')).toHaveText(title);
  if (text !== '') await typeIntoFocused(page, page.getByTestId('menu-filter'), text);
  await page.press('Enter');
}

async function startRegister(): Promise<void> {
  await page.press('Control+Space');
  await page.press('p');
  await page.press('r');
}

async function enterPatientDetails(first: string, last: string, birth: string, mobile: string | null): Promise<void> {
  await startRegister();
  await typeStep('Name', `${first} ${last}`);
  await typeStep('Birth date', birth);
  await typeStep('Mobile', mobile ?? '');
  await expect(page.getByTestId('menu-title')).toHaveText('Responsible party');
}

async function officeReadsFinished(cursor: number, officeId: string): Promise<void> {
  await waitForFetch(page, cursor, `/api/day-book?office_id=${officeId}`);
  await waitForFetch(page, cursor, `/api/permissions?office_id=${officeId}`);
}

async function closeMenu(): Promise<void> {
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
}

function confirmRow() {
  return page.getByTestId('menu-row-register');
}

async function postedPatients(cursor: number): Promise<Array<{ status: number; request: RegisterPatientRequest; response: unknown }>> {
  const entries = (await page.fetchLog())
    .slice(cursor)
    .filter((entry) => entry.method === 'POST' && /\/api\/patients$/.test(entry.url) && entry.done);
  return entries.map((entry) => ({
    status: entry.status,
    request: JSON.parse(entry.requestBody ?? '{}') as RegisterPatientRequest,
    response: JSON.parse(entry.responseBody) as unknown,
  }));
}

async function currentPatientId(): Promise<string | null> {
  return page.getByTestId('current-patient').attribute('data-patient-id');
}

async function registerFatherAndChild(): Promise<{ father: RegisteredPatientPayload; first: string; last: string }> {
  const first = letters(7);
  const last = letters(8);
  const father = await registerThroughApi({ first, last, birth: ADULT_BIRTH, mobile: phone() });
  return { father, first, last };
}

test('the front desk is shown the existing record for a duplicate registration and opens it without registering a second patient', async () => {
  await signIn(page);
  const first = letters(7);
  const last = letters(8);
  const mobile = phone();
  const existing = await registerThroughApi({ first, last, birth: ADULT_BIRTH, mobile });
  const view = await registrationOf(existing.patient_id);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(first, last, ADULT_BIRTH, null);
  await page.press('s');
  await skipSource();
  await expect(confirmRow()).toContainText(`Register ${first} ${last}, born ${ADULT_BIRTH}, no mobile, responsible: self, source not asked?`);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Matches an existing record');
  await expect(page.getByTestId(`menu-row-${existing.patient_id}`)).toContainText(
    `${view.display_name} · ${ADULT_BIRTH} · ${mobile.slice(0, 3)}-${mobile.slice(3, 6)}-${mobile.slice(6)}`,
  );
  assert.equal(view.chart_number, null);
  await expect(page.getByTestId('menu-row-override')).toContainText('Register anyway with a reason…');
  const refused = await postedPatients(cursor);
  assert.equal(refused.length, 1);
  assert.equal(refused[0].status, 409);
  assert.equal((refused[0].response as DuplicatePatientPayload).error, 'duplicate_patient');
  await page.press('1');
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', existing.patient_id);
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  assert.equal((await postedPatients(cursor)).length, 1);
  const found = await api<Array<{ patient_id: string }>>(`/api/people?q=${encodeURIComponent(last)}`);
  assert.deepEqual(found.body.map((match) => match.patient_id), [existing.patient_id]);
});

test('a duplicate of a charted patient is listed with the chart number', async () => {
  await signIn(page);
  const people = await api<Array<{ patient_id: string; display_name: string; chart_number: string | null }>>('/api/people?q=a&limit=50');
  let seeded: { view: RegistrationPayload; first: string; last: string } | null = null;
  for (const person of people.body) {
    if (person.chart_number === null || !/^\p{L}+ \p{L}+$/u.test(person.display_name)) continue;
    const view = await registrationOf(person.patient_id);
    if (view.birth_date === null) continue;
    const [first, last] = person.display_name.split(' ');
    seeded = { view, first, last };
    break;
  }
  assert.ok(seeded, 'no charted patient with a birth date');
  const guardianFirst = letters(6);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(seeded.first, seeded.last, seeded.view.birth_date ?? '', null);
  await page.press('n');
  await typeStep('New person name', `${guardianFirst} ${seeded.last}`);
  await typeStep('New person mobile', '');
  await skipSource();
  await expect(confirmRow()).toContainText('Register');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Matches an existing record');
  await expect(page.getByTestId(`menu-row-${seeded.view.patient_id}`)).toContainText(`${seeded.view.display_name} · ${seeded.view.birth_date}`);
  await expect(page.getByTestId(`menu-row-${seeded.view.patient_id}`)).toContainText(`chart ${seeded.view.chart_number}`);
  await page.press('Escape');
  assert.deepEqual((await postedPatients(cursor)).map((post) => post.status), [409]);
});

test('the front desk registers a duplicate anyway with a reason and the second request carries the reason and a new idempotency key', async () => {
  await signIn(page);
  const first = letters(7);
  const last = letters(8);
  const existing = await registerThroughApi({ first, last, birth: ADULT_BIRTH, mobile: phone() });
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(first, last, ADULT_BIRTH, null);
  await page.press('s');
  await skipSource();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Matches an existing record');
  await page.press('o');
  const reason = 'Father and son share a name';
  await typeStep('Reason for registering anyway', reason);
  await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${first} ${last}.`);
  const posts = await postedPatients(cursor);
  assert.deepEqual(posts.map((post) => post.status), [409, 201]);
  assert.equal(posts[0].request.duplicate_override, null);
  assert.equal(posts[1].request.duplicate_override, reason);
  assert.notEqual(posts[1].request.idempotency_key, posts[0].request.idempotency_key);
  const created = posts[1].response as RegisteredPatientPayload;
  assert.notEqual(created.patient_id, existing.patient_id);
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', created.patient_id);
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  const view = await registrationOf(created.patient_id);
  assert.equal(view.display_name.includes(last), true);
  assert.equal(view.birth_date, ADULT_BIRTH);
  const found = await api<Array<{ patient_id: string }>>(`/api/people?q=${encodeURIComponent(last)}`);
  assert.deepEqual(found.body.map((match) => match.patient_id).sort(), [existing.patient_id, created.patient_id].sort());
});

test('the front desk registers a patient referred by Dr. Patel who also mentions Google, by keys, and the card shows the source', async () => {
  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await addSourceByKeys(DR_PATEL);
  const patel = (await referralSources()).find((source) => source.name === DR_PATEL);
  assert.ok(patel);
  await page.endKeyboardOnly();
  try {
    await openDayBook(page, DEMO_USERS.frontDesk);
    await page.startKeyboardOnly();
    const first = letters(7);
    const last = letters(8);
    const cursor = await page.fetchCursor();
    await enterPatientDetails(first, last, ADULT_BIRTH, null);
    await page.press('s');
    await expect(page.getByTestId('menu-title')).toHaveText(SOURCE_STEP);
    await expect(page.getByTestId(`menu-row-${patel.id}`)).toContainText(DR_PATEL);
    await typeIntoFocused(page, page.getByTestId('menu-filter'), 'Patel');
    await page.press('Enter');
    await typeStep(NOTE_STEP, REFERRAL_NOTE);
    await expect(page.getByTestId('menu-title')).toHaveText('Confirm');
    await expect(confirmRow()).toContainText(
      `Register ${first} ${last}, born ${ADULT_BIRTH}, no mobile, responsible: self, source: ${DR_PATEL} (also: ${REFERRAL_NOTE})?`,
    );
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${first} ${last}.`);
    const posts = await postedPatients(cursor);
    assert.deepEqual(posts.map((post) => post.status), [201]);
    assert.equal(posts[0].request.referral_source_id, patel.id);
    assert.equal(posts[0].request.referral_note, REFERRAL_NOTE);
    const created = posts[0].response as RegisteredPatientPayload;
    assert.deepEqual((await registrationOf(created.patient_id)).referral, {
      source_id: patel.id,
      source: DR_PATEL,
      note: REFERRAL_NOTE,
    });
    await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
    await page.press('d');
    await expect(page.getByTestId('patient-card-referral')).toHaveText(`${DR_PATEL} · also: ${REFERRAL_NOTE}`);
  } finally {
    await retireThroughApi(patel);
  }
});

test('answering n at the source step skips the note step and registers the patient with no source', async () => {
  await signIn(page);
  const first = letters(7);
  const last = letters(8);
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(first, last, ADULT_BIRTH, null);
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText(SOURCE_STEP);
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Confirm');
  await expect(confirmRow()).toContainText(
    `Register ${first} ${last}, born ${ADULT_BIRTH}, no mobile, responsible: self, source not asked?`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${first} ${last}.`);
  const posts = await postedPatients(cursor);
  assert.deepEqual(posts.map((post) => post.status), [201]);
  assert.equal(posts[0].request.referral_source_id, null);
  assert.equal(posts[0].request.referral_note, null);
  const created = posts[0].response as RegisteredPatientPayload;
  assert.equal((await registrationOf(created.patient_id)).referral, null);
  await page.press('d');
  await expect(page.getByTestId('patient-card-referral')).toHaveText('—');
});

test('a minor cannot be registered as their own responsible party and is registered under a guardian created by keys', async () => {
  await signIn(page);
  const first = letters(7);
  const last = letters(8);
  const guardianFirst = letters(6);
  const guardianMobile = phone();
  const birth = await minorBirth();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(first, last, birth, null);
  await expect(page.getByTestId('menu-reason-self')).toHaveText('Under 18 needs a guardian');
  await page.press('s');
  await expect(page.getByTestId('menu-title')).toHaveText('Responsible party');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Find a person');
  assert.equal((await postedPatients(cursor)).length, 0);
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  await enterPatientDetails(first, last, birth, null);
  await page.press('n');
  await typeStep('New person name', `${guardianFirst} ${last}`);
  await typeStep('New person mobile', guardianMobile);
  await skipSource();
  await expect(confirmRow()).toContainText(
    `Register ${first} ${last}, born ${birth}, no mobile, responsible: ${guardianFirst} ${last}, source not asked?`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${first} ${last}.`);
  await expect(page.getByTestId('menu-row-patient.book')).toBeVisible();
  const person = await waitForFetch(page, cursor, '/api/people', 'POST');
  const guardianPersonId = (JSON.parse(person.responseBody) as CreatedPersonPayload).person_id;
  const posts = await postedPatients(cursor);
  assert.deepEqual(posts.map((post) => post.status), [201]);
  assert.equal(posts[0].request.responsible_person_id, guardianPersonId);
  const created = posts[0].response as RegisteredPatientPayload;
  await expect(page.getByTestId('current-patient')).toHaveAttribute('data-patient-id', created.patient_id);
  const view = await registrationOf(created.patient_id);
  assert.equal(view.birth_date, birth);
  assert.equal(view.responsible_party?.person_id, guardianPersonId);
  assert.equal(view.responsible_party?.display_name.includes(guardianFirst), true);
  assert.equal(view.responsible_party?.mobile_phone, guardianMobile);
  assert.equal(view.responsible_party?.is_guardian, true);
  assert.equal(view.responsible_party?.is_self, false);
});

test('a minor is registered under an existing person found by search and the guardian is the responsible party', async () => {
  await signIn(page);
  const { father, first: fatherFirst, last } = await registerFatherAndChild();
  const childFirst = letters(7);
  const birth = await minorBirth();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(childFirst, last, birth, null);
  await page.press('f');
  await typeStep('Find a person', fatherFirst);
  await expect(page.getByTestId('menu-title')).toHaveText('Person');
  await page.press('1');
  await skipSource();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${childFirst} ${last}.`);
  const created = (await postedPatients(cursor))[0].response as RegisteredPatientPayload;
  const view = await registrationOf(created.patient_id);
  assert.equal(view.responsible_party?.person_id, father.person_id);
  assert.equal(view.responsible_party?.is_guardian, true);
});

test('a family of three is registered by keys with the children picking the father and all three sharing one responsible person', async () => {
  await signIn(page);
  const last = letters(8);
  const fatherFirst = letters(7);
  const sonFirst = letters(7);
  const daughterFirst = letters(7);
  const fatherMobile = phone();
  const births = [await minorBirth(), await minorBirth(2)];
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(fatherFirst, last, ADULT_BIRTH, fatherMobile);
  await page.press('s');
  await skipSource();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${fatherFirst} ${last}.`);
  await closeMenu();
  for (const [index, childFirst] of [sonFirst, daughterFirst].entries()) {
    await enterPatientDetails(childFirst, last, births[index], null);
    await page.press('f');
    await typeStep('Find a person', fatherFirst);
    await expect(page.getByTestId('menu-title')).toHaveText('Person');
    await page.press('1');
    await skipSource();
    await page.press('Enter');
    await expect(page.getByTestId('registration-toast')).toHaveText(`Registered ${childFirst} ${last}.`);
    await closeMenu();
  }
  const posts = await postedPatients(cursor);
  assert.deepEqual(posts.map((post) => post.status), [201, 201, 201]);
  const registered = posts.map((post) => post.response as RegisteredPatientPayload);
  const views = await Promise.all(registered.map((patient) => registrationOf(patient.patient_id)));
  const fatherPersonId = registered[0].person_id;
  assert.deepEqual(views.map((view) => view.responsible_party?.person_id), [fatherPersonId, fatherPersonId, fatherPersonId]);
  assert.deepEqual(views.map((view) => view.responsible_party?.is_self), [true, false, false]);
  assert.equal(new Set(registered.map((patient) => patient.chart_id)).size, 3);
  assert.equal(new Set(registered.map((patient) => patient.patient_id)).size, 3);
  assert.deepEqual(views.map((view) => view.birth_date), [ADULT_BIRTH, births[0], births[1]]);
});

test('a person who is not found by the search refuses with a message and registers nobody', async () => {
  await signIn(page);
  const first = letters(7);
  const last = letters(8);
  const birth = await minorBirth();
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  await enterPatientDetails(first, last, birth, null);
  await page.press('f');
  await typeStep('Find a person', 'Zzqxjvk');
  await expect(page.getByTestId('registration-toast')).toHaveText('No person matches “Zzqxjvk”.');
  assert.equal((await postedPatients(cursor)).length, 0);
});

test('escape at the matches step registers nobody and makes nobody current', async () => {
  await signIn(page);
  const first = letters(7);
  const last = letters(8);
  await registerThroughApi({ first, last, birth: ADULT_BIRTH, mobile: phone() });
  await page.startKeyboardOnly();
  const cursor = await page.fetchCursor();
  const before = await currentPatientId();
  await enterPatientDetails(first, last, ADULT_BIRTH, null);
  await page.press('s');
  await skipSource();
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Matches an existing record');
  await page.press('Escape');
  await expect(page.getByTestId('menu-title')).toHaveCount(0);
  assert.deepEqual((await postedPatients(cursor)).map((post) => post.status), [409]);
  assert.equal(await currentPatientId(), before);
});

test('keyboard registration and insurance use the switched office and keep it through a chart without a visit', async () => {
  await signInClinician(page);
  const book = await liveBook(page);
  const visit = book.appointments.find((entry) => entry.chart_id !== '' && entry.status !== 'cancelled');
  assert.ok(visit);
  const permissions = await api<unknown>(`/api/permissions?office_id=${book.office_id}`);
  assert.equal(permissions.status, 200);
  const session = await api<Record<string, unknown>>('/api/session');
  assert.equal(session.status, 200);
  const secondId = `${book.office_id.slice(0, -1)}${book.office_id.endsWith('Z') ? 'Y' : 'Z'}`;
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { body: [
      { id: book.office_id, name: 'Riverbend', timezone: 'America/Chicago' },
      { id: secondId, name: 'Second Street', timezone: 'Pacific/Kiritimati' },
    ] } },
    { urlIncludes: `/api/day-book?office_id=${secondId}`, method: 'GET', respond: { body: { ...book, office_id: secondId } } },
    { urlIncludes: `/api/permissions?office_id=${secondId}`, method: 'GET', respond: { body: permissions.body } },
    { urlIncludes: '/api/session', method: 'GET', respond: { body: { ...session.body, server_now: '2026-11-11T12:00:00.000Z' } } },
    { urlIncludes: '/today-visit', method: 'GET', respond: { body: null } },
    { urlIncludes: '/api/patients', method: 'POST', respond: { status: 422, body: { error: 'registration_probe' } } },
    { urlIncludes: '/coverage', method: 'POST', respond: { status: 422, body: { error: 'coverage_probe' } } },
  ]);
  await page.reload();
  await expect(page.locator('#office-select')).toHaveValue(book.office_id);
  await page.startKeyboardOnly();
  await page.press('Control+Space');
  await page.press('g');
  await page.press('o');
  await expect(page.getByTestId('menu-title')).toHaveText('Office');
  const switchCursor = await page.fetchCursor();
  await page.press('s');
  await expect(page.locator('#office-select')).toHaveValue(secondId);
  await officeReadsFinished(switchCursor, secondId);
  await startRegister();
  await typeStep('Name', 'Office Infant');
  await typeStep('Birth date', '2026-11-12');
  await expect(page.getByTestId('menu-title')).toHaveText('Mobile');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  const cursor = await page.fetchCursor();
  await enterPatientDetails('Office', 'Probe', ADULT_BIRTH, null);
  await page.press('s');
  await skipSource();
  await page.press('Enter');
  const posted = await waitForFetch(page, cursor, '/api/patients', 'POST');
  assert.equal((JSON.parse(posted.requestBody ?? '{}') as RegisterPatientRequest).home_office_id, secondId);
  await expect(page.getByTestId('registration-toast')).toBeVisible();
  await page.press('Escape');
  await selectVisitWithKeys(page, visit);
  await page.press('Control+Space');
  await page.press('p');
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
  const returnCursor = await page.fetchCursor();
  await page.press('Control+k');
  await page.press('g');
  await page.press('s');
  await expect(page.locator('#office-select')).toHaveValue(secondId);
  await officeReadsFinished(returnCursor, secondId);
  const insuranceCursor = await page.fetchCursor();
  await page.press('Control+Space');
  await page.press('p');
  await page.press('i');
  await expect(page.getByTestId('menu-title')).toHaveText('Insurance plan');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Subscriber');
  await page.press('s');
  await typeStep('Member id (Enter to skip)', '');
  await typeStep('Group number (Enter to skip)', '');
  await typeStep('Effective from', 'today');
  await expect(page.getByTestId('menu-title')).toHaveText('Order');
  await page.press('p');
  const coverage = await waitForFetch(page, insuranceCursor, '/coverage', 'POST');
  assert.equal(JSON.parse(coverage.requestBody ?? '{}').effective_from, '2026-11-12');
});


test('a chart visit sets the shell office before returning to the schedule', async () => {
  await signInClinician(page);
  const book = await liveBook(page);
  const visit = book.appointments.find((entry) => entry.chart_id !== '' && entry.status !== 'cancelled');
  assert.ok(visit);
  const permissions = await api<unknown>(`/api/permissions?office_id=${book.office_id}`);
  assert.equal(permissions.status, 200);
  const secondId = `${book.office_id.slice(0, -1)}${book.office_id.endsWith('Z') ? 'Y' : 'Z'}`;
  await page.setFetchRules([
    { urlIncludes: '/api/offices', method: 'GET', respond: { body: [
      { id: book.office_id, name: 'Riverbend', timezone: 'America/Chicago' },
      { id: secondId, name: 'Second Street', timezone: 'Pacific/Kiritimati' },
    ] } },
    { urlIncludes: `/api/day-book?office_id=${secondId}`, method: 'GET', respond: { body: { ...book, office_id: secondId } } },
    { urlIncludes: `/api/permissions?office_id=${secondId}`, method: 'GET', respond: { body: permissions.body } },
    { urlIncludes: '/today-visit', method: 'GET', respond: { body: {
      appointment_id: visit.appointment_id,
      chart_id: visit.chart_id,
      office_id: secondId,
      provider_segments: visit.provider_segments,
    } } },
  ]);
  await page.startKeyboardOnly();
  await selectVisitWithKeys(page, visit);
  await page.press('Control+Space');
  await page.press('p');
  await page.press('c');
  await expect(page.getByTestId('chart-patient')).toContainText(visit.patient_name);
  await page.press('Control+k');
  await page.press('g');
  await page.press('s');
  await expect(page.locator('#office-select')).toHaveValue(secondId);
});
