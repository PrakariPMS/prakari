import type { UserActionPayload, UserChangeRequest, UserPayload } from '../api/types.ts';
import type { MenuSurface } from './controller.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { confirmWith } from './register.ts';

export class UsersStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'UsersStopped';
  }
}

const NUMBERED = 9;

const ACTIONS: Record<UserActionPayload, { key: string; label: string; confirm: (name: string) => string; toast: (name: string) => string }> = {
  deactivate: {
    key: 'd',
    label: 'Deactivate',
    confirm: (name) => `Deactivate ${name}? Their open sessions end now and they cannot sign in.`,
    toast: (name) => `Deactivated ${name}`,
  },
  undo: {
    key: 'u',
    label: 'Undo deactivation',
    confirm: (name) => `Undo the deactivation of ${name}?`,
    toast: (name) => `Deactivation undone for ${name}`,
  },
  reactivate: {
    key: 'r',
    label: 'Reactivate',
    confirm: (name) => `Reactivate ${name}?`,
    toast: (name) => `Reactivated ${name}`,
  },
  clear_second_factor: {
    key: 'f',
    label: 'Clear second factor',
    confirm: (name) => `Clear ${name}'s second factor?`,
    toast: (name) => `Cleared second factor for ${name}`,
  },
};

export type UsersFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  read: () => Promise<readonly UserPayload[]>;
  change: (userId: string, action: UserActionPayload, body: UserChangeRequest) => Promise<unknown>;
  newKey: () => string;
};

function userLabel(user: UserPayload): string {
  return user.login === null ? user.name : `${user.name} · ${user.login}`;
}

function userOption(user: UserPayload, index: number): SelectOption {
  const option: SelectOption = { id: user.id, label: userLabel(user), glyph: 'user' };
  if (index < NUMBERED) option.key = String(index + 1);
  if (user.state === 'deactivated') option.description = 'Deactivated';
  return option;
}

function actionOption(action: UserActionPayload): SelectOption {
  const row = ACTIONS[action];
  return { id: action, label: row.label, key: row.key, glyph: 'user' };
}

export async function runUsers(flow: UsersFlow): Promise<string> {
  await Promise.resolve();
  const users = await flow.menu.wait(flow.read());
  const picked = await flow.menu.select(users.map(userOption), { prompt: 'Users' });
  if (typeof picked !== 'string') throw new MenuCancel();
  const user = users.find((row) => row.id === picked);
  if (user === undefined) throw new MenuCancel();
  if (user.allowed_actions.length === 0) throw new UsersStopped(`Nothing can be changed for ${user.name}.`);
  const chosen = await flow.menu.select(user.allowed_actions.map(actionOption), { prompt: user.name });
  if (typeof chosen !== 'string' || !Object.hasOwn(ACTIONS, chosen)) throw new MenuCancel();
  const action = chosen as UserActionPayload;
  if (!user.allowed_actions.includes(action)) throw new MenuCancel();
  const row = ACTIONS[action];
  await confirmWith(flow, { id: action, label: row.label, glyph: 'check' }, row.confirm(user.name));
  await flow.change(user.id, action, { idempotency_key: flow.newKey() });
  return row.toast(user.name);
}
