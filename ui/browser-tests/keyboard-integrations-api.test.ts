import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { chartIdNamed, officeLocal, openChartAsClinician, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-integrations-api', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
}

const PNG_BASE64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';

function dicomBase64(): string {
  const bytes = Buffer.alloc(160, 0);
  bytes.write('DICM', 128, 'ascii');
  bytes.write('CBCT-IMPLANT-14-VOLUME', 132, 'ascii');
  return bytes.toString('base64');
}

function demoBaseUrl(): string {
  const url = process.env.PRAKARI_DEMO_URL;
  assert.ok(url, 'PRAKARI_DEMO_URL must be set');
  return url.replace(/\/$/, '');
}

async function openOwnerHome(): Promise<void> {
  await page.signInAs(DEMO_USERS.owner);
  await page.open('/');
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await untilRequestsSettle(page);
  await page.startKeyboardOnly();
}

async function createClientByKeyboard(options: {
  name: string;
  scopeKeys: readonly string[];
  rateLimit: string;
  envKey: 'p' | 's';
}): Promise<string> {
  await page.press('n');
  const input = page.getByTestId('menu-filter');
  await expect(page.getByTestId('menu-title')).toHaveText('API client name');
  await expect(input).toBeVisible();
  await typeIntoFocused(page, input, options.name);
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('Permission scopes');
  for (const key of options.scopeKeys) {
    await page.press(key);
  }
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('Rate limit per minute (Enter for 60)');
  if (options.rateLimit !== '60') {
    await pressSequence(page, ['Backspace', 'Backspace']);
    await typeIntoFocused(page, page.getByTestId('menu-filter'), options.rateLimit);
  }
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('Environment');
  await page.press(options.envKey);

  await expect(page.getByTestId('menu-title')).toHaveText('Create API client');
  await page.press('y');

  await expect(page.getByTestId('api-client-created-token')).toBeVisible();
  const token = (await page.getByTestId('api-client-token-value').text())?.trim() ?? '';
  assert.ok(token.length > 20, `expected issued bearer token, got ${token}`);
  return token;
}

async function selectTooth14OnChart(): Promise<void> {
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '');
  const arrows: string[] = Array.from({ length: 14 }, () => 'ArrowRight');
  await pressSequence(page, arrows);
  await expect(page.getByTestId('chart')).toHaveAttribute('data-selection', '14');
}

test('W20-02: owner creates scoped sandbox analytics API client via s a, verifies OpenAPI reference, rate limit 429, logs, and revocation', async () => {
  const specResponse = await fetch(`${demoBaseUrl()}/api/v1/openapi.json`);
  assert.equal(specResponse.status, 200);
  assert.equal(specResponse.headers.get('x-prakari-api-version'), '1');
  const spec = (await specResponse.json()) as {
    openapi: string;
    info: { version: string };
    paths: Record<string, unknown>;
  };
  assert.equal(spec.openapi, '3.1.0');
  assert.equal(spec.info.version, '1.0.0');
  assert.ok('/production' in spec.paths);
  assert.ok('/appointments' in spec.paths);
  assert.ok('/imaging/ingest' in spec.paths);

  await openOwnerHome();
  await pressSequence(page, ['Control+Space', 's', 'a']);
  await expect(page.getByTestId('api-clients-card')).toBeVisible();
  await expect(page.getByTestId('api-clients-reference')).toContainText('/api/v1/openapi.json');

  const token = await createClientByKeyboard({
    name: 'Nightly Analytics Feed',
    scopeKeys: ['1', '2'],
    rateLimit: '2',
    envKey: 's',
  });
  assert.ok(token.startsWith('pk_sandbox_'));

  const today = new Date().toISOString().slice(0, 10);
  const authHeaders = { Authorization: `Bearer ${token}` };
  const statusRes = await fetch(`${demoBaseUrl()}/api/v1/sandbox/status`, { headers: authHeaders });
  assert.equal(statusRes.status, 200);
  assert.equal(statusRes.headers.get('x-prakari-api-version'), '1');
  assert.equal(statusRes.headers.get('x-prakari-environment'), 'sandbox');

  const prodRes = await fetch(`${demoBaseUrl()}/api/v1/production?from=${today}&to=${today}`, {
    headers: authHeaders,
  });
  assert.equal(prodRes.status, 200);

  const limitedRes = await fetch(`${demoBaseUrl()}/api/v1/appointments?from=${today}&to=${today}`, {
    headers: authHeaders,
  });
  assert.equal(limitedRes.status, 429);
  assert.equal(limitedRes.headers.get('x-prakari-environment'), 'sandbox');
  const retryAfter = Number(limitedRes.headers.get('retry-after'));
  assert.ok(retryAfter >= 1 && retryAfter <= 60, `unexpected retry-after ${retryAfter}`);

  await page.press('Escape');
  await expect(page.getByTestId('api-clients-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 's', 'a']);
  await expect(page.getByTestId('api-clients-card')).toBeVisible();
  const row = page.locator('[data-testid="api-client-row"][data-highlighted="true"]');
  await expect(row).toBeVisible();
  await expect(row.locator('[data-field="name"]')).toHaveText('Nightly Analytics Feed');
  await expect(row.locator('[data-field="env"]')).toHaveText('Sandbox');
  await expect(row.locator('[data-field="requests"]')).toContainText('3 (1 limited)');
  await expect(page.locator('[data-testid="api-client-log-row"][data-rate-limited="true"]').first()).toBeVisible();

  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toContainText('Revoked API client Nightly Analytics Feed');
  await expect(row.locator('[data-field="status"]')).toHaveText('Revoked');

  const afterRevoke = await fetch(`${demoBaseUrl()}/api/v1/sandbox/status`, { headers: authHeaders });
  assert.equal(afterRevoke.status, 401);

  await page.press('Escape');
  await expect(page.getByTestId('api-clients-card')).toHaveCount(0);
});

test('W20-01: imaging bridge ingests tooth 14 radiograph and CBCT volume without manual import, shows on tooth 14, attaches to claim, and retrieves CBCT', async () => {
  await openOwnerHome();
  await pressSequence(page, ['Control+Space', 's', 'a']);
  await expect(page.getByTestId('api-clients-card')).toBeVisible();
  const bridgeToken = await createClientByKeyboard({
    name: 'Imaging Sensor Bridge',
    scopeKeys: ['4'],
    rateLimit: '60',
    envKey: 'p',
  });
  assert.ok(bridgeToken.startsWith('pk_live_'));
  await page.press('Escape');
  await expect(page.getByTestId('api-clients-card')).toHaveCount(0);

  await page.endKeyboardOnly();
  await page.reset();
  await openChartAsClinician(page, 'Marisol Vega');
  await page.startKeyboardOnly();
  const marisolChartId = await chartIdNamed(page, 'Marisol Vega');
  const today = (await officeLocal(page, new Date().toISOString())).slice(0, 10);

  await page.press(' ');
  const quickLine = page.getByTestId('quick-line');
  await expect(quickLine).toBeFocused();
  await typeIntoFocused(page, quickLine, 'd 14 demo-crn');
  await page.press('Enter');
  await expect(page.getByTestId('chart-toast')).toContainText('#14');
  await untilRequestsSettle(page);

  const paRes = await fetch(`${demoBaseUrl()}/api/v1/imaging/ingest`, {
    method: 'POST',
    headers: {
      Authorization: `Bearer ${bridgeToken}`,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({
      idempotency_key: `browser-bridge-pa-14-${Date.now()}`,
      chart_id: marisolChartId,
      tooth: '14',
      kind: 'radiograph',
      acquired_on: today,
      file_name: `bridge-pa-14-${Date.now()}.png`,
      content_base64: PNG_BASE64,
    }),
  });
  assert.equal(paRes.status, 201);
  const paBody = (await paRes.json()) as { document_id: string; kind: string; teeth: string[] };
  assert.equal(paBody.kind, 'radiograph');
  assert.deepEqual(paBody.teeth, ['14']);

  const cbctRes = await fetch(`${demoBaseUrl()}/api/v1/imaging/ingest`, {
    method: 'POST',
    headers: {
      Authorization: `Bearer ${bridgeToken}`,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({
      idempotency_key: `browser-bridge-cbct-14-${Date.now()}`,
      chart_id: marisolChartId,
      teeth: ['14'],
      kind: 'cbct',
      acquired_on: today,
      file_name: `bridge-cbct-14-${Date.now()}.dcm`,
      content_base64: dicomBase64(),
    }),
  });
  assert.equal(cbctRes.status, 201);
  const cbctBody = (await cbctRes.json()) as { document_id: string; kind: string; file_url: string };
  assert.equal(cbctBody.kind, 'cbct');

  await page.endKeyboardOnly();
  await page.reset();
  await openChartAsClinician(page, 'Marisol Vega');
  await untilRequestsSettle(page);
  await page.startKeyboardOnly();

  await selectTooth14OnChart();
  await page.press('h');
  await expect(page.getByTestId('tooth-card')).toBeVisible();
  await expect(page.getByTestId('tooth-card')).toContainText('radiograph');
  await expect(page.getByTestId('tooth-card')).toContainText('cbct');

  const cbctFileRes = await page.request(cbctBody.file_url, {
    headers: { cookie: `session=${await page.sessionCookie()}` },
  });
  assert.equal(cbctFileRes.status, 200);
  assert.equal(cbctFileRes.headers.get('x-content-type-options'), 'nosniff');
  assert.equal(cbctFileRes.headers.get('content-security-policy'), 'sandbox');
  const cbctBytes = Buffer.from(await cbctFileRes.arrayBuffer());
  assert.equal(cbctBytes.subarray(128, 132).toString('ascii'), 'DICM');

  await page.press('Escape');
  await expect(page.getByTestId('tooth-card')).toHaveCount(0);

  await page.endKeyboardOnly();
  await page.reset();
  await page.signInAs(DEMO_USERS.billing);
  await page.open('/');
  await expect(page.getByTestId('daybook-bar')).toHaveAttribute('data-permissions-read', 'true');
  await untilRequestsSettle(page);
  await page.startKeyboardOnly();

  await pressSequence(page, ['Control+Space', 'f']);
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'Marisol Vega');
  await expect(page.locator('[data-testid^="menu-row-find."]').first()).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('current-patient-name')).toHaveText('Marisol Vega');

  const peopleRes = await pageJson(page, '/api/people?q=Marisol%20Vega&limit=5');
  assert.equal(peopleRes.ok, true);
  const marisolPatientId = (peopleRes.body as Array<{ patient_id: string }>)[0].patient_id;
  const attachableRes = await pageJson(
    page,
    `/api/patients/${encodeURIComponent(marisolPatientId)}/claims/attachable-documents`,
  );
  assert.equal(attachableRes.ok, true);
  const attachable = attachableRes.body as Array<{ document_id: string; teeth: string[]; kind: string }>;
  const attachableIndex = attachable.findIndex(
    (doc) => doc.document_id === paBody.document_id && doc.kind === 'radiograph' && doc.teeth.includes('14'),
  );
  assert.ok(attachableIndex >= 0, 'bridged tooth 14 radiograph should be listed in attachable-documents');

  const claimsBeforeRes = await pageJson(
    page,
    `/api/patients/${encodeURIComponent(marisolPatientId)}/claims`,
  );
  assert.equal(claimsBeforeRes.ok, true);
  const unclaimedDays = (claimsBeforeRes.body as { unclaimed: Array<{ service_date: string }> }).unclaimed;
  const todayDayIndex = unclaimedDays.findIndex((entry) => entry.service_date === today);
  assert.ok(todayDayIndex >= 0, `expected today (${today}) in Marisol unclaimed service dates`);

  await page.press('m');
  await expect(page.getByTestId('claims-card')).toBeVisible();
  await page.press('n');
  await expect(page.getByTestId('menu-title')).toHaveText('Coverage');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Service date');
  await page.press(String(todayDayIndex + 1));
  await expect(page.getByTestId('menu-title')).toHaveText('Attachments');
  await page.press(String(attachableIndex + 1));
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toContainText('1 attachment');
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toContainText('Claim created.');
  await expect(page.getByTestId('claim-attachments')).toContainText('Radiograph #14');
  await untilRequestsSettle(page);

  const claimsAfterRes = await pageJson(
    page,
    `/api/patients/${encodeURIComponent(marisolPatientId)}/claims`,
  );
  assert.equal(claimsAfterRes.ok, true);
  const claimsAfter = (
    claimsAfterRes.body as { claims: Array<{ attachments: Array<{ document_id: string; teeth: string[] }> }> }
  ).claims;
  assert.ok(
    claimsAfter.some((claim) =>
      claim.attachments.some(
        (att) => att.document_id === paBody.document_id && att.teeth.includes('14'),
      ),
    ),
    'created claim should persist bridged tooth 14 radiograph attachment',
  );

  await page.press('Escape');
  await expect(page.getByTestId('claims-card')).toHaveCount(0);
});

test('W20-07: owner opens Integrations via s g, sees last successful sync, named role alert, unsynced records, and presses r to re-run and recover', async () => {
  await openOwnerHome();
  await pressSequence(page, ['Control+Space', 's', 'g']);
  await expect(page.getByTestId('integrations-card')).toBeVisible();

  const rows = page.getByTestId('integration-row');
  await expect(rows).toHaveCount(3);
  for (const name of ['Analytics nightly feed', 'Clearinghouse', 'Imaging bridge']) {
    const row = page.locator(`[data-testid="integration-row"][data-integration-name="${name}"]`);
    await expect(row).toBeVisible();
    const lastSuccess = (await row.locator('[data-field="last-success"]').text())?.trim() ?? '';
    assert.notEqual(lastSuccess, '');
    assert.notEqual(lastSuccess, 'Never');
  }

  const analyticsRow = page.locator(
    '[data-testid="integration-row"][data-integration-name="Analytics nightly feed"]',
  );
  await expect(analyticsRow).toHaveAttribute('data-highlighted', 'true');
  await expect(analyticsRow).toHaveAttribute('data-status', 'failing');
  await expect(analyticsRow.locator('[data-field="alert-role"]')).toHaveText('Owner');
  await expect(page.getByTestId('integration-last-error')).toContainText('Nightly analytics endpoint timed out');

  const alertRow = page.getByTestId('integration-alert-row').first();
  await expect(alertRow).toBeVisible();
  await expect(alertRow.locator('[data-field="role"]')).toHaveText('Owner');

  await expect(page.getByTestId('integration-unsynced-row')).toHaveCount(2);

  await page.press('r');
  await expect(page.getByTestId('registration-toast')).toContainText(
    'Re-ran 2 unsynced records for Analytics nightly feed',
  );
  await expect(analyticsRow).toHaveAttribute('data-status', 'healthy');
  await expect(page.getByTestId('integration-unsynced-empty')).toHaveText('All records are synced.');
  await expect(page.getByTestId('integration-alerts-empty')).toHaveText('No unread failure notifications.');

  await page.press('p');
  await expect(page.getByTestId('registration-toast')).toContainText('Paused Analytics nightly feed');
  await expect(analyticsRow).toHaveAttribute('data-status', 'paused');

  await page.press('p');
  await expect(page.getByTestId('registration-toast')).toContainText('Resumed Analytics nightly feed');
  await expect(analyticsRow).toHaveAttribute('data-status', 'healthy');

  await page.press('Escape');
  await expect(page.getByTestId('integrations-card')).toHaveCount(0);
});
