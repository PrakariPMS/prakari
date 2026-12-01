import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { after, beforeEach, describe } from 'node:test';
import type {
  BookingAppointmentTypePayload,
  CreatedOnlineBookingPayload,
  DayBookPayload,
  InsurancePlanPayload,
  OnlineBookingOpeningsPayload,
  RegistrationPayload,
  WebIntakeRequestPayload,
} from '../src/lib/api/types.ts';
import { shiftDate } from '../src/lib/time.ts';
import { waitForFetch } from './appointment-undo.ts';
import { Browser, expectLocator as expect } from './browser.ts';
import { officeLocal, openDayBook, pageJson } from './chart.ts';
import { DEMO_USERS } from './demo-users.ts';
import { bindKeyboardTests, pressSequence, typeIntoFocused } from './keyboard.ts';

const TINY_PNG_BASE64 =
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
const TINY_JPEG_BASE64 =
  '/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AVN//2Q==';
const DENTIST_ID = '01JD0000000000000000000030';
const NEW_PATIENT_TYPE_ID = '01JD0000000000000000000054';
const CROWN_TYPE_ID = '01JD0000000000000000000053';

const page = new Browser('prakari-keyboard-online-intake', process.env.PRAKARI_DEMO_URL ?? '');

beforeEach(async () => {
  await page.reset();
});

after(async () => {
  await page.close();
});

const test = bindKeyboardTests(page);

async function serverOfficeNow(): Promise<{ today: string; officeId: string }> {
  const session = await pageJson(page, '/api/session');
  assert.equal(session.status, 200, JSON.stringify(session.body));
  const serverNow = (session.body as { server_now: string }).server_now;
  const local = await officeLocal(page, serverNow);
  const offices = (await pageJson(page, '/api/offices')).body as Array<{ id: string }>;
  assert.ok(offices[0]?.id, 'demo must return an office');
  return {
    today: local.slice(0, 10),
    officeId: offices[0].id,
  };
}

async function firstPpoPlanId(): Promise<string> {
  const response = await pageJson(page, '/api/insurance-plans');
  assert.equal(response.status, 200, JSON.stringify(response.body));
  const plans = response.body as InsurancePlanPayload[];
  const delta = plans.find((plan) => plan.carrier_name === 'Delta' && plan.name === 'PPO');
  assert.ok(delta, 'demo must have a Delta PPO plan');
  return delta.insurance_plan_id;
}

describe('keyboard-online-intake', () => {
  test('W1-01: coordinator without clinical rights accepts a web new-patient intake request with card images via g q without re-typing any demographic field', async () => {
    await openDayBook(page, DEMO_USERS.stockFrontDesk);
    await page.startKeyboardOnly();
    const { officeId } = await serverOfficeNow();
    const planId = await firstPpoPlanId();

    const submitResponse = await pageJson(page, '/api/online-booking/intake-requests', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        office_id: officeId,
        first_name: 'Elena',
        last_name: 'Morales',
        birth_date: '1989-07-14',
        mobile_phone: '(312) 555-0194',
        email: 'elena.morales@example.test',
        chief_concern: 'Upper left molar cold sensitivity',
        requested_appointment_type_id: NEW_PATIENT_TYPE_ID,
        requested_provider_id: DENTIST_ID,
        insurance_plan_id: planId,
        member_id: 'DL-445566',
        group_number: 'GRP-991',
        card_front_base64: TINY_PNG_BASE64,
        card_back_base64: TINY_JPEG_BASE64,
        pre_arrival_forms_completed: false,
      },
    });
    assert.equal(submitResponse.status, 200, JSON.stringify(submitResponse.body));
    const submitted = submitResponse.body as WebIntakeRequestPayload;
    assert.equal(submitted.status, 'pending');
    assert.equal(submitted.has_card_front, true);
    assert.equal(submitted.has_card_back, true);

    await pressSequence(page, ['Control+Space', 'g', 'q']);
    const card = page.getByTestId('intake-requests-card');
    await expect(card).toBeVisible();
    const row = page.locator(`[data-testid="intake-request-row"][data-request-id="${submitted.id}"]`);
    await expect(row).toBeVisible();
    await expect(row.locator('td[data-field="patient"]')).toHaveText('Elena Morales');
    await expect(row.locator('td[data-field="dob"]')).toHaveText('1989-07-14');
    await expect(row.locator('td[data-field="contact"]')).toContainText('312-555-0194');
    await expect(row.locator('td[data-field="contact"]')).toContainText('elena.morales@example.test');
    await expect(row.locator('td[data-field="concern"]')).toHaveText('Upper left molar cold sensitivity');
    await expect(row.locator('td[data-field="visit"]')).toContainText('New patient / exam');
    await expect(row.locator('td[data-field="visit"]')).toContainText('Dr. Naomi Abernathy');
    await expect(row.getByTestId('intake-request-cards-badge')).toHaveText('Front + back');

    await page.press('a');
    await expect(page.getByTestId('menu-title')).toContainText(
      'Choose opening for Elena Morales (New patient / exam)',
    );
    await page.press('1');
    await expect(page.getByTestId('menu-row-save')).toBeVisible();

    const acceptCursor = await page.fetchCursor();
    await page.press('Enter');
    const acceptCall = await waitForFetch(
      page,
      acceptCursor,
      `/api/online-booking/intake-requests/${submitted.id}/accept`,
      'POST',
    );
    assert.equal(acceptCall.status, 200);

    await expect(card).toHaveCount(0);
    const peopleResponse = await pageJson(page, '/api/people?q=Elena%20Morales&limit=5');
    assert.equal(peopleResponse.status, 200, JSON.stringify(peopleResponse.body));
    const found = (
      peopleResponse.body as Array<{
        patient_id: string;
        display_name: string;
        next_visit: { appointment_id: string } | null;
      }>
    ).find((person) => person.display_name === 'Elena Morales');
    assert.ok(found, 'accepted web intake patient must exist in people search');
    assert.ok(found.next_visit, 'accepted web intake must have booked appointment');

    const bookedCard = page.locator(
      `[data-testid="appointment-card"][data-appointment-id="${found.next_visit.appointment_id}"]`,
    );
    await expect(bookedCard).toBeVisible();
    await expect(bookedCard).toContainText('Elena Morales');
    await expect(bookedCard).toContainText('D0150');

    await pressSequence(page, ['Control+Space', 'p', 'd']);
    await expect(page.getByTestId('patient-card')).toBeVisible();
    await expect(page.getByTestId('patient-card-name')).toHaveText('Elena Morales');
    await expect(page.getByTestId('patient-card-birth')).toHaveText('1989-07-14');
    await expect(page.getByTestId('patient-card-mobile')).toContainText('555-0194');
    await expect(page.getByTestId('patient-card-email')).toHaveText('elena.morales@example.test');
    await expect(page.getByTestId('coverage-card-badge')).toHaveText('Card on file');
    await page.press('Escape');
    await expect(page.getByTestId('patient-card')).toHaveCount(0);

    const regResponse = await pageJson(page, `/api/patients/${found.patient_id}/registration`);
    assert.equal(regResponse.status, 200, JSON.stringify(regResponse.body));
    const registration = regResponse.body as RegistrationPayload;
    assert.equal(registration.coverage.length, 1);
    assert.equal(registration.coverage[0].card_documents.length, 2);
  });

  test('W20-06: configuring online booking rules via s o enforces released types, times, network status, required forms, and immediate day book visibility', async () => {
    await openDayBook(page, DEMO_USERS.manager);
    await page.startKeyboardOnly();
    const { today, officeId } = await serverOfficeNow();
    const planId = await firstPpoPlanId();

    const typesResponse = await pageJson(
      page,
      `/api/appointment-types?office_id=${encodeURIComponent(officeId)}`,
    );
    assert.equal(typesResponse.status, 200, JSON.stringify(typesResponse.body));
    const types = typesResponse.body as BookingAppointmentTypePayload[];
    const npIndex = types.findIndex((kind) => kind.id === NEW_PATIENT_TYPE_ID);
    assert.ok(npIndex >= 0 && npIndex < 9, 'New patient / exam must be selectable in setup menu');

    await pressSequence(page, ['Control+Space', 's', 'o']);
    const title = page.getByTestId('menu-title');
    const input = page.getByTestId('menu-filter');
    await expect(title).toHaveText('Online booking appointment type');
    await page.press(String(npIndex + 1));
    await expect(title).toContainText('Release New patient / exam online?');
    await page.press('y');
    await expect(title).toContainText('Earliest online time HH:MM');
    await typeIntoFocused(page, input, '09:00');
    await page.press('Enter');
    await expect(title).toContainText('Latest online time HH:MM');
    await typeIntoFocused(page, input, '15:00');
    await page.press('Enter');
    await expect(title).toHaveText('Insurance network rule');
    await page.press('i');
    await expect(title).toHaveText('Pre-arrival forms rule');
    await page.press('r');
    await expect(page.getByTestId('menu-row-save')).toBeVisible();

    const escCursor = await page.fetchCursor();
    await page.press('Escape');
    await expect(page.getByTestId('menu-row-save')).toHaveCount(0);
    const afterEscape = (await page.fetchLog())
      .slice(escCursor)
      .filter((entry) => entry.method === 'POST' && entry.url.includes('/api/online-booking/rules'));
    assert.equal(afterEscape.length, 0);

    await pressSequence(page, ['Control+Space', 's', 'o']);
    await expect(title).toHaveText('Online booking appointment type');
    await page.press(String(npIndex + 1));
    await expect(title).toContainText('Release New patient / exam online?');
    await page.press('y');
    await expect(title).toContainText('Earliest online time HH:MM');
    await typeIntoFocused(page, input, '09:00');
    await page.press('Enter');
    await expect(title).toContainText('Latest online time HH:MM');
    await typeIntoFocused(page, input, '15:00');
    await page.press('Enter');
    await expect(title).toHaveText('Insurance network rule');
    await page.press('i');
    await expect(title).toHaveText('Pre-arrival forms rule');
    await page.press('r');
    await expect(page.getByTestId('menu-row-save')).toBeVisible();

    const ruleCursor = await page.fetchCursor();
    await page.press('Enter');
    const ruleCall = await waitForFetch(page, ruleCursor, '/api/online-booking/rules', 'POST');
    assert.equal(ruleCall.status, 200);

    const from = shiftDate(today, 1);
    const through = shiftDate(today, 7);

    const oonSet = await pageJson(page, '/api/provider-plan-networks', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        provider_id: DENTIST_ID,
        insurance_plan_id: planId,
        in_network: false,
      },
    });
    assert.equal(oonSet.status, 200, JSON.stringify(oonSet.body));
    try {
      const oonOpenings = await pageJson(
        page,
        `/api/online-booking/openings?office_id=${encodeURIComponent(officeId)}&from=${from}&through=${through}&insurance_plan_id=${encodeURIComponent(planId)}`,
      );
      assert.equal(oonOpenings.status, 200, JSON.stringify(oonOpenings.body));
      const oonPayload = oonOpenings.body as OnlineBookingOpeningsPayload;
      assert.equal(oonPayload.slots.length, 0);
    } finally {
      const restoreInNetwork = await pageJson(page, '/api/provider-plan-networks', {
        method: 'POST',
        body: {
          idempotency_key: randomUUID(),
          provider_id: DENTIST_ID,
          insurance_plan_id: planId,
          in_network: true,
        },
      });
      assert.equal(restoreInNetwork.status, 200, JSON.stringify(restoreInNetwork.body));
    }

    const openingsResponse = await pageJson(
      page,
      `/api/online-booking/openings?office_id=${encodeURIComponent(officeId)}&from=${from}&through=${through}&insurance_plan_id=${encodeURIComponent(planId)}`,
    );
    assert.equal(openingsResponse.status, 200, JSON.stringify(openingsResponse.body));
    const openings = openingsResponse.body as OnlineBookingOpeningsPayload;
    assert.equal(openings.released_types.length, 1);
    assert.equal(openings.released_types[0].appointment_type_id, NEW_PATIENT_TYPE_ID);
    assert.ok(openings.slots.length > 0, 'in-network openings must be returned');
    for (const slot of openings.slots) {
      assert.equal(slot.appointment_type_id, NEW_PATIENT_TYPE_ID);
      assert.equal(slot.in_network, true);
      const hhmm = slot.starts_local.slice(11, 16);
      assert.ok(hhmm >= '09:00', `expected ${hhmm} >= 09:00`);
      assert.ok(hhmm <= '14:00', `expected ${hhmm} <= 14:00`);
    }
    const chosen = openings.slots[0];

    const unreleased = await pageJson(page, '/api/online-booking/appointments', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        office_id: officeId,
        appointment_type_id: CROWN_TYPE_ID,
        starts_local: chosen.starts_local,
        minutes: 60,
        provider_id: chosen.provider_id,
        operatory_id: chosen.operatory_id,
        first_name: 'Priya',
        last_name: 'Nair',
        birth_date: '1992-08-19',
        completed_forms: [
          { form_type: 'hipaa_acknowledgment', signer_name: 'Priya Nair' },
          { form_type: 'financial_policy', signer_name: 'Priya Nair' },
          { form_type: 'treatment_consent', signer_name: 'Priya Nair' },
        ],
      },
    });
    assert.equal(unreleased.status, 409);
    assert.equal((unreleased.body as { error: string }).error, 'appointment_type_not_released');

    const noForms = await pageJson(page, '/api/online-booking/appointments', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        office_id: officeId,
        appointment_type_id: NEW_PATIENT_TYPE_ID,
        starts_local: chosen.starts_local,
        minutes: chosen.minutes,
        provider_id: chosen.provider_id,
        operatory_id: chosen.operatory_id,
        first_name: 'Priya',
        last_name: 'Nair',
        birth_date: '1992-08-19',
        insurance_plan_id: planId,
        completed_forms: [],
      },
    });
    assert.equal(noForms.status, 409);
    assert.equal((noForms.body as { error: string }).error, 'required_forms_incomplete');

    const bookedResponse = await pageJson(page, '/api/online-booking/appointments', {
      method: 'POST',
      body: {
        idempotency_key: randomUUID(),
        office_id: officeId,
        appointment_type_id: NEW_PATIENT_TYPE_ID,
        starts_local: chosen.starts_local,
        minutes: chosen.minutes,
        provider_id: chosen.provider_id,
        operatory_id: chosen.operatory_id,
        first_name: 'Priya',
        last_name: 'Nair',
        birth_date: '1992-08-19',
        mobile_phone: '3125550199',
        email: 'priya.nair@example.test',
        insurance_plan_id: planId,
        completed_forms: [
          { form_type: 'hipaa_acknowledgment', signer_name: 'Priya Nair' },
          { form_type: 'financial_policy', signer_name: 'Priya Nair' },
          { form_type: 'treatment_consent', signer_name: 'Priya Nair' },
        ],
      },
    });
    assert.equal(bookedResponse.status, 200, JSON.stringify(bookedResponse.body));
    const created = bookedResponse.body as CreatedOnlineBookingPayload;
    assert.equal(created.missing_forms_count, 0);
    assert.equal(created.form_signature_ids.length, 3);

    const bookedDay = chosen.starts_local.slice(0, 10);
    const dayBookResponse = await pageJson(
      page,
      `/api/day-book?office_id=${encodeURIComponent(officeId)}&date=${bookedDay}`,
    );
    assert.equal(dayBookResponse.status, 200, JSON.stringify(dayBookResponse.body));
    const dayBook = dayBookResponse.body as DayBookPayload;
    const visit = dayBook.appointments.find((item) => item.appointment_id === created.appointment_id);
    assert.ok(visit, 'online booked appointment must appear on practice schedule immediately');
    assert.equal(visit.patient_name, 'Priya Nair');
    assert.equal(visit.appointment_type?.name, 'New patient / exam');
    assert.equal(visit.provider_segments[0]?.provider_id, DENTIST_ID);
    assert.equal(visit.missing_forms_count, 0);

    const daysAhead = Math.round(
      (Date.parse(`${bookedDay}T00:00:00Z`) - Date.parse(`${today}T00:00:00Z`)) / 86_400_000,
    );
    for (let step = 0; step < daysAhead; step += 1) {
      await page.press(']');
    }
    const cardOnSchedule = page.locator(
      `[data-testid="appointment-card"][data-appointment-id="${created.appointment_id}"]`,
    );
    await expect(cardOnSchedule).toBeVisible();
    await expect(cardOnSchedule).toContainText('Priya Nair');
    await expect(cardOnSchedule).toContainText('D0150');
  });
});
