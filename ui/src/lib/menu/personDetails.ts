import type { OfficeProviderPayload, RegistrationPayload, SetPersonDetailsRequest, StaffPayload } from '../api/types.ts';
import { languageName } from '../chart/banner.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class PersonRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'PersonRefused';
  }
}

export type PersonPick = Pick<RegistrationPayload, 'preferred_name' | 'sex' | 'language' | 'interpreter_needed'>;

export type PersonDetailsBody = Omit<SetPersonDetailsRequest, 'idempotency_key'>;

export type UpdateFlow = {
  menu: NoteFlow['menu'];
  patientName: string;
  read(): Promise<PersonPick>;
  save(body: PersonDetailsBody): Promise<void>;
};

export type ProviderFlow = {
  menu: NoteFlow['menu'];
  patientName: string;
  providers(): Promise<readonly OfficeProviderPayload[]>;
  save(providerId: string | null): Promise<void>;
};

export type FollowUpOwnerFlow = {
  menu: NoteFlow['menu'];
  patientName: string;
  staff(): Promise<readonly StaffPayload[]>;
  save(userId: string | null): Promise<void>;
};

export const PROMPT_PREFERRED_NAME = 'Preferred name';
export const PROMPT_SEX = 'Sex';
export const PROMPT_LANGUAGE = 'Language';
export const PROMPT_LANGUAGE_CODE = 'Language code';
export const PROMPT_INTERPRETER = 'Interpreter needed';
export const PROMPT_UPDATE = 'Update details';
export const PROMPT_PROVIDER = 'Provider of record';
export const PROMPT_SET_PROVIDER = 'Set provider of record';
export const LANGUAGE_CODE_REFUSAL = 'Enter a two- or three-letter language code (for example, fr or spa).';
export const NO_PROVIDERS = 'No provider is listed for this office.';
export const PROMPT_FOLLOW_UP_OWNER = 'Follow-up owner';
export const PROMPT_SET_FOLLOW_UP_OWNER = 'Set follow-up owner';
export const NO_STAFF = 'No staff member is listed.';

const NONE = 'none';
const OTHER = 'other';
const YES = 'yes';
const NO = 'no';
const SEPARATOR = ' · ';
const OPTION_KEYS = 9;
const COMMON_LANGUAGES = ['en', 'es', 'ru', 'zh', 'vi', 'ar', 'ko', 'tl', 'fr'];
const LANGUAGE_CODE = /^[a-z]{2,3}$/;
const DENTIST = 'dentist';

const sexOptions: SelectOption[] = [
  { id: 'female', label: 'Female', key: 'f', glyph: 'user' },
  { id: 'male', label: 'Male', key: 'm', glyph: 'user' },
  { id: 'other', label: 'Other', key: 'o', glyph: 'user' },
  { id: NONE, label: 'Not recorded', key: 'n', glyph: 'x' },
];

const languageOptions: SelectOption[] = [
  ...COMMON_LANGUAGES.map((code, index) => ({ id: code, label: languageName(code), key: String(index + 1), glyph: 'user' as const })),
  { id: NONE, label: 'None', key: 'n', glyph: 'x' },
  { id: OTHER, label: 'Other language (enter code)', key: 'o', glyph: 'rows' },
];

const interpreterOptions: SelectOption[] = [
  { id: YES, label: 'Interpreter needed', key: 'y', glyph: 'check' },
  { id: NO, label: 'No interpreter', key: 'n', glyph: 'x' },
];

export function detailsSentence(patientName: string, body: PersonDetailsBody): string {
  const parts = [
    body.preferred_name == null ? 'no preferred name' : `goes by ${body.preferred_name}`,
    body.sex ?? 'sex not recorded',
    body.language == null ? 'no language' : languageName(body.language),
    body.interpreter_needed ? 'interpreter needed' : 'no interpreter',
  ];
  return `Update ${patientName}: ${parts.join(SEPARATOR)}?`;
}

async function askLanguage(flow: UpdateFlow, current: string | null): Promise<string | null> {
  const chosen = await ask(flow, languageOptions, PROMPT_LANGUAGE);
  if (chosen === NONE) return null;
  if (chosen !== OTHER) return chosen;
  const typed = (await flow.menu.input(PROMPT_LANGUAGE_CODE, { initial: current ?? '' })).trim().toLowerCase();
  if (typed === '') return null;
  if (!LANGUAGE_CODE.test(typed)) throw new PersonRefused(LANGUAGE_CODE_REFUSAL);
  return typed;
}

export async function runUpdateDetails(flow: UpdateFlow): Promise<string> {
  const current = await flow.menu.wait(flow.read());
  const typedName = (await flow.menu.input(PROMPT_PREFERRED_NAME, { initial: current.preferred_name ?? '' })).trim();
  const sex = await ask(flow, sexOptions, PROMPT_SEX);
  const language = await askLanguage(flow, current.language);
  const interpreter = language === null ? NO : await ask(flow, interpreterOptions, PROMPT_INTERPRETER);
  const body: PersonDetailsBody = {
    preferred_name: typedName === '' ? null : typedName,
    sex: sex === NONE ? null : (sex as PersonDetailsBody['sex']),
    language,
    interpreter_needed: interpreter === YES,
  };
  await confirm(flow, PROMPT_UPDATE, detailsSentence(flow.patientName, body));
  await flow.save(body);
  return `Updated details for ${flow.patientName}.`;
}

function dentistsFirst(providers: readonly OfficeProviderPayload[]): OfficeProviderPayload[] {
  const rank = (provider: OfficeProviderPayload) => (provider.provider_role === DENTIST ? 0 : 1);
  return [...providers].sort((left, right) => rank(left) - rank(right));
}

function providerOptions(providers: readonly OfficeProviderPayload[]): SelectOption[] {
  return [
    ...providers.map((provider, index) => ({
      id: provider.id,
      label: provider.name,
      key: index < OPTION_KEYS ? String(index + 1) : undefined,
      glyph: 'user' as const,
    })),
    { id: NONE, label: 'None', key: 'n', glyph: 'x' },
  ];
}

export async function runProviderOfRecord(flow: ProviderFlow): Promise<string> {
  const providers = dentistsFirst(await flow.menu.wait(flow.providers()));
  const chosen = await ask(flow, providerOptions(providers), PROMPT_PROVIDER);
  if (chosen === NONE) {
    await confirm(flow, PROMPT_SET_PROVIDER, `Clear the provider of record for ${flow.patientName}?`);
    await flow.save(null);
    return `Cleared the provider of record for ${flow.patientName}.`;
  }
  const provider = providers.find((candidate) => candidate.id === chosen);
  if (provider === undefined) throw new PersonRefused(NO_PROVIDERS);
  await confirm(flow, PROMPT_SET_PROVIDER, `Set ${provider.name} as provider of record for ${flow.patientName}?`);
  await flow.save(provider.id);
  return `Set ${provider.name} as provider of record for ${flow.patientName}.`;
}

export async function runFollowUpOwner(flow: FollowUpOwnerFlow): Promise<string> {
  const staff = await flow.menu.wait(flow.staff());
  const options: SelectOption[] = [
    ...staff.map((member, index) => ({
      id: member.id,
      label: member.name,
      key: index < OPTION_KEYS ? String(index + 1) : undefined,
      glyph: 'user' as const,
    })),
    { id: NONE, label: 'None', key: 'n', glyph: 'x' },
  ];
  const chosen = await ask(flow, options, PROMPT_FOLLOW_UP_OWNER);
  if (chosen === NONE) {
    await confirm(flow, PROMPT_SET_FOLLOW_UP_OWNER, `Clear the treatment follow-up owner for ${flow.patientName}?`);
    await flow.save(null);
    return `Cleared the treatment follow-up owner for ${flow.patientName}.`;
  }
  const member = staff.find((candidate) => candidate.id === chosen);
  if (member === undefined) throw new PersonRefused(NO_STAFF);
  await confirm(flow, PROMPT_SET_FOLLOW_UP_OWNER, `Set ${member.name} as treatment follow-up owner for ${flow.patientName}?`);
  await flow.save(member.id);
  return `Set ${member.name} as treatment follow-up owner for ${flow.patientName}.`;
}
