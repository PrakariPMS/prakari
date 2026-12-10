import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect } from './browser.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence, runKeyboardTest, typeIntoFocused, untilRequestsSettle } from './keyboard.ts';

const page = new Browser('prakari-ai-assistant-mcp', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, () => runKeyboardTest(page, name, run, () => []));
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

async function mcpPost(
  token: string,
  payload: Record<string, unknown>,
  sessionId?: string,
): Promise<{ status: number; sessionId: string | null; body: Record<string, unknown> | null }> {
  const headers: Record<string, string> = {
    Authorization: `Bearer ${token}`,
    'Content-Type': 'application/json',
    Accept: 'application/json',
  };
  if (sessionId) {
    headers['Mcp-Session-Id'] = sessionId;
  }
  const res = await fetch(`${demoBaseUrl()}/mcp`, {
    method: 'POST',
    headers,
    body: JSON.stringify(payload),
  });
  const text = await res.text();
  return {
    status: res.status,
    sessionId: res.headers.get('mcp-session-id'),
    body: text.trim() === '' ? null : (JSON.parse(text) as Record<string, unknown>),
  };
}

async function mcpDelete(token: string, sessionId: string): Promise<number> {
  const res = await fetch(`${demoBaseUrl()}/mcp`, {
    method: 'DELETE',
    headers: {
      Authorization: `Bearer ${token}`,
      'Mcp-Session-Id': sessionId,
    },
  });
  return res.status;
}

test('owner discovers API clients by typing mcp, mints No-PHI AI preset with config snippets, verifies read-only /mcp access, and revokes', async () => {
  await openOwnerHome();

  // Discover via "mcp" search alias in the command menu
  await page.press('Control+Space');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, 'mcp');
  await page.press('Enter');

  await expect(page.getByTestId('api-clients-card')).toBeVisible();
  await expect(page.getByTestId('api-clients-mcp-url')).toContainText('/mcp');

  // Create Preset 1: Practice Analytics (No PHI · Read-Only)
  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('AI assistant access level');
  await page.press('1');

  await expect(page.getByTestId('menu-title')).toHaveText('AI assistant name');
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('Create AI assistant token');
  await page.press('y');

  await expect(page.getByTestId('api-client-created-token')).toBeVisible();
  const token = (await page.getByTestId('api-client-token-value').text())?.trim() ?? '';
  assert.ok(token.startsWith('pk_sandbox_'), `expected pk_sandbox_ token, got ${token}`);

  await expect(page.getByTestId('mcp-no-phi-badge')).toBeVisible();
  await expect(page.getByTestId('mcp-phi-warning')).toHaveCount(0);
  await expect(page.getByTestId('mcp-tls-warning')).toBeVisible();
  await expect(page.getByTestId('mcp-lan-note')).toBeVisible();

  const expectedUrl = `${demoBaseUrl()}/mcp`;
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(
    `claude mcp add --transport http prakari ${expectedUrl}`,
  );
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(token);

  // Switch client config tabs via pointer
  await page.endKeyboardOnly();
  await page.getByTestId('mcp-tab-cursor').click();
  await expect(page.getByTestId('mcp-config-snippet')).toContainText('"mcpServers"');
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(expectedUrl);
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(`Bearer ${token}`);

  await page.getByTestId('mcp-tab-claude-desktop').click();
  await expect(page.getByTestId('mcp-config-snippet')).toContainText('mcp-remote');
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(token);

  await page.getByTestId('mcp-desktop-stdio').click();
  await expect(page.getByTestId('mcp-config-snippet')).toContainText('prakari-admin');
  await expect(page.getByTestId('mcp-config-snippet')).toContainText('mcp-stdio');
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(token);

  await page.getByTestId('mcp-tab-http').click();
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(`URL: ${expectedUrl}`);
  await expect(page.getByTestId('mcp-config-snippet')).toContainText(`Bearer ${token}`);

  // Verify live POST /mcp behavior with the issued No-PHI token
  const initRes = await mcpPost(token, {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: {
      protocolVersion: '2025-06-18',
      capabilities: {},
      clientInfo: { name: 'browser-e2e', version: '1.0.0' },
    },
  });
  assert.equal(initRes.status, 200);
  assert.ok(initRes.body && 'result' in initRes.body, 'expected initialize result');
  assert.ok(initRes.sessionId, 'expected Mcp-Session-Id header on initialize');

  const notifyRes = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      method: 'notifications/initialized',
    },
    initRes.sessionId ?? undefined,
  );
  assert.equal(notifyRes.status, 202);

  const listRes = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 2,
      method: 'tools/list',
      params: {},
    },
    initRes.sessionId ?? undefined,
  );
  assert.equal(listRes.status, 200);
  const tools = (
    (listRes.body?.result as { tools: Array<{ name: string }> } | undefined)?.tools ?? []
  ).map((tool) => tool.name);
  assert.ok(tools.includes('get_practice_scorecard'), `expected get_practice_scorecard in ${tools.join(', ')}`);
  assert.ok(!tools.includes('get_patient_summary'), 'No-PHI token must not list get_patient_summary');
  assert.ok(!tools.includes('set_session_phi_mode'), 'No-PHI token must not list set_session_phi_mode');
  assert.ok(!tools.includes('reserve_appointment'), 'read-only token must not list write tools');

  const readRes = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 3,
      method: 'tools/call',
      params: { name: 'get_practice_scorecard', arguments: {} },
    },
    initRes.sessionId ?? undefined,
  );
  assert.equal(readRes.status, 200);
  assert.equal((readRes.body?.result as { isError?: boolean } | undefined)?.isError, false);

  const writeRes = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 4,
      method: 'tools/call',
      params: {
        name: 'reserve_appointment',
        arguments: {
          idempotency_key: 'e2e-blocked-write-1',
          patient_id: 'unknown',
          office_id: 'unknown',
          starts_local: '2026-12-10T09:00:00',
          ends_local: '2026-12-10T09:30:00',
        },
      },
    },
    initRes.sessionId ?? undefined,
  );
  assert.equal(writeRes.status, 200);
  const writeErr = writeRes.body?.error as { code?: number; data?: { code?: string } } | undefined;
  assert.equal(writeErr?.code, -32003);
  assert.equal(writeErr?.data?.code, 'sandbox_write_blocked');

  // Revoke and verify immediate 401 on /mcp
  await page.startKeyboardOnly();
  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toContainText(
    'Revoked API client AI Assistant (No PHI)',
  );

  const revokedRes = await mcpPost(token, {
    jsonrpc: '2.0',
    id: 5,
    method: 'tools/list',
    params: {},
  });
  assert.equal(revokedRes.status, 401);

  await page.press('Escape');
  await expect(page.getByTestId('api-clients-card')).toHaveCount(0);
});

test('owner mints Full Practice Q&A preset with HIPAA-sanitized default, verifies per-session doctor override and DELETE /mcp reset, and revokes', async () => {
  await openOwnerHome();
  await pressSequence(page, ['Control+Space', 's', 'a']);
  await expect(page.getByTestId('api-clients-card')).toBeVisible();

  await page.press('a');
  await expect(page.getByTestId('menu-title')).toHaveText('AI assistant access level');
  await page.press('2');

  await expect(page.getByTestId('menu-title')).toHaveText('AI assistant name');
  await page.press('Enter');

  await expect(page.getByTestId('menu-title')).toHaveText('Confirm HIPAA / BAA access');
  await page.press('y');

  await expect(page.getByTestId('api-client-created-token')).toBeVisible();
  const token = (await page.getByTestId('api-client-token-value').text())?.trim() ?? '';
  assert.ok(token.startsWith('pk_sandbox_'), `expected pk_sandbox_ token, got ${token}`);

  await expect(page.getByTestId('mcp-phi-warning')).toBeVisible();
  await expect(page.getByTestId('mcp-phi-warning')).toContainText('HIPAA-sanitized by default');
  await expect(page.getByTestId('mcp-no-phi-badge')).toHaveCount(0);

  // Initialize session and capture Mcp-Session-Id
  const initRes = await mcpPost(token, {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: {
      protocolVersion: '2025-06-18',
      capabilities: {},
      clientInfo: { name: 'browser-e2e', version: '1.0.0' },
    },
  });
  assert.equal(initRes.status, 200);
  const sessionId = initRes.sessionId;
  assert.ok(sessionId && sessionId.length > 0, 'expected Mcp-Session-Id header');

  const listRes = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 2,
      method: 'tools/list',
      params: {},
    },
    sessionId,
  );
  assert.equal(listRes.status, 200);
  const tools = (
    (listRes.body?.result as { tools: Array<{ name: string }> } | undefined)?.tools ?? []
  ).map((tool) => tool.name);
  for (const expected of [
    'get_practice_scorecard',
    'get_morning_huddle',
    'get_patient_summary',
    'search_patients',
    'set_session_phi_mode',
    'find_recall_candidates',
    'get_claim_followup_context',
  ]) {
    assert.ok(tools.includes(expected), `expected ${expected} in ${tools.join(', ')}`);
  }
  assert.ok(!tools.includes('reserve_appointment'), 'read-only token must not list write tools');

  // Default session mode MUST be HIPAA-sanitized (initials only)
  const sanitizedSearch = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 3,
      method: 'tools/call',
      params: { name: 'search_patients', arguments: { query: 'Marisol Vega' } },
    },
    sessionId,
  );
  assert.equal(sanitizedSearch.status, 200);
  const sanitizedPayload = (
    sanitizedSearch.body?.result as {
      isError?: boolean;
      structuredContent?: {
        phi_disclosure_mode?: string;
        phi_sanitized?: boolean;
        patients?: Array<{ display_name: string }>;
      };
    }
  )?.structuredContent;
  assert.equal(sanitizedPayload?.phi_disclosure_mode, 'sanitized');
  assert.equal(sanitizedPayload?.phi_sanitized, true);
  assert.equal(sanitizedPayload?.patients?.[0]?.display_name, 'M. V.');
  assert.ok(
    !JSON.stringify(sanitizedSearch.body).includes('Marisol Vega'),
    'sanitized default must not leak full patient name',
  );

  // Doctor overrides session to first_last_initial
  const firstInitialOverride = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 4,
      method: 'tools/call',
      params: {
        name: 'set_session_phi_mode',
        arguments: {
          mode: 'first_last_initial',
          confirmed_by_doctor: true,
          reason: 'Doctor reviewing today diagnoses',
        },
      },
    },
    sessionId,
  );
  assert.equal(firstInitialOverride.status, 200);
  assert.equal((firstInitialOverride.body?.result as { isError?: boolean } | undefined)?.isError, false);

  const firstInitialSearch = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 5,
      method: 'tools/call',
      params: { name: 'search_patients', arguments: { query: 'Marisol Vega' } },
    },
    sessionId,
  );
  const firstInitialPayload = (
    firstInitialSearch.body?.result as {
      structuredContent?: {
        phi_disclosure_mode?: string;
        phi_sanitized?: boolean;
        patients?: Array<{ display_name: string }>;
      };
    }
  )?.structuredContent;
  assert.equal(firstInitialPayload?.phi_disclosure_mode, 'first_last_initial');
  assert.equal(firstInitialPayload?.phi_sanitized, true);
  assert.equal(firstInitialPayload?.patients?.[0]?.display_name, 'Marisol V.');

  // Doctor overrides session to full
  const fullOverride = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 6,
      method: 'tools/call',
      params: {
        name: 'set_session_phi_mode',
        arguments: {
          mode: 'full',
          confirmed_by_doctor: true,
          reason: 'Doctor reviewing pre-visit chart summary',
        },
      },
    },
    sessionId,
  );
  assert.equal(fullOverride.status, 200);
  assert.equal((fullOverride.body?.result as { isError?: boolean } | undefined)?.isError, false);

  const fullSearch = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 7,
      method: 'tools/call',
      params: { name: 'search_patients', arguments: { query: 'Marisol Vega' } },
    },
    sessionId,
  );
  const fullPayload = (
    fullSearch.body?.result as {
      structuredContent?: {
        phi_disclosure_mode?: string;
        phi_sanitized?: boolean;
        patients?: Array<{ display_name: string }>;
      };
    }
  )?.structuredContent;
  assert.equal(fullPayload?.phi_disclosure_mode, 'full');
  assert.equal(fullPayload?.phi_sanitized, false);
  assert.equal(fullPayload?.patients?.[0]?.display_name, 'Marisol Vega');

  // DELETE /mcp tears down the session and reverts subsequent calls to sanitized
  const deleteStatus = await mcpDelete(token, sessionId);
  assert.equal(deleteStatus, 204);

  const afterResetSearch = await mcpPost(
    token,
    {
      jsonrpc: '2.0',
      id: 8,
      method: 'tools/call',
      params: { name: 'search_patients', arguments: { query: 'Marisol Vega' } },
    },
    sessionId,
  );
  const afterResetPayload = (
    afterResetSearch.body?.result as {
      structuredContent?: {
        phi_disclosure_mode?: string;
        phi_sanitized?: boolean;
        patients?: Array<{ display_name: string }>;
      };
    }
  )?.structuredContent;
  assert.equal(afterResetPayload?.phi_disclosure_mode, 'sanitized');
  assert.equal(afterResetPayload?.phi_sanitized, true);
  assert.equal(afterResetPayload?.patients?.[0]?.display_name, 'M. V.');

  // Write tools remain blocked on sandbox read-only tokens
  const writeRes = await mcpPost(token, {
    jsonrpc: '2.0',
    id: 9,
    method: 'tools/call',
    params: {
      name: 'reserve_appointment',
      arguments: {
        idempotency_key: 'e2e-blocked-write-2',
        patient_id: 'unknown',
        office_id: 'unknown',
        starts_local: '2026-12-10T09:00:00',
        ends_local: '2026-12-10T09:30:00',
      },
    },
  });
  assert.equal(writeRes.status, 200);
  const writeErr = writeRes.body?.error as { code?: number; data?: { code?: string } } | undefined;
  assert.equal(writeErr?.code, -32003);
  assert.equal(writeErr?.data?.code, 'sandbox_write_blocked');

  await page.press('x');
  await expect(page.getByTestId('registration-toast')).toContainText(
    'Revoked API client AI Assistant (Full Read-Only)',
  );

  const revokedRes = await mcpPost(token, {
    jsonrpc: '2.0',
    id: 10,
    method: 'tools/list',
    params: {},
  });
  assert.equal(revokedRes.status, 401);

  await page.press('Escape');
  await expect(page.getByTestId('api-clients-card')).toHaveCount(0);
});
