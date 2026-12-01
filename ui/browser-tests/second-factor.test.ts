import assert from 'node:assert/strict';
import { createHmac } from 'node:crypto';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, PERMISSIONS_PROBE } from './browser.ts';
import { DENTIST_LOGIN, MANAGER_LOGIN, TEST_PASSWORD } from './credentials.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused } from './keyboard.ts';

const dentist = new Browser('prakari-second-factor-dentist', process.env.PRAKARI_DATABASE_URL ?? '');
const manager = new Browser('prakari-second-factor-manager', process.env.PRAKARI_DATABASE_URL ?? '');

const DENTIST_NAME = 'Dr. Naomi Abernathy';
const OUTSIDE_IP = '203.0.113.9';
const REQUIRED_SENTENCE =
  'Signing in from outside the office needs a second factor. Set one up on an office computer: Setup, Second factor.';
const MISMATCH_SENTENCE =
  'That code did not match. Enter the 6-digit code your authenticator app shows now.';

function decodeBase32(secret: string): Buffer {
  const bytes: number[] = [];
  let bits = 0;
  let value = 0;
  for (const ch of secret) {
    const code = ch.charCodeAt(0);
    const digit = code >= 65 && code <= 90 ? code - 65 : code - 50 + 26;
    value = (value << 5) | digit;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      bytes.push((value >> bits) & 0xff);
    }
  }
  return Buffer.from(bytes);
}

function totpFor(secret: string, unixSeconds: number): string {
  const step = Math.floor(unixSeconds / 30);
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(step));
  const digest = createHmac('sha1', decodeBase32(secret)).update(counter).digest();
  const offset = digest[19] & 0x0f;
  const binary =
    ((digest[offset] & 0x7f) << 24) |
    ((digest[offset + 1] & 0xff) << 16) |
    ((digest[offset + 2] & 0xff) << 8) |
    (digest[offset + 3] & 0xff);
  return String(binary % 1_000_000).padStart(6, '0');
}

async function setPeer(address: string | null): Promise<void> {
  const response = await dentist.request('/api/test/peer', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ address }),
  });
  assert.equal(response.status, 200);
}

async function serverUnixSeconds(): Promise<number> {
  const response = await dentist.request('/api/test/clock');
  assert.equal(response.status, 200);
  const body = (await response.json()) as { server_now: string };
  return Math.floor(Date.parse(body.server_now) / 1000);
}

async function advanceServerSeconds(seconds: number): Promise<void> {
  const response = await dentist.request('/api/test/clock', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ mode: 'advance', ms: seconds * 1000 }),
  });
  assert.equal(response.status, 200);
}

async function resetServerClock(): Promise<void> {
  await dentist.request('/api/test/clock', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ mode: 'reset' }),
  });
}

async function waitForDayBook(page: Browser): Promise<void> {
  await page.waitUntilAll(
    [page.getByTestId('operatory-header').probe('result.count === 2'), PERMISSIONS_PROBE],
    'two operatory headers and loaded permissions',
  );
}

async function submitPassword(page: Browser, login: string, password = TEST_PASSWORD): Promise<void> {
  await page.open('/');
  await expect(page.getByLabel('Login')).toBeVisible();
  await page.getByLabel('Login').fill(login);
  await page.getByLabel('Password').fill(password);
  await page.getByLabel('Password').press('Enter');
}

beforeEach(async () => {
  await setPeer(null);
  await resetServerClock();
  await dentist.reset();
  await manager.reset();
});

after(async () => {
  await setPeer(null).catch(() => {});
  await resetServerClock().catch(() => {});
  await dentist.close();
  await manager.close();
});

it('a dentist enrols TOTP in the office by keys, signs in from outside with the 6-digit code, the manager sees outside and second factor in s e, and clears it via s u f', () =>
  runKeyboardTest(
    manager,
    'a dentist enrols TOTP in the office by keys, signs in from outside with the 6-digit code, the manager sees outside and second factor in s e, and clears it via s u f',
    async () => {
      try {
        await submitPassword(dentist, DENTIST_LOGIN);
        await waitForDayBook(dentist);
        await dentist.startKeyboardOnly();

        await pressSequence(dentist, ['Control+Space', 's', 't']);
        await expect(dentist.getByTestId('menu-title')).toHaveText('Set up a second factor?');
        await dentist.press('Enter');
        await expect(dentist.getByTestId('menu-title')).toHaveText('Enter 6-digit code');
        const noteText = await dentist.getByTestId('menu-note').text();
        const secretMatch = noteText.match(/Key:\s*([A-Z2-7]{32})/);
        assert.ok(secretMatch, `expected 32-char Base32 key in ${JSON.stringify(noteText)}`);
        assert.ok(noteText.includes('otpauth://totp/Prakari:dds?secret='), noteText);
        const secret = secretMatch[1];

        const enrollCode = totpFor(secret, await serverUnixSeconds());
        await typeIntoFocused(dentist, dentist.getByTestId('menu-filter'), enrollCode);
        await dentist.press('Enter');
        await expect(dentist.getByTestId('registration-toast')).toHaveText('Second factor set up.');

        await pressSequence(dentist, ['Control+Space', 'q']);
        await expect(dentist.getByTestId('menu-confirm')).toContainText('Sign out of Prakari?');
        await dentist.press('Enter');
        await expect(dentist.getByLabel('Login')).toBeVisible();
        await dentist.endKeyboardOnly();

        await setPeer(OUTSIDE_IP);
        await submitPassword(dentist, DENTIST_LOGIN);
        await expect(dentist.getByTestId('second-factor-code')).toBeVisible();
        await expect(dentist.getByTestId('operatory-header')).toHaveCount(0);

        await dentist.startKeyboardOnly();
        await typeIntoFocused(dentist, dentist.getByTestId('second-factor-code'), '000000');
        await dentist.press('Enter');
        await expect(dentist.getByRole('alert')).toHaveText(MISMATCH_SENTENCE);
        await expect(dentist.getByTestId('second-factor-code')).toBeVisible();

        await advanceServerSeconds(30);
        const liveCode = totpFor(secret, await serverUnixSeconds());
        await typeIntoFocused(dentist, dentist.getByTestId('second-factor-code'), liveCode);
        await dentist.press('Enter');
        await waitForDayBook(dentist);
        await dentist.endKeyboardOnly();

        await setPeer(null);
        await submitPassword(manager, MANAGER_LOGIN);
        await waitForDayBook(manager);
        await manager.startKeyboardOnly();

        await pressSequence(manager, ['Control+Space', 's', 'e']);
        await expect(manager.getByTestId('menu-title')).toHaveText('Sessions');
        const labels = await manager.evaluate(() =>
          Array.from(document.querySelectorAll<HTMLButtonElement>('[data-testid^="menu-row-"] .label')).map(
            (node) => (node.textContent ?? '').trim(),
          ),
        );
        assert.ok(
          labels.some((label) =>
            new RegExp(
              `^${DENTIST_NAME.replace('.', '\\.')} · Chrome · 203\\.0\\.113\\.9 outside · since \\d{2}:\\d{2} · second factor$`,
            ).test(label),
          ),
          `outside second-factor session missing in ${JSON.stringify(labels)}`,
        );
        await manager.press('Escape');
        await expect(manager.getByTestId('command-menu')).toHaveCount(0);

        await pressSequence(manager, ['Control+Space', 's', 'u']);
        await expect(manager.getByTestId('menu-title')).toHaveText('Users');
        await manager.pressText('abernathy');
        await expect(manager.locator('[data-testid^="menu-row-"]')).toHaveCount(1);
        await manager.press('Enter');
        await expect(manager.getByTestId('menu-title')).toHaveText(DENTIST_NAME);
        await expect(manager.getByTestId('menu-row-clear_second_factor')).toContainText('Clear second factor');
        await manager.press('f');
        await expect(manager.getByTestId('menu-title')).toHaveText(`Clear ${DENTIST_NAME}'s second factor?`);
        await manager.press('Enter');
        await expect(manager.getByTestId('registration-toast')).toHaveText(
          `Cleared second factor for ${DENTIST_NAME}`,
        );

        await setPeer(OUTSIDE_IP);
        await dentist.reset();
        await submitPassword(dentist, DENTIST_LOGIN);
        await expect(dentist.getByRole('alert')).toHaveText(REQUIRED_SENTENCE);
        await expect(dentist.getByTestId('operatory-header')).toHaveCount(0);
      } finally {
        if (dentist.keyboardOnlyActive()) await dentist.endKeyboardOnly().catch(() => {});
        await setPeer(null);
        await resetServerClock();
      }
    },
    () => [],
  ));
