import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import { Browser, expectLocator as expect, guard } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence, visitAllowing } from './keyboard.ts';

const page = new Browser('prakari-workflows', process.env.PRAKARI_DEMO_URL ?? '');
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

test('W24-01: owner configures a workflow rule from a recipe, previews with zero writes, activates, pauses, and exports/imports a draft-first rule pack', async () => {
  await openDayBook(page, DEMO_USERS.owner);

  await pressSequence(page, ['Control+Space', 's', 'w']);
  const card = page.getByTestId('workflows-card');
  await expect(card).toBeVisible();

  await card.getByTestId('workflows-new-rule-btn').click();
  const editor = card.getByTestId('workflow-rule-editor');
  await expect(editor).toBeVisible();

  await editor.getByTestId('workflow-recipe-accepted-unscheduled-crown-followup').click();
  const uniqueSlug = `crown-recipe-${crypto.randomUUID().slice(0, 6)}`;
  await editor.getByTestId('workflow-slug-input').fill(uniqueSlug);

  await editor.getByTestId('workflow-preview-btn').click();
  await expect(editor.getByTestId('workflow-preview-results')).toContainText('Dry-run preview (zero writes)');

  const runsBefore = await pageJson(page, '/api/workflows/runs?limit=50');
  assert.equal(runsBefore.status, 200);
  const countBefore = (runsBefore.body as unknown[]).length;

  await editor.getByTestId('workflow-save-draft-btn').click();
  const row = card.locator(`[data-testid="workflow-rule-row"][data-rule-slug="${uniqueSlug}"]`);
  await expect(row).toBeVisible();
  await expect(row).toHaveAttribute('data-status', 'draft');

  await row.getByTestId('workflow-activate-btn').click();
  await expect(row).toHaveAttribute('data-status', 'active');

  await row.getByTestId('workflow-pause-btn').click();
  await expect(row).toHaveAttribute('data-status', 'paused');

  await row.getByTestId('workflow-resume-btn').click();
  await expect(row).toHaveAttribute('data-status', 'active');

  const runsAfter = await pageJson(page, '/api/workflows/runs?limit=50');
  assert.equal((runsAfter.body as unknown[]).length, countBefore);

  await card.getByTestId('workflows-tab-packs').click();
  await card.getByTestId('workflow-export-pack-btn').click();
  const exportedPre = card.getByTestId('workflow-exported-pack-json');
  await expect(exportedPre).toBeVisible();
  const exportedText = await exportedPre.text();
  assert.ok(exportedText.includes(uniqueSlug));

  await card.getByTestId('workflow-import-pack-input').fill(exportedText);
  await card.getByTestId('workflow-preview-pack-btn').click();
  await expect(card.getByTestId('workflow-pack-preview')).toContainText('Schema valid: Yes');

  await card.getByTestId('workflow-import-pack-btn').click();
  await expect(card.getByTestId('workflow-pack-imported')).toContainText('Draft state');
});

test('W24-02: arriving a patient with a premedication flag fires a deterministic in-app alert banner immediately, logs acknowledgment, and records an inspectable explainability trace', async () => {
  await openDayBook(page, DEMO_USERS.clinician);
  const book = await liveBook(page);
  const unarrived = await visitAllowing(page, 'arrive');

  const flagRes = await pageJson(page, `/api/charts/${encodeURIComponent(unarrived.chart_id)}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_history',
          kind: 'risk_flag',
          name: 'premedication',
          detail: 'Prophylactic antibiotic 1hr before visit',
        },
      ],
    },
  });
  assert.ok(flagRes.status === 200 || flagRes.status === 201 || flagRes.status === 409, JSON.stringify(flagRes.body));

  await openDayBook(page, DEMO_USERS.owner);

  const ruleSlug = `checkin-premed-${crypto.randomUUID().slice(0, 6)}`;
  const createRule = await pageJson(page, '/api/workflows/rules', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      slug: ruleSlug,
      name: 'Check-in Premed Banner',
      office_id: book.office_id,
      spec: {
        trigger: { kind: 'domain_event', event_types: ['appointment.arrived'] },
        criteria: {
          all: [{ field: 'has_premed_flag', op: 'eq', value: true }],
        },
        actions: [
          {
            kind: 'in_app_alert',
            severity: 'urgent',
            title: 'Premedication Required Before Seating',
            body: 'Confirm premedication before seating patient.',
          },
        ],
      },
    },
  });
  assert.equal(createRule.status, 201, JSON.stringify(createRule.body));
  const ruleId = (createRule.body as { id: string }).id;

  const activateRule = await pageJson(page, `/api/workflows/rules/${encodeURIComponent(ruleId)}/activate`, {
    method: 'POST',
    body: { idempotency_key: crypto.randomUUID() },
  });
  assert.equal(activateRule.status, 200, JSON.stringify(activateRule.body));

  await openDayBook(page, DEMO_USERS.frontDesk);
  const arriveRes = await pageJson(page, `/api/appointments/${encodeURIComponent(unarrived.appointment_id)}/arrive`, {
    method: 'POST',
  });
  assert.equal(arriveRes.status, 200, JSON.stringify(arriveRes.body));

  await openDayBook(page, DEMO_USERS.frontDesk);
  const banner = page.getByTestId('daybook-workflow-alerts');
  await expect(banner).toBeVisible();
  await expect(banner).toContainText('Premedication Required Before Seating');

  await banner.getByTestId('workflow-alert-ack-btn').first().click();

  await openDayBook(page, DEMO_USERS.owner);
  await pressSequence(page, ['Control+Space', 's', 'w']);
  const card = page.getByTestId('workflows-card');
  await expect(card).toBeVisible();
  await card.getByTestId('workflows-tab-runs').click();
  await expect(card.getByTestId('workflow-explainability-trace')).toBeVisible();
  await expect(card.getByTestId('workflow-explainability-trace')).toContainText('has_premed_flag');
});
