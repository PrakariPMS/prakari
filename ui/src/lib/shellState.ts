import type { OfficePayload } from './api/types.ts';
import { getContext, setContext } from 'svelte';
import type { CurrentPatient } from './menu/model';

export type DirectPermission =
  | 'patient.view'
  | 'patient.edit'
  | 'patient.merge'
  | 'schedule.view'
  | 'schedule.book'
  | 'schedule.flow'
  | 'chart.view'
  | 'chart.record'
  | 'chart.complete'
  | 'chart.correct_any'
  | 'plan.write'
  | 'note.view'
  | 'note.write'
  | 'note.sign'
  | 'money.view_ledger'
  | 'money.charge'
  | 'money.receive'
  | 'money.deposit'
  | 'money.adjust'
  | 'money.reverse_any'
  | 'money.close_period'
  | 'money.refund'
  | 'claim.view'
  | 'claim.prepare'
  | 'claim.adjudicate'
  | 'claim.post_payment'
  | 'report.production'
  | 'report.financial'
  | 'setup.office'
  | 'setup.catalog'
  | 'setup.fees'
  | 'users.manage'
  | 'security.admin'
  | 'security.audit_view'
  | 'phi.view_identifiers'
  | 'phi.export'
  | 'import.run'
  | 'breakglass.use'
  | 'breakglass.review';

export type ShellState = {
  privacy(): boolean;
  togglePrivacy(): void;
  officeId(): string | null;
  setOfficeId(id: string): void;
  current(): CurrentPatient | null;
  adopt(next: CurrentPatient): void;
  holds(directPermission: DirectPermission): boolean;
  locked(): boolean;
};

const SHELL_STATE = Symbol('shell-state');

export function provideShellState(state: ShellState): void {
  setContext(SHELL_STATE, state);
}

export function useShellState(): ShellState {
  return getContext<ShellState>(SHELL_STATE);
}

export function officeFor(offices: readonly OfficePayload[], officeId: string | null): OfficePayload | undefined {
  return officeId === null ? offices[0] : offices.find((office) => office.id === officeId);
}
