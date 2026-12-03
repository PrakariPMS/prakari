import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { OutboundMessagingStatusPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { pressSequence } from './keyboard.ts';

const page = new Browser('prakari-outbound-messaging-pause', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

function test(name: string, run: () => Promise<void>): void {
  it(name, async () => {
    await guard(page, name, run);
  });
}

test('PK-864: owner pauses and resumes global outbound patient messaging from IntegrationsCard', async () => {
  await openDayBook(page, DEMO_USERS.owner);

  await pressSequence(page, ['Control+Space', 's', 'g']);
  const card = page.getByTestId('integrations-card');
  await expect(card).toBeVisible();

  const banner = card.getByTestId('outbound-messaging-banner');
  await expect(banner).toBeVisible();
  await expect(banner).toHaveAttribute('data-paused', 'false');
  await expect(card.getByTestId('outbound-messaging-state')).toHaveText('Outbound patient messaging active');

  await card.getByTestId('outbound-messaging-toggle').click();
  await expect(banner).toHaveAttribute('data-paused', 'true');
  await expect(card.getByTestId('outbound-messaging-state')).toHaveText('Outbound patient messaging paused');

  const pausedStatus = (await pageJson(page, '/api/messaging/outbound-pause'))
    .body as OutboundMessagingStatusPayload;
  assert.equal(pausedStatus.paused, true);

  await card.getByTestId('outbound-messaging-toggle').click();
  await expect(banner).toHaveAttribute('data-paused', 'false');
  await expect(card.getByTestId('outbound-messaging-state')).toHaveText('Outbound patient messaging active');

  const resumedStatus = (await pageJson(page, '/api/messaging/outbound-pause'))
    .body as OutboundMessagingStatusPayload;
  assert.equal(resumedStatus.paused, false);
});

test('PK-865: owner exports non-PHI support diagnostics snapshot from IntegrationsCard', async () => {
  await openDayBook(page, DEMO_USERS.owner);

  await pressSequence(page, ['Control+Space', 's', 'g']);
  const card = page.getByTestId('integrations-card');
  await expect(card).toBeVisible();

  const btn = card.getByTestId('export-diagnostics-btn');
  await expect(btn).toBeVisible();
  await btn.click();

  await expect(page.getByTestId('registration-toast')).toHaveText(
    'Exported non-PHI support diagnostics snapshot.',
  );

  const snap = await pageJson(page, '/api/diagnostics/snapshot');
  assert.equal(snap.status, 200);
  const text = JSON.stringify(snap.body);
  assert.ok(text.includes('prakari.support_diagnostics/v1'));
  assert.equal(text.includes('Marisol Vega'), false);
});
