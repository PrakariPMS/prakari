import type {
  EnrollSecondFactorRequest,
  SecondFactorEnrolledPayload,
  SecondFactorSetupPayload,
} from '../api/types.ts';
import type { MenuSurface } from './controller.ts';
import { confirmWith } from './register.ts';

export const SECOND_FACTOR_START_PROMPT = 'Set up a second factor?';
export const SECOND_FACTOR_PROMPT = 'Enter 6-digit code';
export const SECOND_FACTOR_TOAST = 'Second factor set up.';

export type SecondFactorFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed' | 'wait'>;
  start: () => Promise<SecondFactorSetupPayload>;
  enroll: (body: EnrollSecondFactorRequest) => Promise<SecondFactorEnrolledPayload>;
  newKey: () => string;
};

export function secondFactorNote(setup: SecondFactorSetupPayload): string {
  return `Key: ${setup.secret}\n${setup.otpauth_uri}`;
}

export async function runSecondFactor(flow: SecondFactorFlow): Promise<string> {
  await confirmWith(
    flow,
    { id: 'start', label: 'Generate authenticator key', glyph: 'lock' },
    SECOND_FACTOR_START_PROMPT,
  );
  const setup = await flow.menu.wait(flow.start());
  const code = await flow.menu.input(SECOND_FACTOR_PROMPT, {
    confirms: true,
    note: secondFactorNote(setup),
  });
  await flow.enroll({ idempotency_key: flow.newKey(), code: code.trim() });
  return SECOND_FACTOR_TOAST;
}
