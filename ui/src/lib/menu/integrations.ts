import type { CreateApiClientRequest, CreatedApiClientPayload } from '../api/types.ts';
import { AI_FULL_READONLY_SCOPES, AI_NO_PHI_SCOPES } from '../mcpConfig.ts';
import { MenuCancel, type MenuController, type MenuSurface } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused } from './notes.ts';

export class ApiClientFlowRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'ApiClientFlowRefused';
  }
}

export type CreateApiClientFlow = {
  menu: Pick<MenuController, 'select' | 'input'> & Pick<MenuSurface, 'wait'>;
  create: (body: CreateApiClientRequest) => Promise<CreatedApiClientPayload>;
  newKey: () => string;
};

const PROMPT_NAME = 'API client name';
const PROMPT_SCOPES = 'Permission scopes';
const PROMPT_RATE_LIMIT = 'Rate limit per minute (Enter for 60)';
const PROMPT_ENV = 'Environment';
const PROMPT_CONFIRM = 'Create API client';
const PROMPT_AI_PRESET = 'AI assistant access level';
const PROMPT_AI_NAME = 'AI assistant name';
const PROMPT_AI_CONFIRM_NO_PHI = 'Create AI assistant token';
const PROMPT_AI_CONFIRM_PHI = 'Confirm HIPAA / BAA access';
const BLANK_NAME = 'Enter a name for the API client.';
const EMPTY_SCOPES = 'Choose at least one permission scope.';
const INVALID_RATE_LIMIT = 'Enter a whole number of at least 1 for requests per minute.';
const AI_RATE_LIMIT = 60;
const CONFIRM_YES = 'confirm';

const AI_BAA_NOTE =
  'Patient names and identifiers are HIPAA-sanitized by default (initials only, masked chart numbers, birth year only, clinical note bodies withheld) unless the doctor explicitly overrides disclosure for the current session. Connect only to AI providers covered by a signed HIPAA BAA (Claude Enterprise/API with BAA, ChatGPT Enterprise with BAA) or a local on-LAN model (Ollama / LM Studio) if you plan to reveal full PHI.';

const SCOPE_OPTIONS: SelectOption[] = [
  { id: 'report.production', key: '1', label: 'report.production · Read production summary', glyph: 'rows' },
  { id: 'schedule.view', key: '2', label: 'schedule.view · Read appointments', glyph: 'calendar' },
  { id: 'schedule.book', key: '3', label: 'schedule.book · Book appointments', glyph: 'calendar' },
  { id: 'chart.record', key: '4', label: 'chart.record · Ingest imaging & chart records', glyph: 'check' },
  { id: 'chart.view', key: '5', label: 'chart.view · Read chart documents', glyph: 'rows' },
  { id: 'money.receive', key: '6', label: 'money.receive · Record patient payments', glyph: 'check' },
  { id: 'setup.office', key: '7', label: 'setup.office · Read integration status', glyph: 'lock' },
  { id: 'report.financial', key: '8', label: 'report.financial · Read financial & AR reports', glyph: 'rows' },
  { id: 'patient.view', key: '9', label: 'patient.view · Search & view patient profiles', glyph: 'user' },
  { id: 'money.view_ledger', key: '', label: 'money.view_ledger · Read patient balances & ledger', glyph: 'rows' },
  { id: 'claim.view', key: '', label: 'claim.view · Read insurance claims', glyph: 'rows' },
  { id: 'note.view', key: '', label: 'note.view · Read clinical notes', glyph: 'rows' },
  { id: 'setup.catalog', key: '', label: 'setup.catalog · Read fee & procedure catalogs', glyph: 'rows' },
];

const ENV_OPTIONS: SelectOption[] = [
  { id: 'production', key: 'p', label: 'Production (pk_live_)', glyph: 'lock' },
  { id: 'sandbox', key: 's', label: 'Sandbox (pk_sandbox_)', glyph: 'lock' },
];

const AI_PRESET_OPTIONS: SelectOption[] = [
  {
    id: 'no-phi',
    key: '1',
    label: 'Practice Analytics (No PHI · Read-Only)',
    description: 'Production, collections & KPIs only — no patient names, DOBs, or clinical notes',
    glyph: 'rows',
  },
  {
    id: 'full-readonly',
    key: '2',
    label: 'Full Practice Q&A (HIPAA-Sanitized Default · Read-Only)',
    description: 'Schedules, patients, charts & ledger — initials only by default; per-session doctor override for full PHI',
    glyph: 'lock',
  },
];

export async function runCreateApiClient(flow: CreateApiClientFlow): Promise<CreatedApiClientPayload> {
  const rawName = await flow.menu.input(PROMPT_NAME);
  const name = rawName.trim();
  if (name === '') throw new ApiClientFlowRefused(BLANK_NAME);

  const pickedScopes = await flow.menu.select(SCOPE_OPTIONS, {
    multiple: true,
    prompt: PROMPT_SCOPES,
  });
  const scopes = typeof pickedScopes === 'string' ? [pickedScopes] : [...pickedScopes];
  if (scopes.length === 0) throw new ApiClientFlowRefused(EMPTY_SCOPES);

  const rawRate = (await flow.menu.input(PROMPT_RATE_LIMIT, { initial: '60' })).trim();
  const rateLimit = rawRate === '' ? 60 : Number(rawRate);
  if (!Number.isInteger(rateLimit) || rateLimit < 1) {
    throw new ApiClientFlowRefused(INVALID_RATE_LIMIT);
  }

  const env = await ask(flow, ENV_OPTIONS, PROMPT_ENV);
  if (env !== 'production' && env !== 'sandbox') throw new MenuCancel();
  const sandbox = env === 'sandbox';
  const envLabel = sandbox ? 'sandbox' : 'production';

  await confirm(
    flow,
    PROMPT_CONFIRM,
    `Create ${envLabel} API client ${name} with scopes ${scopes.join(', ')} (${rateLimit}/min)?`,
  );

  return flow.menu.wait(
    flow.create({
      idempotency_key: flow.newKey(),
      name,
      scopes,
      office_id: null,
      acting_user_id: null,
      rate_limit_per_minute: rateLimit,
      sandbox,
    }),
  );
}

export async function runCreateAiAssistantClient(
  flow: CreateApiClientFlow,
): Promise<CreatedApiClientPayload> {
  const preset = await ask(flow, AI_PRESET_OPTIONS, PROMPT_AI_PRESET);
  if (preset !== 'no-phi' && preset !== 'full-readonly') throw new MenuCancel();

  const isPhi = preset === 'full-readonly';
  const defaultName = isPhi ? 'AI Assistant (Full Read-Only)' : 'AI Assistant (No PHI)';
  const scopes = isPhi ? [...AI_FULL_READONLY_SCOPES] : [...AI_NO_PHI_SCOPES];

  const rawName = await flow.menu.input(PROMPT_AI_NAME, { initial: defaultName });
  const name = rawName.trim();
  if (name === '') throw new ApiClientFlowRefused(BLANK_NAME);

  if (isPhi) {
    const picked = await flow.menu.select(
      [
        {
          id: CONFIRM_YES,
          label: `Create read-only (writes blocked, HIPAA-sanitized by default) token ${name}?`,
          key: 'y',
          glyph: 'check',
        },
      ],
      {
        prompt: PROMPT_AI_CONFIRM_PHI,
        confirms: true,
        note: AI_BAA_NOTE,
      },
    );
    if (typeof picked !== 'string') throw new MenuCancel();
  } else {
    await confirm(
      flow,
      PROMPT_AI_CONFIRM_NO_PHI,
      `Create read-only (writes blocked) No-PHI token ${name} with scopes ${scopes.join(', ')}?`,
    );
  }

  return flow.menu.wait(
    flow.create({
      idempotency_key: flow.newKey(),
      name,
      scopes,
      office_id: null,
      acting_user_id: null,
      rate_limit_per_minute: AI_RATE_LIMIT,
      sandbox: true,
    }),
  );
}
