import type { OfficePayload, ReferralSourcePayload } from '../api/types.ts';
import { officeFor } from '../shellState.ts';
import { ApiError } from '../api/api.ts';
import type {
  CreatePersonRequest,
  CreatedPersonPayload,
  DuplicateCandidatePayload,
  PersonHitPayload,
  RegisterPatientRequest,
  RegisteredPatientPayload,
} from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { askReferral, referralPhrase, type ReferralChoice } from './referralSource.ts';

export const ADULT_AGE_YEARS = 18;
export const UNDER_18_NEEDS_A_GUARDIAN = 'Under 18 needs a guardian';
export const CANDIDATE_KEY_LIMIT = 9;

const SELF = 'self';
const FIND = 'find';
const NEW_PERSON = 'new';
const OVERRIDE = 'override';
const REGISTER = 'register';

const PROMPT_NAME = 'Name';
const PROMPT_BIRTHDATE = 'Birth date';
const PROMPT_MOBILE = 'Mobile';
const PROMPT_RESPONSIBLE = 'Responsible party';
const PROMPT_FIND_PERSON = 'Find a person';
const PROMPT_PERSON = 'Person';
const PROMPT_NEW_NAME = 'New person name';
const PROMPT_NEW_MOBILE = 'New person mobile';
const PROMPT_CONFIRM = 'Confirm';
const PROMPT_MATCHES = 'Matches an existing record';
const PROMPT_OVERRIDE_REASON = 'Reason for registering anyway';
const NOT_A_PATIENT_YET = 'Not a patient yet';
const OVERRIDE_LABEL = 'Register anyway with a reason…';
const DUPLICATE_PATIENT = 'duplicate_patient';
const NO_MOBILE = 'no mobile';

export class RegistrationRefused extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'RegistrationRefused';
  }
}

export type PersonName = {
  first_name: string;
  last_name: string;
};

export type Responsible = {
  personId: string | null;
  label: string;
};

export type RegisterOutcome =
  | { kind: 'registered'; patientId: string; name: string }
  | { kind: 'existing'; patientId: string };

export type PickedPerson = Responsible & { personId: string };

export type RegisterFlow = {
  officeId: string;
  today: string;
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  findPersons: (query: string, limit: number) => Promise<PersonHitPayload[]>;
  createPerson: (body: CreatePersonRequest) => Promise<CreatedPersonPayload>;
  register: (body: RegisterPatientRequest) => Promise<RegisteredPatientPayload>;
  referralSources: () => Promise<readonly ReferralSourcePayload[]>;
  newKey: () => string;
};

export function decodeName(text: string): PersonName {
  return JSON.parse(text) as PersonName;
}

export function fullName(name: PersonName): string {
  return name.first_name + ' ' + name.last_name;
}

export function isMinor(birthDate: string, today: string): boolean {
  const year = Number(birthDate.slice(0, 4)) + ADULT_AGE_YEARS;
  const adultOn = String(year).padStart(4, '0') + birthDate.slice(4);
  return today < adultOn;
}

export function phoneLabel(digits: string | null): string {
  if (digits === null) return NO_MOBILE;
  return digits.slice(0, 3) + '-' + digits.slice(3, 6) + '-' + digits.slice(6);
}

export function responsibleOptions(minor: boolean): SelectOption[] {
  const self: SelectOption = { id: SELF, label: 'Self', key: 's', glyph: 'user' };
  if (minor) self.disabled = UNDER_18_NEEDS_A_GUARDIAN;
  return [
    self,
    { id: FIND, label: 'Find a person…', key: 'f', glyph: 'search' },
    { id: NEW_PERSON, label: 'New person…', key: 'n', glyph: 'user' },
  ];
}

export function personOptions(hits: readonly PersonHitPayload[]): SelectOption[] {
  return hits.slice(0, CANDIDATE_KEY_LIMIT).map((hit, index) => ({
    id: hit.person_id,
    label: [hit.display_name, hit.birth_date].filter((part) => part !== null).join(' · '),
    key: String(index + 1),
    glyph: 'user',
  }));
}

export function candidateLabel(candidate: DuplicateCandidatePayload): string {
  const chart = candidate.chart_number === null ? null : 'chart ' + candidate.chart_number;
  const mobile = candidate.mobile_phone === null ? null : phoneLabel(candidate.mobile_phone);
  return [candidate.display_name, candidate.birth_date, mobile, chart]
    .filter((part) => part !== null)
    .join(' · ');
}

export function candidateOptions(candidates: readonly DuplicateCandidatePayload[]): SelectOption[] {
  const rows: SelectOption[] = candidates.slice(0, CANDIDATE_KEY_LIMIT).map((candidate, index) => {
    const row: SelectOption = {
      id: candidate.patient_id ?? candidate.person_id,
      label: candidateLabel(candidate),
      key: String(index + 1),
      glyph: 'user',
    };
    if (candidate.patient_id === null) row.disabled = NOT_A_PATIENT_YET;
    return row;
  });
  rows.push({ id: OVERRIDE, label: OVERRIDE_LABEL, key: 'o', glyph: 'lock' });
  return rows;
}

export function referralClause(referral: ReferralChoice | null): string {
  return referral === null ? 'source not asked' : `source: ${referralPhrase(referral)}`;
}

export function confirmSentence(
  name: PersonName,
  birthDate: string,
  phone: string | null,
  who: string,
  referral: ReferralChoice | null,
): string {
  return `Register ${fullName(name)}, born ${birthDate}, ${phoneLabel(phone)}, responsible: ${who}, ${referralClause(referral)}?`;
}

type Asker = { menu: Pick<MenuSurface, 'select' | 'input' | 'typed'> };

export type PersonFlow = Pick<RegisterFlow, 'menu' | 'findPersons' | 'createPerson' | 'newKey'>;

export async function ask(flow: Asker, options: readonly SelectOption[], prompt: string): Promise<string> {
  await Promise.resolve();
  const picked = await flow.menu.select(options, { prompt });
  if (typeof picked !== 'string') throw new MenuCancel();
  return picked;
}

export async function confirmWith(flow: Asker, option: SelectOption, prompt: string): Promise<void> {
  await Promise.resolve();
  const picked = await flow.menu.select([option], { prompt, confirms: true });
  if (typeof picked !== 'string') throw new MenuCancel();
}

async function askName(flow: Asker, prompt: string): Promise<PersonName> {
  await Promise.resolve();
  return decodeName(await flow.menu.typed(prompt, { kind: 'name' }));
}

async function askMobile(flow: Asker, prompt: string, confirms = false): Promise<string | null> {
  await Promise.resolve();
  return flow.menu.typed(prompt, confirms ? { kind: 'phone', optional: true, confirms: true } : { kind: 'phone', optional: true });
}

export async function findPerson(flow: PersonFlow): Promise<PickedPerson> {
  await Promise.resolve();
  const query = (await flow.menu.input(PROMPT_FIND_PERSON)).trim();
  const hits = query === '' ? [] : await flow.menu.wait(flow.findPersons(query, CANDIDATE_KEY_LIMIT));
  if (hits.length === 0) throw new RegistrationRefused(`No person matches “${query}”.`);
  const chosen = await ask(flow, personOptions(hits), PROMPT_PERSON);
  const hit = hits.find((entry) => entry.person_id === chosen);
  if (hit === undefined) throw new MenuCancel();
  return { personId: hit.person_id, label: hit.display_name };
}

export async function newPerson(flow: PersonFlow): Promise<PickedPerson> {
  const name = await askName(flow, PROMPT_NEW_NAME);
  const mobile = await askMobile(flow, PROMPT_NEW_MOBILE, true);
  const created = await flow.createPerson({
    idempotency_key: flow.newKey(),
    first_name: name.first_name,
    last_name: name.last_name,
    mobile_phone: mobile,
  });
  return { personId: created.person_id, label: fullName(name) };
}

async function chooseResponsible(flow: RegisterFlow, minor: boolean): Promise<Responsible> {
  const choice = await ask(flow, responsibleOptions(minor), PROMPT_RESPONSIBLE);
  if (choice === SELF) return { personId: null, label: SELF };
  if (choice === FIND) return findPerson(flow);
  return newPerson(flow);
}

async function resolveDuplicate(
  flow: RegisterFlow,
  candidates: readonly DuplicateCandidatePayload[],
  attempt: (override: string) => Promise<RegisteredPatientPayload>,
): Promise<RegisteredPatientPayload | string> {
  const choice = await ask(flow, candidateOptions(candidates), PROMPT_MATCHES);
  if (choice !== OVERRIDE) return choice;
  await Promise.resolve();
  const reason = await flow.menu.input(PROMPT_OVERRIDE_REASON);
  return attempt(reason.trim());
}

export async function runRegister(flow: RegisterFlow): Promise<RegisterOutcome> {
  const name = await askName(flow, PROMPT_NAME);
  await Promise.resolve();
  const birthDate = await flow.menu.typed(PROMPT_BIRTHDATE, { kind: 'birthdate', today: flow.today });
  const mobile = await askMobile(flow, PROMPT_MOBILE);
  const responsible = await chooseResponsible(flow, isMinor(birthDate, flow.today));
  const referral = await askReferral(flow, await flow.menu.wait(flow.referralSources()));
  await confirmWith(
    flow,
    { id: REGISTER, label: confirmSentence(name, birthDate, mobile, responsible.label, referral), key: 'y', glyph: 'check' },
    PROMPT_CONFIRM,
  );
  const attempt = (override: string | null) =>
    flow.register({
      idempotency_key: flow.newKey(),
      home_office_id: flow.officeId,
      person: { ...name, birth_date: birthDate, mobile_phone: mobile },
      responsible_person_id: responsible.personId,
      duplicate_override: override,
      referral_source_id: referral?.sourceId ?? null,
      referral_note: referral?.note ?? null,
    });
  try {
    const registered = await attempt(null);
    return { kind: 'registered', patientId: registered.patient_id, name: fullName(name) };
  } catch (error) {
    if (!(error instanceof ApiError) || error.code !== DUPLICATE_PATIENT) throw error;
    const resolved = await resolveDuplicate(flow, error.candidates, attempt);
    if (typeof resolved === 'string') return { kind: 'existing', patientId: resolved };
    return { kind: 'registered', patientId: resolved.patient_id, name: fullName(name) };
  }
}

export function registrationOffice(offices: readonly OfficePayload[], officeId: string | null): OfficePayload {
  const office = officeFor(offices, officeId);
  if (office === undefined) {
    throw new RegistrationRefused('The current office is not available; choose an office on the day book.');
  }
  return office;
}
