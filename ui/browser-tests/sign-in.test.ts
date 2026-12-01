import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { TEST_LOGIN, TEST_PASSWORD } from './credentials.ts';
import { Browser, guard } from './browser.ts';

const browser = new Browser('prakari-sign-in', process.env.PRAKARI_DATABASE_URL ?? '');

beforeEach(async () => {
  await browser.reset();
});

after(async () => {
  await browser.close();
});

it('a wrong password shows one generic message, then the right one signs a prakari-admin front desk user in to the day book', async () => {
  await guard(browser, 'a wrong password shows one generic message, then the right one signs in', async () => {
    await browser.open('/');
    assert.equal(await browser.getByTestId('demo-role').count(), 0);

    const password = browser.getByLabel('Password');
    assert.equal(await password.attribute('type'), 'password');
    assert.equal(await password.attribute('autocomplete'), 'current-password');
    assert.equal(await browser.getByLabel('Login').attribute('autocomplete'), 'username');

    await browser.getByLabel('Login').fill(TEST_LOGIN);
    await password.fill('not the password');
    await browser.getByRole('button', { name: 'Sign in' }).click();

    const alert = browser.getByRole('alert');
    await alert.waitFor({ state: 'visible' });
    assert.equal(await alert.text(), 'Login or password is incorrect.');
    assert.equal(await password.value(), '');
    assert.equal(await browser.getByTestId('operatory-header').count(), 0);

    await browser.getByLabel('Login').fill(TEST_LOGIN);
    await password.fill(TEST_PASSWORD);
    await password.press('Enter');

    const headers = browser.getByTestId('operatory-header');
    await headers.waitFor({ count: 2 });
    assert.equal(await headers.count(), 2);
    assert.ok((await headers.first().text()).includes('Op 1'));
  });
});
