import type { Browser, Locator } from './browser.ts';

export const DEMO_USERS = {
  frontDesk: '01JD0000000000000000000010',
  clinician: '01JD0000000000000000000012',
  owner: '01JD0000000000000000000013',
  billing: '01JD0000000000000000000014',
  manager: '01JD0000000000000000000015',
  stockFrontDesk: '01JD0000000000000000000016',
  hygienist: '01JD0000000000000000000017',
  expandedFunction: '01JD0000000000000000000018',
  dentalAssistant: '01JD0000000000000000000019',
  treatmentCoordinator: '01JD0000000000000000000020',
  outsideAccountant: '01JD0000000000000000000021',
  technicalSupport: '01JD0000000000000000000022',
} as const;

export function demoRole(page: Browser, roleName: string): Locator {
  return page.getByTestId('demo-roles').getByRole('button', { name: roleName, exact: true });
}
