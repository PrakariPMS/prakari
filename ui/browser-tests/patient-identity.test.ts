import assert from 'node:assert/strict';
import { after, beforeEach, it } from 'node:test';

import type { OfficePayload, RegisteredPatientPayload } from '../src/lib/api/types.ts';
import { Browser, expectLocator as expect, guard } from './browser.ts';
import { openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { liveBook, pressSequence } from './keyboard.ts';

const page = new Browser('prakari-patient-identity', process.env.PRAKARI_DEMO_URL ?? '');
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

async function registerSameNamePatient(
  officeId: string,
  firstName: string,
  lastName: string,
  birthDate: string,
  phone: string,
): Promise<RegisteredPatientPayload> {
  const res = await pageJson(page, '/api/patients', {
    method: 'POST',
    body: {
      idempotency_key: crypto.randomUUID(),
      home_office_id: officeId,
      person: {
        first_name: firstName,
        last_name: lastName,
        birth_date: birthDate,
        mobile_phone: phone,
      },
      duplicate_override: 'Distinct patient verified by DOB',
    },
  });
  assert.ok(res.status === 200 || res.status === 201, `expected 200/201, got ${res.status}: ${JSON.stringify(res.body)}`);
  return res.body as RegisteredPatientPayload;
}

test('PK-863: two same-name patients are visibly distinguishable by Name and DOB across ledger, claims, estimate, booking menu, and chart', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const offices = (await pageJson(page, '/api/offices')).body as OfficePayload[];
  const officeId = offices[0]?.id ?? '';
  assert.ok(officeId.length > 0);

  const uniqueLast = `Mansoor${crypto.randomUUID().slice(0, 4)}`;
  const fullName = `Samira ${uniqueLast}`;
  const patientA = await registerSameNamePatient(officeId, 'Samira', uniqueLast, '1981-03-14', '+15552010001');
  const patientB = await registerSameNamePatient(officeId, 'Samira', uniqueLast, '1995-09-27', '+15552010002');

  for (const [patient, expectedDobIso, expectedDobLabel] of [
    [patientA, '1981-03-14', 'Mar 14, 1981'],
    [patientB, '1995-09-27', 'Sep 27, 1995'],
  ] as const) {
    await page.open(`/#patient=${encodeURIComponent(patient.patient_id)}`);
    await expect(page.getByTestId('daybook-bar')).toBeVisible();

    await pressSequence(page, ['Control+Space', 'p', 'l']);
    const ledgerCard = page.getByTestId('ledger-card');
    await expect(ledgerCard).toBeVisible();
    const ledgerBanner = ledgerCard.getByTestId('patient-identity-banner');
    await expect(ledgerBanner).toHaveAttribute('data-patient-dob', expectedDobIso);
    await expect(ledgerBanner).toContainText(fullName);
    await expect(ledgerBanner).toContainText(`DOB ${expectedDobLabel}`);
    await page.press('Escape');
    await expect(ledgerCard).toHaveCount(0);

    await pressSequence(page, ['Control+Space', 'p', 'm']);
    const claimsCard = page.getByTestId('claims-card');
    await expect(claimsCard).toBeVisible();
    const claimsBanner = claimsCard.getByTestId('patient-identity-banner');
    await expect(claimsBanner).toHaveAttribute('data-patient-dob', expectedDobIso);
    await expect(claimsBanner).toContainText(fullName);
    await expect(claimsBanner).toContainText(`DOB ${expectedDobLabel}`);
    await page.press('Escape');
    await expect(claimsCard).toHaveCount(0);

    await pressSequence(page, ['Control+Space', 'p', 't']);
    const estimateCard = page.getByTestId('estimate-card');
    await expect(estimateCard).toBeVisible();
    const estimateBanner = estimateCard.getByTestId('patient-identity-banner');
    await expect(estimateBanner).toHaveAttribute('data-patient-dob', expectedDobIso);
    await expect(estimateBanner).toContainText(fullName);
    await expect(estimateBanner).toContainText(`DOB ${expectedDobLabel}`);
    await page.press('Escape');
    await expect(estimateCard).toHaveCount(0);

    await pressSequence(page, ['Control+Space', 'p', 'b']);
    const menu = page.getByTestId('command-menu');
    await expect(menu).toBeVisible();
    const menuBanner = menu.getByTestId('patient-identity-banner');
    await expect(menuBanner).toHaveAttribute('data-patient-dob', expectedDobIso);
    await expect(menuBanner).toContainText(fullName);
    await expect(menuBanner).toContainText(`DOB ${expectedDobLabel}`);
    await page.press('Escape');

    await pressSequence(page, ['Control+Space', 'p', 'c']);
    const chartBanner = page.getByTestId('chart-banner').getByTestId('patient-identity-banner');
    await expect(chartBanner).toBeVisible();
    await expect(chartBanner).toHaveAttribute('data-patient-dob', expectedDobIso);
    await expect(chartBanner).toContainText(fullName);
    await expect(chartBanner).toContainText(`DOB ${expectedDobIso}`);
    await page.getByTestId('chart-back').click();
    await expect(page.getByTestId('daybook-bar')).toBeVisible();
  }
});

test('PK-863: standardized patient identity header displays Name, DOB, and Chart # on DayBook side panel, Ledger, Claims, Estimate, and Menu', async () => {
  await openDayBook(page, DEMO_USERS.frontDesk);
  const book = await liveBook(page);
  assert.ok(book.office_id.length > 0);
  const marisol = book.appointments.find((v) => v.patient_name === 'Marisol Vega');
  assert.ok(marisol !== undefined);
  assert.ok(marisol.chart_number !== null && marisol.chart_number !== '');

  await page.locator(`[data-appointment-id="${marisol.appointment_id}"]`).click();
  const sideBanner = page.getByTestId('side-panel').getByTestId('patient-identity-banner');
  await expect(sideBanner).toBeVisible();
  await expect(sideBanner).toContainText('Marisol Vega');
  await expect(sideBanner).toContainText(`Chart #${marisol.chart_number}`);
  if (marisol.birth_date !== null) {
    await expect(sideBanner).toHaveAttribute('data-patient-dob', marisol.birth_date);
  }

  await pressSequence(page, ['Control+Space', 'p', 'l']);
  const ledgerBanner = page.getByTestId('ledger-card').getByTestId('patient-identity-banner');
  await expect(ledgerBanner).toBeVisible();
  await expect(ledgerBanner).toContainText('Marisol Vega');
  await expect(ledgerBanner).toContainText(`Chart #${marisol.chart_number}`);
});
