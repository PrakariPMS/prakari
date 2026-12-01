import assert from 'node:assert/strict';
import { after, beforeEach } from 'node:test';

import type {
  ChartCommandResult,
  PeopleMatchPayload,
  ProcedureCodeCatalogPayload,
} from '../src/lib/api/types.ts';
import { addOneYear, COVERAGE_IN_FORCE, NEEDS_MONEY_CHARGE } from '../src/lib/menu/membership.ts';
import { shortDate } from '../src/lib/time.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { DENTIST_ID, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, liveBook, pressSequence, typeIntoFocused } from './keyboard.ts';
import { ledgerKit } from './ledger.ts';

const page = new Browser('prakari-keyboard-membership', process.env.PRAKARI_DEMO_URL ?? '');
beforeEach(async () => {
  await page.reset();
});
after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);
const { sessionFor, asUser, liveLedger } = ledgerKit(page);

const MEMBER = 'Elena Rivera';
const UNINSURED = 'Dara Pellegrin';
const INSURED = 'Marisol Vega';
const PROPHY_CODE = 'DEMO-PROPHY';

async function findPatientByKeys(name: string): Promise<void> {
  await page.press('/');
  const filter = page.getByTestId('menu-filter');
  await expect(filter).toBeVisible();
  await typeIntoFocused(page, filter, name);
  await expect(page.getByRole('dialog', { name: 'Command menu' }).getByRole('button', { name: new RegExp(name) })).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('menu-row-patient.membership')).toBeVisible();
}

test('p p enrols, p l shows MEMB $349.00, p pays it, p p reads Paid through next year, and c charges the member prophy at $0.00', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  const book = await liveBook(page);
  const today = book.date;
  const nextYear = addOneYear(today);

  const people = await pageJson(page, '/api/people?q=Rivera');
  const elena = (people.body as PeopleMatchPayload[]).find((entry) => entry.display_name === MEMBER);
  assert.ok(elena?.patient_id && elena.chart_id, 'Elena Rivera is seeded in the demo');

  await page.startKeyboardOnly();

  await findPatientByKeys(MEMBER);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('No membership');
  await expect(page.getByTestId('menu-row-enrol')).toBeVisible();
  await page.press('e');
  await expect(page.getByTestId('menu-title')).toHaveText('Enrol in membership');
  await expect(page.locator('[data-testid="menu-row-confirm"] .label')).toHaveText(
    `Enrol ${MEMBER} in Smile Club for $349.00, ${shortDate(today)} to ${shortDate(nextYear)}?`,
  );
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(
    `Enrolled ${MEMBER} in Smile Club through ${shortDate(nextYear)}.`,
  );

  await pressSequence(page, ['Control+Space', 'p', 'p']);
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Smile Club · Active through ${shortDate(nextYear)} · Unpaid $349.00`,
  );
  await page.press('Escape');

  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-card')).toContainText('MEMB');
  await expect(page.getByTestId('ledger-card')).toContainText('$349.00');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $349.00 · Awaiting insurance $0.00 · Credit $0.00',
  );

  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('Amount');
  await typeIntoFocused(page, page.getByTestId('menu-filter'), '349.00');
  await page.press('Enter');
  await expect(page.getByTestId('menu-title')).toHaveText('Tender');
  await page.press('c');
  await expect(page.getByTestId('menu-title')).toHaveText('Take $349.00 by Card');
  await page.press('Enter');
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  await page.press('Escape');
  await expect(page.getByTestId('ledger-card')).toHaveCount(0);

  await pressSequence(page, ['Control+Space', 'p', 'p']);
  await expect(page.getByTestId('menu-title')).toHaveText(
    `Smile Club · Active through ${shortDate(nextYear)} · Paid`,
  );
  await expect(page.getByTestId('menu-row-renew')).toBeVisible();
  await page.press('Escape');

  const clinician = await sessionFor(DEMO_USERS.clinician);
  const catalog = await asUser<ProcedureCodeCatalogPayload>(
    clinician,
    `/api/charts/${elena.chart_id}/procedure-codes`,
  );
  const prophy = catalog.body.codes.find((entry) => entry.code === PROPHY_CODE);
  assert.ok(prophy, 'demo prophy code exists');
  const recorded = await asUser<ChartCommandResult>(clinician, `/api/charts/${elena.chart_id}/commands`, {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      commands: [
        {
          command: 'record_completed_procedure',
          input: {
            chart_id: elena.chart_id,
            procedure_code_id: prophy.id,
            service_date: today,
            provider_id: DENTIST_ID,
            office_id: book.office_id,
            target: {
              numbering_system: null,
              tooth: null,
              surfaces: null,
              region_kind: 'whole_mouth',
              region: null,
            },
            plan_item_id: null,
            material: null,
            alloy: null,
          },
        },
      ],
    },
  });
  assert.equal(recorded.status, 200, JSON.stringify(recorded.body));

  await pressSequence(page, ['Control+Space', 'p', 'l']);
  await expect(page.getByTestId('ledger-card')).toBeVisible();
  await expect(page.getByTestId('ledger-card')).toContainText(PROPHY_CODE);
  await page.press('c');
  await expect(page.getByTestId('menu-confirm')).toBeVisible();
  await page.press('Enter');
  await expect(page.getByTestId('registration-toast')).toHaveText(`Posted 1 charge for ${MEMBER}`);
  await expect(page.getByTestId('ledger-header')).toHaveText(
    'Patient owes $0.00 · Awaiting insurance $0.00 · Credit $0.00',
  );
  const afterLedger = await liveLedger(elena.patient_id);
  assert.equal(afterLedger.balance_cents, 0);
  assert.equal(afterLedger.patient_due_cents, 0);
  assert.equal(afterLedger.uncharged.length, 0);
  const prophyRow = afterLedger.rows.find((row) => row.kind === 'charge' && row.code === PROPHY_CODE);
  assert.ok(prophyRow, 'prophy charge row exists on ledger');
  assert.equal(prophyRow.amount_cents, 11_500);
  assert.equal(prophyRow.entry_total_cents, 0);
});

test('p p refuses an insured patient and dims enrolment for a role without money.charge', async () => {
  await openDayBook(page, DEMO_USERS.stockFrontDesk);
  await page.startKeyboardOnly();

  await findPatientByKeys(INSURED);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('No membership');
  const enrolRow = page.getByTestId('menu-row-enrol');
  await expect(enrolRow).toHaveAttribute('disabled', '');
  await expect(enrolRow).toContainText(COVERAGE_IN_FORCE);
  await page.press('Escape');

  await page.reset();
  await openDayBook(page, DEMO_USERS.clinician);
  await page.startKeyboardOnly();

  await findPatientByKeys(UNINSURED);
  await page.press('p');
  await expect(page.getByTestId('menu-title')).toHaveText('No membership');
  const dimmedEnrol = page.getByTestId('menu-row-enrol');
  await expect(dimmedEnrol).toHaveAttribute('disabled', '');
  await expect(dimmedEnrol).toContainText(NEEDS_MONEY_CHARGE);
  await page.press('Escape');
});
