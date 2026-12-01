import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard, type FetchRule } from './browser.ts';
import { delay, signIn } from './chart.ts';
import { demoRole } from './demo-users.ts';
import { liveBook, pressSequence, untilRequestsSettle } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';

const page = new Browser('prakari-sign-out', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const { liveLedger, patientWithCompleted, makeCurrent, openLedger } = ledgerKit(page);

const OLD_PAGE = 'globalThis.__oldPage';
const TOAST_LOG = 'globalThis.__toastLog';
const POLL_MS = 50;
const POLL_BUDGET_MS = 8_000;
const UNAUTHENTICATED = { status: 401, body: { error: 'unauthenticated', message: null } };

function test(name: string, run: () => Promise<void>): void {
  it(name, () => guard(page, name, async () => {
    try {
      await run();
    } finally {
      await page.setFetchRules([]).catch(() => undefined);
    }
  }));
}

async function until<T>(what: string, read: () => Promise<T>, expected: T): Promise<void> {
  const deadline = Date.now() + POLL_BUDGET_MS;
  let seen = await read();
  while (JSON.stringify(seen) !== JSON.stringify(expected)) {
    if (Date.now() > deadline) assert.deepEqual(seen, expected, what);
    await delay(POLL_MS);
    seen = await read();
  }
}

async function recordToasts(): Promise<void> {
  await page.evalScript(`(() => {
    ${TOAST_LOG} = [];
    const note = () => {
      const node = document.querySelector('[data-testid="registration-toast"]');
      const text = node === null ? null : node.textContent.trim();
      if (text !== null && ${TOAST_LOG}[${TOAST_LOG}.length - 1] !== text) ${TOAST_LOG}.push(text);
    };
    new MutationObserver(note).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  })()`);
}

async function toastsSeen(): Promise<string[]> {
  return (await page.evalScript(`${TOAST_LOG} || []`)).result as string[];
}

async function markPage(): Promise<void> {
  await page.evalScript(`${OLD_PAGE} = true`);
}

async function pageIsOld(): Promise<boolean> {
  return (await page.evalScript(`${OLD_PAGE} === true`)).result === true;
}

async function requestsMatching(urlPart: string, cursor: number): Promise<number> {
  return (await page.fetchLog()).slice(cursor).filter((entry) => entry.method === 'GET' && entry.url.includes(urlPart)).length;
}

async function holdOne(urlPart: string, respond?: FetchRule['respond']): Promise<void> {
  await page.setFetchRules([{ method: 'GET', urlIncludes: urlPart, holdFirst: true, holdUntilReleased: true, respond }]);
}

async function signOutByKeys(): Promise<void> {
  await pressSequence(page, ['Control+Space', 'q']);
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Enter');
}

async function signOutFromAccount(): Promise<void> {
  await page.getByRole('button', { name: 'Account' }).click();
  await page.getByRole('menuitem', { name: 'Sign out' }).click();
  await expect(page.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
  await page.press('Enter');
}

async function signInAgain(): Promise<void> {
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  await demoRole(page, 'Front desk').click();
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
}

async function releaseAndSettle(): Promise<void> {
  await page.releaseHold();
  await untilRequestsSettle(page);
}

async function heldPatientCardRead(respond?: FetchRule['respond']): Promise<void> {
  await signIn(page);
  const visit = (await liveBook(page)).appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit);
  await makeCurrent(visit.patient_id);
  await holdOne('/registration', respond);
  await markPage();
  const cursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await until('the card read is in flight', () => requestsMatching('/registration', cursor), 1);
  await signOutByKeys();
  await signInAgain();
  await recordToasts();
}

test('a patient card read refused as unauthenticated after sign-out and a new sign-in does not sign the next user out', async () => {
  await heldPatientCardRead(UNAUTHENTICATED);
  await releaseAndSettle();
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
  await expect(demoRole(page, 'Front desk')).toHaveCount(0);
  assert.deepEqual(await toastsSeen(), []);
});

test('a patient card read answered after sign-out and a new sign-in shows the next user no card and no toast', async () => {
  await heldPatientCardRead();
  await releaseAndSettle();
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
  await expect(page.getByTestId('patient-card')).toHaveCount(0);
  await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  assert.deepEqual(await toastsSeen(), []);
});

test('a ledger read held behind a closed menu across sign-out and a new sign-in posts no charges under the next user', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  assert.equal((await liveLedger(patient.patient_id)).uncharged.length, 1);
  await makeCurrent(patient.patient_id);
  await openLedger();
  await holdOne(`/api/patients/${patient.patient_id}/ledger`);
  await markPage();
  const cursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await until('the ledger read is in flight', () => requestsMatching(`/api/patients/${patient.patient_id}/ledger`, cursor), 1);
  await page.locator('[data-testid="ledger-card"] .close').click();
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.getByTestId('find-patient-button').click();
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await page.getByRole('button', { name: 'Close menu' }).click();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await signOutFromAccount();
  await signInAgain();
  await recordToasts();
  await releaseAndSettle();
  const stored = await liveLedger(patient.patient_id);
  assert.equal(stored.uncharged.length, 1);
  assert.deepEqual(stored.rows, []);
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await expect(page.getByTestId('registration-toast')).toHaveCount(0);
  assert.deepEqual(await toastsSeen(), []);
});

test('a ledger read held behind a closed menu and refused as unauthenticated after sign-out and a new sign-in does not sign the next user out', async () => {
  await signIn(page);
  const patient = await patientWithCompleted([{ tooth: '30', surfaces: null }]);
  await makeCurrent(patient.patient_id);
  await openLedger();
  await holdOne(`/api/patients/${patient.patient_id}/ledger`, UNAUTHENTICATED);
  const cursor = await page.fetchCursor();
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await until('the ledger read is in flight', () => requestsMatching(`/api/patients/${patient.patient_id}/ledger`, cursor), 1);
  await page.locator('[data-testid="ledger-card"] .close').click();
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);
  await page.getByTestId('find-patient-button').click();
  await expect(page.getByTestId('menu-title')).toHaveText('Find patient');
  await page.getByRole('button', { name: 'Close menu' }).click();
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
  await signOutFromAccount();
  await signInAgain();
  await releaseAndSettle();
  await expect(page.getByTestId('operatory-header').first()).toBeVisible();
  await expect(demoRole(page, 'Front desk')).toHaveCount(0);
});

test('signing out leaves no route in the address and a page with nothing the last user started', async () => {
  await signIn(page);
  const visit = (await liveBook(page)).appointments.find((entry) => entry.status !== 'cancelled');
  assert.ok(visit);
  await makeCurrent(visit.patient_id);
  assert.equal((await page.evalScript('location.hash')).result, `#patient=${visit.patient_id}`);
  await markPage();
  assert.equal(await pageIsOld(), true);
  await signOutByKeys();
  await expect(demoRole(page, 'Front desk')).toBeVisible();
  assert.equal((await page.evalScript('location.hash')).result, '');
  assert.equal(await pageIsOld(), false);
  await expect(page.getByTestId('current-patient')).toHaveCount(0);
});
