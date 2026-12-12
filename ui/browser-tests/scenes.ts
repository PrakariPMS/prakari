import type { AppointmentPayload } from '../src/lib/api/types.ts';
import { REVIEWS_TITLE } from '../src/lib/menu/breakglass.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { openDayBook, openMarisolAsClinician, postQuickLine, reloadIntoPerio, signIn } from './chart.ts';
import { DEMO_USERS, demoRole } from './demo-users.ts';
import { liveBook, pressSequence, selectVisitWithKeys } from './keyboard.ts';

export const SNAPSHOT_WIDTHS = [
  { width: 1280, height: 800 },
  { width: 1600, height: 900 },
] as const;

export const DARK_COMMAND_BAR = 'rgb(23, 27, 35)';

const MARISOL = 'Marisol Vega';
const MARISOL_CHART = 'C-1001';

export type SceneScreen = 'sign-in' | 'day-book' | 'chart';

export type Scene = {
  name: string;
  screen: SceneScreen;
  dark: boolean;
  user: string | null;
  reach: (page: Browser) => Promise<void>;
};

export function snapshotName(scene: string, width: number, dark: boolean): string {
  return `${scene}-${width}${dark ? '-dark' : ''}.png`;
}

async function marisolVisit(page: Browser): Promise<AppointmentPayload> {
  const visit = (await liveBook(page)).appointments.find(
    (entry) => entry.patient_name === MARISOL && entry.chart_number === MARISOL_CHART && entry.status !== 'cancelled',
  );
  if (visit === undefined) throw new Error(`${MARISOL} ${MARISOL_CHART} has no visit on today's book`);
  return visit;
}

async function openMenu(page: Browser, keys: string[]): Promise<void> {
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await pressSequence(page, ['Control+Space', ...keys]);
}

async function signInScreen(page: Browser): Promise<void> {
  await page.open('/');
  await expect(demoRole(page, 'Front desk')).toBeVisible();
}

async function dayBook(page: Browser): Promise<void> {
  await signIn(page);
  await page.waitUntilAll(
    [
      `document.querySelectorAll('[data-testid="appointment-card"]').length > 0`,
      `document.querySelector('[data-testid="now-line"]') !== null`,
      `document.querySelector('[data-testid="now-pill"]') !== null`,
    ],
    'today visits and the now line',
  );
  await page.getByTestId('now-pill').center();
}

async function dayBookVisit(page: Browser): Promise<void> {
  await dayBook(page);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await selectVisitWithKeys(page, await marisolVisit(page));
  await expect(page.getByTestId('panel-name')).toHaveText(MARISOL);
  await expect(page.getByTestId('panel-chart')).toHaveText(MARISOL_CHART);
  await expect(page.getByTestId('visit-track')).toBeVisible();
}

async function week(page: Browser): Promise<void> {
  await signIn(page);
  await page.getByRole('button', { name: /^Week$/ }).click();
  await expect(page.getByTestId('week-view')).toHaveAttribute('aria-busy', 'false');
  await expect(page.getByTestId('week-card').first()).toBeVisible();
}

async function chart(page: Browser): Promise<void> {
  await openMarisolAsClinician(page);
  await expect(page.getByTestId('odontogram')).toBeVisible();
  await expect(page.getByTestId('quick-line')).toBeVisible();
}

async function chartMenu(page: Browser): Promise<void> {
  await chart(page);
  await page.getByTestId('chart').focus();
  await page.press('Control+Space');
  await expect(page.getByTestId('command-menu')).toBeVisible();
  await expect(page.getByTestId('menu-row-record')).toBeVisible();
}

async function perio(page: Browser): Promise<void> {
  await chart(page);
  await reloadIntoPerio(page);
}

async function ledger(page: Browser): Promise<void> {
  await dayBookVisit(page);
  await openMenu(page, ['p', 'l']);
  await expect(page.getByTestId('ledger-name')).toHaveText(MARISOL);
  await expect(page.getByTestId('ledger-header')).toBeVisible();
}

async function claims(page: Browser): Promise<void> {
  await dayBookVisit(page);
  await openMenu(page, ['p', 'm']);
  await expect(page.getByTestId('claims-name')).toHaveText(MARISOL);
  await page.waitUntilAll(
    [`document.querySelector('[data-testid="claims-empty"], [data-testid="claim-row"]') !== null`],
    'claims rows or the empty line',
  );
}

async function reports(page: Browser): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await openMenu(page, ['t', 'p']);
  await expect(page.getByTestId('report-title')).toHaveText('Production');
  await expect(page.getByTestId('report-row').first()).toBeVisible();
}

async function recall(page: Browser): Promise<void> {
  await signIn(page);
  await page.getByTestId('recall-open').click();
  await expect(page.getByTestId('recall-list')).toHaveAttribute('aria-busy', 'false');
  await expect(page.getByTestId('recall-row').first()).toBeVisible();
}

async function commandBarToast(page: Browser): Promise<void> {
  await chart(page);
  await postQuickLine(page, 'm 28', 'Missing #28', []);
  await expect(page.getByTestId('chart-toast')).toContainText('Recorded: Missing #28');
  await expect(page.getByTestId('command-bar')).toBeVisible();
}

async function patientCard(page: Browser): Promise<void> {
  await dayBookVisit(page);
  await openMenu(page, ['p', 'd']);
  await expect(page.getByTestId('patient-card-name')).toHaveText(MARISOL);
  await expect(page.getByTestId('patient-card-chart')).toHaveText(MARISOL_CHART);
}

async function daySheet(page: Browser): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await openMenu(page, ['d', 's']);
  await expect(page.getByTestId('daysheet-title')).toContainText('Day sheet');
  await expect(page.getByTestId('daysheet-net')).toBeVisible();
}

async function reviews(page: Browser): Promise<void> {
  await openDayBook(page, DEMO_USERS.manager);
  await openMenu(page, ['g', 'v']);
  await expect(page.getByTestId('reviews-title')).toHaveText(REVIEWS_TITLE);
  await page.waitUntilAll(
    [`document.querySelector('[data-testid="reviews-empty"], [data-testid="review-row"]') !== null`],
    'break-glass review rows or the empty line',
  );
}

async function keys(page: Browser): Promise<void> {
  await signIn(page);
  await page.getByTestId('daybook-bar').locator('.brand').click();
  await page.press('?');
  await expect(page.getByTestId('key-list')).toBeVisible();
  await expect(page.getByTestId('key-binding').first()).toBeVisible();
}

export const SCENES: readonly Scene[] = [
  { name: 'sign-in', screen: 'sign-in', dark: false, user: null, reach: signInScreen },
  { name: 'day-book', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: dayBook },
  { name: 'day-book-visit', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: dayBookVisit },
  { name: 'week', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: week },
  { name: 'chart', screen: 'chart', dark: true, user: DEMO_USERS.clinician, reach: chart },
  { name: 'chart-menu', screen: 'chart', dark: true, user: DEMO_USERS.clinician, reach: chartMenu },
  { name: 'perio', screen: 'chart', dark: true, user: DEMO_USERS.clinician, reach: perio },
  { name: 'ledger', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: ledger },
  { name: 'claims', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: claims },
  { name: 'reports', screen: 'day-book', dark: false, user: DEMO_USERS.manager, reach: reports },
  { name: 'recall', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: recall },
  { name: 'command-bar-toast', screen: 'chart', dark: true, user: DEMO_USERS.clinician, reach: commandBarToast },
  { name: 'patient-card', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: patientCard },
  { name: 'day-sheet', screen: 'day-book', dark: false, user: DEMO_USERS.manager, reach: daySheet },
  { name: 'reviews', screen: 'day-book', dark: false, user: DEMO_USERS.manager, reach: reviews },
  { name: 'keys', screen: 'day-book', dark: false, user: DEMO_USERS.frontDesk, reach: keys },
];
