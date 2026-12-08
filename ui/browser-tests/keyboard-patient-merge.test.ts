import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type {
  LedgerPayload,
  RegisteredPatientPayload,
} from '../src/lib/api/types.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { officeLocal, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';

const page = new Browser('prakari-keyboard-patient-merge', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

type DuplicateFixture = {
  lastName: string;
  sourceFirst: string;
  targetFirst: string;
  sourceFull: string;
  targetFull: string;
  sourceEmail: string;
  sourcePatient: RegisteredPatientPayload;
  targetPatient: RegisteredPatientPayload;
};

async function seedDuplicatePair(prefix: string, phoneSuffix: string): Promise<DuplicateFixture> {
  const tag = crypto.randomUUID().slice(0, 8);
  const lastName = `${prefix}${tag}`;
  const sourceFirst = 'Alana';
  const targetFirst = 'Alanna';
  const sourceFull = `${sourceFirst} ${lastName}`;
  const targetFull = `${targetFirst} ${lastName}`;
  const sourceEmail = `alana.${tag}@example.test`;

  const book = await liveBook(page);
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200);
  const serverNow = (session.body as { server_now: string }).server_now;
  const today = (await officeLocal(page, serverNow)).slice(0, 10);

  const sourceRes = await pageJson(page, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: {
        first_name: sourceFirst,
        last_name: lastName,
        birth_date: '1986-04-18',
        mobile_phone: `+1555019${phoneSuffix}01`,
        email: sourceEmail,
      },
    },
  });
  assert.equal(sourceRes.status, 201, JSON.stringify(sourceRes.body));
  const sourcePatient = sourceRes.body as RegisteredPatientPayload;

  const targetRes = await pageJson(page, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: book.office_id,
      person: {
        first_name: targetFirst,
        last_name: lastName,
        birth_date: '1986-04-18',
        mobile_phone: `+1555019${phoneSuffix}02`,
        email: null,
      },
      duplicate_override: 'Intentional duplicate fixture for merge verification',
    },
  });
  assert.equal(targetRes.status, 201, JSON.stringify(targetRes.body));
  const targetPatient = targetRes.body as RegisteredPatientPayload;

  const formRes = await pageJson(page, `/api/patients/${sourcePatient.patient_id}/forms/hipaa-refusal`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      reason: 'patient_refused',
      note: 'Declined at intake desk',
      signed_on: today,
    },
  });
  assert.ok(formRes.ok, JSON.stringify(formRes.body));

  const recallRes = await pageJson(page, `/api/patients/${sourcePatient.patient_id}/recall-plan`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      interval_months: 6,
      kind: 'prophy',
      restart: true,
    },
  });
  assert.ok(recallRes.ok, JSON.stringify(recallRes.body));

  const payRes = await pageJson(page, `/api/patients/${sourcePatient.patient_id}/receipts`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      tender: 'card',
      amount_cents: 4500,
    },
  });
  assert.ok(payRes.ok, JSON.stringify(payRes.body));

  return {
    lastName,
    sourceFirst,
    targetFirst,
    sourceFull,
    targetFull,
    sourceEmail,
    sourcePatient,
    targetPatient,
  };
}

async function findPatientByKeys(query: string, expectedTitle: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, query);
  const firstMatch = page.locator('[data-testid^="menu-row-find."]').first();
  await expect(firstMatch).toBeVisible();
  await expect(firstMatch).toContainText(expectedTitle);
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText(expectedTitle);
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await page.press('Escape');
  await expect(page.getByTestId('command-menu')).toHaveCount(0);
}

test('W1-11: office manager previews, swaps direction, and merges duplicate patients via command menu with combined history, stale-link redirect jump, and permission gating', async () => {
  const mergeReason = 'Duplicate walk-in registration consolidated';

  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const fixture = await seedDuplicatePair('MergeKey', '11');

  await page.startKeyboardOnly();
  await findPatientByKeys(`${fixture.sourceFirst} ${fixture.lastName}`, fixture.sourceFull);
  await pressSequence(page, ['Control+Space', 'p', 'd']);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('patient-card-name')).toHaveText(fixture.sourceFull);
  await expect(page.getByTestId('patient-card-merge-button')).toHaveCount(0);
  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);

  const deniedCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p']);
  const deniedRow = page.getByTestId('menu-row-patient.merge');
  await expect(deniedRow).toBeVisible();
  await expect(deniedRow).toHaveAttribute('aria-disabled', 'true');
  await expect(deniedRow).toContainText('Needs patient merge access');
  await page.press('2');
  await page.press('Escape');
  await page.press('Escape');
  const deniedMergeCalls = (await page.fetchLog())
    .slice(deniedCursor)
    .filter((entry) => entry.url.includes('/api/patients/merge'));
  assert.deepEqual(deniedMergeCalls, []);

  const forbiddenPreview = await pageJson(page, '/api/patients/merge/preview', {
    method: 'POST',
    body: {
      source_patient_id: fixture.sourcePatient.patient_id,
      target_patient_id: fixture.targetPatient.patient_id,
    },
  });
  assert.equal(forbiddenPreview.status, 403);

  const forbiddenMerge = await pageJson(page, '/api/patients/merge', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      source_patient_id: fixture.sourcePatient.patient_id,
      target_patient_id: fixture.targetPatient.patient_id,
      reason: 'Unauthorized attempt',
    },
  });
  assert.equal(forbiddenMerge.status, 403);

  await openDayBook(page, DEMO_USERS.manager);
  await page.startKeyboardOnly();
  await findPatientByKeys(`${fixture.sourceFirst} ${fixture.lastName}`, fixture.sourceFull);

  const previewCursor = await page.fetchCursor();
  await pressSequence(page, ['Control+Space', 'p', '2']);
  const searchPrompt = page.getByTestId('menu-filter');
  await expect(searchPrompt).toBeVisible();
  await typeIntoFocused(page, searchPrompt, fixture.lastName);
  await page.press('Enter');
  await expect(page.getByTestId(`menu-row-${fixture.targetPatient.patient_id}`)).toBeVisible();
  await page.press('1');
  const previewPost = await waitForFetch(page, previewCursor, '/api/patients/merge/preview', 'POST');
  assert.equal(previewPost.status, 200);

  await expect(page.getByTestId('patient-merge-card')).toBeVisible();
  await expect(page.getByTestId('merge-source-name')).toHaveText(fixture.sourceFull);
  await expect(page.getByTestId('merge-source-dob')).toHaveText('1986-04-18');
  await expect(page.getByTestId('merge-source-email')).toHaveText(fixture.sourceEmail);
  await expect(page.getByTestId('merge-source-credit')).toHaveText('$45.00');
  await expect(page.getByTestId('merge-source-charts')).toHaveText('1');
  await expect(page.getByTestId('merge-source-documents')).toHaveText('0');
  await expect(page.getByTestId('merge-target-name')).toHaveText(fixture.targetFull);
  await expect(page.getByTestId('merge-target-email')).toHaveText('—');
  await expect(page.getByTestId('merge-confirm-button')).toHaveAttribute('disabled', '');

  const swapCursor = await page.fetchCursor();
  await page.press('s');
  const swapped = await waitForFetch(page, swapCursor, '/api/patients/merge/preview', 'POST');
  assert.equal(swapped.status, 200);
  await expect(page.getByTestId('merge-source-name')).toHaveText(fixture.targetFull);
  await expect(page.getByTestId('merge-target-name')).toHaveText(fixture.sourceFull);

  const swapBackCursor = await page.fetchCursor();
  await page.press('s');
  const swappedBack = await waitForFetch(page, swapBackCursor, '/api/patients/merge/preview', 'POST');
  assert.equal(swappedBack.status, 200);
  await expect(page.getByTestId('merge-source-name')).toHaveText(fixture.sourceFull);
  await expect(page.getByTestId('merge-target-name')).toHaveText(fixture.targetFull);

  const cancelCursor = await page.fetchCursor();
  await page.press('Escape');
  await expect(page.getByTestId('patient-merge-card')).toHaveCount(0);
  const cancelPosts = (await page.fetchLog())
    .slice(cancelCursor)
    .filter((entry) => entry.url.endsWith('/api/patients/merge') && entry.method === 'POST');
  assert.deepEqual(cancelPosts, []);

  await pressSequence(page, ['Control+Space', 'p', '2']);
  await expect(page.getByTestId('menu-filter')).toBeVisible();
  await typeIntoFocused(page, page.getByTestId('menu-filter'), fixture.lastName);
  await page.press('Enter');
  await expect(page.getByTestId(`menu-row-${fixture.targetPatient.patient_id}`)).toBeVisible();
  await page.press('1');
  await expect(page.getByTestId('patient-merge-card')).toBeVisible();

  await page.press('r');
  const reasonInput = page.getByTestId('merge-reason-input');
  await expect(reasonInput).toBeFocused();
  await typeIntoFocused(page, reasonInput, mergeReason);
  await expect(page.locator('[data-testid="merge-confirm-button"]:not([disabled])')).toHaveCount(1);

  const mergeCursor = await page.fetchCursor();
  await page.press('Enter');
  const mergePost = await waitForFetch(page, mergeCursor, '/api/patients/merge', 'POST');
  assert.equal(mergePost.status, 200);

  await expect(page.getByTestId('patient-merge-card')).toHaveCount(0);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('patient-card-name')).toHaveText(fixture.targetFull);
  await expect(page.getByTestId('patient-card-email')).toHaveText(fixture.sourceEmail);
  await expect(page.getByTestId('patient-card-recall')).toContainText('6 months');
  await expect(page.getByTestId('patient-card-form-hipaa_acknowledgment')).toContainText('Declined');
  await expect(page.getByTestId('patient-merged-banner')).toHaveCount(0);
  await expect(page.getByTestId('registration-toast')).toContainText(
    `Merged ${fixture.sourceFull} into ${fixture.targetFull}`,
  );

  const ledgerRes = await pageJson(page, `/api/patients/${fixture.targetPatient.patient_id}/ledger`);
  assert.equal(ledgerRes.status, 200, JSON.stringify(ledgerRes.body));
  const ledger = ledgerRes.body as LedgerPayload;
  assert.equal(ledger.credit_cents, 4500);
  assert.equal(ledger.balance_cents, 0);

  await page.press('Escape');
  await expect(page.getByTestId('patient-card')).toHaveCount(0);

  const staleHash = `#patient=${encodeURIComponent(fixture.sourcePatient.patient_id)}`;
  await page.evalScript(`window.location.hash = ${JSON.stringify(staleHash)}`);
  await expect(page.getByTestId('patient-card')).toBeVisible();
  await expect(page.getByTestId('patient-card-name')).toHaveText(fixture.sourceFull);
  await expect(page.getByTestId('patient-merged-banner')).toBeVisible();
  await expect(page.getByTestId('patient-merged-title')).toHaveText(`Merged into ${fixture.targetFull}`);
  await expect(page.getByTestId('patient-merged-reason')).toHaveText(mergeReason);
  await expect(page.getByTestId('patient-card-merge-button')).toHaveCount(0);

  await page.press('g');
  await expect(page.getByTestId('patient-card-name')).toHaveText(fixture.targetFull);
  await expect(page.getByTestId('patient-merged-banner')).toHaveCount(0);
});

it('W1-11: office manager previews, swaps direction, and merges duplicate patients by mouse from the patient card and jumps from a stale merged link', () =>
  guard(page, 'mouse patient merge', async () => {
    const mergeReason = 'Merged duplicate record from patient details card';

    await openDayBook(page, DEMO_USERS.stockFrontDesk);
    const fixture = await seedDuplicatePair('MergeMouse', '22');

    await openDayBook(page, DEMO_USERS.manager);
    await findPatientByKeys(`${fixture.sourceFirst} ${fixture.lastName}`, fixture.sourceFull);
    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();

    const cardMergeBtn = page.getByTestId('patient-card-merge-button');
    await expect(cardMergeBtn).toBeVisible();
    await cardMergeBtn.click();

    await expect(page.getByTestId('menu-filter')).toBeVisible();
    await typeIntoFocused(page, page.getByTestId('menu-filter'), fixture.lastName);
    await page.press('Enter');
    const mouseCandidate = page.getByTestId(`menu-row-${fixture.targetPatient.patient_id}`);
    await expect(mouseCandidate).toBeVisible();
    await mouseCandidate.click();

    await expect(page.getByTestId('patient-merge-card')).toBeVisible();
    await expect(page.getByTestId('merge-source-name')).toHaveText(fixture.sourceFull);
    await expect(page.getByTestId('merge-target-name')).toHaveText(fixture.targetFull);

    const swapCursor = await page.fetchCursor();
    await page.getByTestId('merge-swap-button').click();
    const swapped = await waitForFetch(page, swapCursor, '/api/patients/merge/preview', 'POST');
    assert.equal(swapped.status, 200);
    await expect(page.getByTestId('merge-source-name')).toHaveText(fixture.targetFull);
    await expect(page.getByTestId('merge-target-name')).toHaveText(fixture.sourceFull);

    const swapBackCursor = await page.fetchCursor();
    await page.getByTestId('merge-swap-button').click();
    const swappedBack = await waitForFetch(page, swapBackCursor, '/api/patients/merge/preview', 'POST');
    assert.equal(swappedBack.status, 200);
    await expect(page.getByTestId('merge-source-name')).toHaveText(fixture.sourceFull);
    await expect(page.getByTestId('merge-target-name')).toHaveText(fixture.targetFull);

    const reasonInput = page.getByTestId('merge-reason-input');
    await reasonInput.click();
    await typeIntoFocused(page, reasonInput, mergeReason);
    await expect(page.locator('[data-testid="merge-confirm-button"]:not([disabled])')).toHaveCount(1);

    const mergeCursor = await page.fetchCursor();
    await page.getByTestId('merge-confirm-button').click();
    const mergePost = await waitForFetch(page, mergeCursor, '/api/patients/merge', 'POST');
    assert.equal(mergePost.status, 200);

    await expect(page.getByTestId('patient-merge-card')).toHaveCount(0);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-name')).toHaveText(fixture.targetFull);
    await expect(page.getByTestId('patient-card-email')).toHaveText(fixture.sourceEmail);
    await expect(page.getByTestId('patient-merged-banner')).toHaveCount(0);

    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const staleHash = `#patient=${encodeURIComponent(fixture.sourcePatient.patient_id)}`;
    await page.evalScript(`window.location.hash = ${JSON.stringify(staleHash)}`);
    await expect(page.getByTestId('patient-merged-banner')).toBeVisible();
    await expect(page.getByTestId('patient-merged-title')).toHaveText(`Merged into ${fixture.targetFull}`);
    await page.getByTestId('patient-merged-jump').click();
    await expect(page.getByTestId('patient-card-name')).toHaveText(fixture.targetFull);
    await expect(page.getByTestId('patient-merged-banner')).toHaveCount(0);
  }));
