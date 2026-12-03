import type { CreateApiClientRequest, CreatedApiClientPayload } from '../api/types.ts';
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
const BLANK_NAME = 'Enter a name for the API client.';
const EMPTY_SCOPES = 'Choose at least one permission scope.';
const INVALID_RATE_LIMIT = 'Enter a whole number of at least 1 for requests per minute.';

const SCOPE_OPTIONS: SelectOption[] = [
  { id: 'report.production', key: '1', label: 'report.production · Read production summary', glyph: 'rows' },
  { id: 'schedule.view', key: '2', label: 'schedule.view · Read appointments', glyph: 'calendar' },
  { id: 'schedule.book', key: '3', label: 'schedule.book · Book appointments', glyph: 'calendar' },
  { id: 'chart.record', key: '4', label: 'chart.record · Ingest imaging & chart records', glyph: 'check' },
  { id: 'chart.view', key: '5', label: 'chart.view · Read chart documents', glyph: 'rows' },
  { id: 'money.receive', key: '6', label: 'money.receive · Record patient payments', glyph: 'check' },
  { id: 'setup.office', key: '7', label: 'setup.office · Read integration status', glyph: 'lock' },
];

const ENV_OPTIONS: SelectOption[] = [
  { id: 'production', key: 'p', label: 'Production (pk_live_)', glyph: 'lock' },
  { id: 'sandbox', key: 's', label: 'Sandbox (pk_sandbox_)', glyph: 'lock' },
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
