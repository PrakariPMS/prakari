import type {
  ActiveSessionPayload,
  EndSessionRequest,
  OfficePayload,
  SessionActionPayload,
  SessionEndedPayload,
} from '../api/types.ts';
import { officeFor } from '../shellState.ts';
import { localDateTime } from '../time.ts';
import type { MenuSurface } from './controller.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class SessionsStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'SessionsStopped';
  }
}

const NUMBERED = 9;

const ACTIONS: Record<
  SessionActionPayload,
  { key: string; label: string; confirm: (name: string) => string; toast: (name: string) => string }
> = {
  end: {
    key: 'e',
    label: 'End session',
    confirm: (name) => `End ${name}'s session?`,
    toast: (name) => `Ended ${name}'s session`,
  },
};

export type SessionsFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  load: () => Promise<{
    timeZone: string;
    today: string;
    sessions: readonly ActiveSessionPayload[];
  }>;
  end: (sessionId: string, body: EndSessionRequest) => Promise<SessionEndedPayload>;
  newKey: () => string;
};

export function sessionTimeZone(offices: readonly OfficePayload[], officeId: string | null): string {
  return officeFor(offices, officeId)?.timezone ?? offices[0]?.timezone ?? 'UTC';
}

export function sessionLabel(session: ActiveSessionPayload, timeZone: string, today: string): string {
  const local = localDateTime(timeZone, session.started_at);
  const since = local.slice(0, 10) === today ? local.slice(11) : local;
  const place = session.outside_office ? 'outside' : 'office';
  const parts = [
    session.user_name,
    session.device,
    `${session.address} ${place}`,
    `since ${since}`,
  ];
  if (session.second_factor) parts.push('second factor');
  if (session.is_current) parts.push('Current session');
  return parts.join(' · ');
}

function sessionOption(
  session: ActiveSessionPayload,
  index: number,
  timeZone: string,
  today: string,
): SelectOption {
  const option: SelectOption = {
    id: session.id,
    label: sessionLabel(session, timeZone, today),
    glyph: 'lock',
  };
  if (index < NUMBERED) option.key = String(index + 1);
  return option;
}

function actionOption(action: SessionActionPayload): SelectOption {
  const row = ACTIONS[action];
  return { id: action, label: row.label, key: row.key, glyph: 'lock' };
}

export async function runSessions(flow: SessionsFlow): Promise<string> {
  await Promise.resolve();
  const loaded = await flow.menu.wait(flow.load());
  if (loaded.sessions.length === 0) throw new SessionsStopped('No active sessions.');
  const picked = await flow.menu.select(
    loaded.sessions.map((row, index) => sessionOption(row, index, loaded.timeZone, loaded.today)),
    { prompt: 'Sessions' },
  );
  if (typeof picked !== 'string') throw new MenuCancel();
  const session = loaded.sessions.find((row) => row.id === picked);
  if (session === undefined) throw new MenuCancel();
  if (session.allowed_actions.length === 0) {
    throw new SessionsStopped(
      session.is_current
        ? 'This is your current session. Sign out to end it.'
        : `You cannot end ${session.user_name}'s session.`,
    );
  }
  const chosen = await flow.menu.select(session.allowed_actions.map(actionOption), {
    prompt: session.user_name,
  });
  if (typeof chosen !== 'string' || !Object.hasOwn(ACTIONS, chosen)) throw new MenuCancel();
  const action = chosen as SessionActionPayload;
  if (!session.allowed_actions.includes(action)) throw new MenuCancel();
  const row = ACTIONS[action];
  await confirmWith(flow, { id: action, label: row.label, glyph: 'check' }, row.confirm(session.user_name));
  await flow.end(session.id, { idempotency_key: flow.newKey() });
  return row.toast(session.user_name);
}
