import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ChartVisitPayload, HistoryEntryPayload, MedicalHistoryPayload } from '../api/types.ts';
import {
  ALLERGIES_NOT_ASKED,
  DOB_NOT_RECORDED,
  HISTORY_NOT_REVIEWED,
  NO_VISIT_TODAY,
  ageOn,
  bannerChips,
  chipTitle,
  chipsThatFit,
  dollars,
  fitAlertRow,
  identityParts,
  languageName,
  nameTitle,
  visitChip,
  visitChipText,
  visitText,
} from './banner.ts';
import type { ChartSummaryPayload, SummaryLabCasePayload } from '../api/types.ts';

const TODAY = '2026-11-11';
const ZONE = 'America/Chicago';

function allergy(id: string, name: string, detail: string | null, status = 'active'): HistoryEntryPayload {
  return {
    id,
    name,
    detail,
    source: null,
    status,
    provenance: 'recorded',
    recorded_at: '2026-11-11T15:00:00Z',
    recorded_on: TODAY,
    recorded_by: 'Dana Reyes',
    allowed_actions: [],
    superseded: [],
  };
}

function flag(name: string, detail: string | null, status = 'active'): HistoryEntryPayload {
  return allergy(`flag-${name}`, name, detail, status);
}

function reading(bp: string, pulse: string | null, recordedAt: string, recordedOn: string): HistoryEntryPayload {
  return { ...allergy(`vital-${recordedAt}`, bp, pulse), recorded_at: recordedAt, recorded_on: recordedOn };
}

function history(overrides: Partial<MedicalHistoryPayload> = {}): MedicalHistoryPayload {
  return {
    allergy_status: 'has_allergies',
    last_review: null, allergies: [],
    medications: [],
    risk_flags: [],
    vitals: [],
    premed_taken_today: null,
    ...overrides,
  };
}

const PLAIN_IDENTITY: ChartSummaryPayload['identity'] = {
  birth_date: null,
  preferred_name: null,
  sex: null,
  language: null,
  interpreter_needed: false,
  provider_of_record: null,
  responsible_party: null,
};

function summary(overrides: Partial<ChartSummaryPayload> = {}): ChartSummaryPayload {
  return {
    identity: PLAIN_IDENTITY,
    visit: null,
    visit_withheld: false,
    coverage: [],
    money: null,
    recall: null,
    next_visit: null,
    next_visit_withheld: false,
    perio_exams: [],
    plan: null,
    lab_cases: [],
    predeterminations: [],
    predetermination_requests: [],
    conditions: [],
    ...overrides,
  };
}

function chips(input: { history?: MedicalHistoryPayload | null; summary?: ChartSummaryPayload | null; alerts?: string[] }) {
  return bannerChips({
    history: input.history === undefined ? history() : input.history,
    headerAlerts: input.alerts ?? [],
    summary: input.summary ?? null,
    today: TODAY,
    timeZone: ZONE,
  });
}

const COVERAGE = {
  plan_name: 'Delta PPO',
  carrier: 'Delta',
  ordinal: 'primary' as const,
  annual_max_kind: 'amount' as const,
  annual_max_cents: 150000,
  deductible_kind: 'unknown' as const,
  deductible_cents: null,
};

describe('banner money', () => {
  it('shows whole dollars without cents and grouped thousands', () => {
    assert.equal(dollars(118000), '$1,180');
    assert.equal(dollars(41250), '$412.50');
    assert.equal(dollars(-2000), '-$20');
    assert.equal(dollars(0), '$0');
  });
});

describe('banner identity', () => {
  it('counts age from the birthday, not the birth year', () => {
    assert.equal(ageOn('1984-11-12', TODAY), 41);
    assert.equal(ageOn('1984-11-11', TODAY), 42);
  });

  it('names age, birth date, chart number and the guarantor with the relationship', () => {
    assert.deepEqual(
      identityParts({
        birthDate: '1984-03-08',
        today: TODAY,
        preferredName: null,
        chartNumber: 'C-1001',
        responsible: { name: 'Daniel Chen', relationship: 'other', is_guardian: false },
      }),
      ['42 y', 'DOB 1984-03-08', 'C-1001', 'Guarantor Daniel Chen (other)'],
    );
  });

  it('names no guarantor when the patient answers for themselves', () => {
    assert.deepEqual(
      identityParts({
        birthDate: '1984-03-08',
        today: TODAY,
        preferredName: null,
        chartNumber: 'C-1001',
        responsible: { name: 'Marisol Vega', relationship: 'self', is_guardian: false },
      }),
      ['42 y', 'DOB 1984-03-08', 'C-1001'],
    );
  });

  it('names a guardian as guardian and says when no birth date is recorded', () => {
    assert.deepEqual(
      identityParts({
        birthDate: null,
        today: TODAY,
        preferredName: null,
        chartNumber: null,
        responsible: { name: 'Ana Ruiz', relationship: 'guardian', is_guardian: true },
      }),
      [DOB_NOT_RECORDED, 'Guardian Ana Ruiz (guardian)'],
    );
  });
});

describe('banner visit', () => {
  const read: ChartVisitPayload = {
    appointment_id: 'a',
    office_id: 'o',
    chart_id: 'c',
    provider_segments: [
      { role: 'dentist', provider_id: 'p', provider_name: 'Dr. Rao', starts_local: '2026-11-11T09:00:00', ends_local: '2026-11-11T09:40:00' },
      { role: 'hygienist', provider_id: 'h', provider_name: 'Kim Lee', starts_local: '2026-11-11T09:40:00', ends_local: '2026-11-11T10:00:00' },
    ],
  };

  it('reads time, chair, provider, reason, length and flow from the summary visit', () => {
    assert.equal(
      visitText(
        {
          starts_local: '2026-11-11T09:00:00',
          ends_local: '2026-11-11T10:00:00',
          operatory: 'Op 3',
          provider: 'Dr Rao',
          appointment_type: 'Crown seat',
          procedure_codes: ['D2740'],
          flow: 'in_chair',
        },
        read,
        ZONE,
        TODAY,
      ),
      '9:00 AM · Op 3 · Dr Rao · Crown seat · D2740 · 60 min · In chair',
    );
  });

  it('keeps the header chip to time, provider and length, the full line going to its tooltip', () => {
    const visit = {
      starts_local: '2026-11-11T09:00:00',
      ends_local: '2026-11-11T10:00:00',
      operatory: 'Op 3',
      provider: 'Dr Rao',
      appointment_type: 'Crown seat',
      procedure_codes: [],
      flow: null,
    };
    assert.equal(visitChipText(visit, read, ZONE, TODAY), '9:00 AM · Dr Rao');
    assert.equal(visitChipText(null, read, ZONE, TODAY), '9:00 AM · Dr. Rao & Kim Lee · 60 min');
    assert.equal(visitChipText(null, null, ZONE, TODAY), NO_VISIT_TODAY);
  });

  it('falls back to the visit read spanning every provider segment', () => {
    assert.equal(visitText(null, read, ZONE, TODAY), '9:00 AM · Dr. Rao & Kim Lee · 60 min');
  });

  it('shows no visit chip unless absence is known, and shows a read visit either way', () => {
    assert.equal(visitChip(null, null, false, ZONE, TODAY), null);
    assert.equal(visitChip(null, null, true, ZONE, TODAY), NO_VISIT_TODAY);
    assert.equal(visitChip(null, read, true, ZONE, TODAY), '9:00 AM · Dr. Rao & Kim Lee · 60 min');
    assert.equal(visitChip(null, read, false, ZONE, TODAY), '9:00 AM · Dr. Rao & Kim Lee · 60 min');
  });

  it('reads the true length of a visit that ends exactly at midnight', () => {
    const visit = {
      starts_local: '2026-11-11T23:55:00',
      ends_local: '2026-11-12T00:00:00',
      operatory: 'Op 1',
      provider: 'Dr. Naomi Abernathy',
      appointment_type: 'Emergency',
      procedure_codes: [],
      flow: null,
    };
    assert.equal(visitText(visit, null, ZONE, TODAY), '11:55 PM · Op 1 · Dr. Naomi Abernathy · Emergency · 5 min');
  });

  it('reads the true length of a visit crossing midnight, from the summary and from the read', () => {
    const visit = {
      starts_local: '2026-11-11T23:40:00',
      ends_local: '2026-11-12T00:10:00',
      operatory: 'Op 1',
      provider: 'Dr. Naomi Abernathy',
      appointment_type: 'Emergency',
      procedure_codes: [],
      flow: null,
    };
    assert.equal(visitText(visit, null, ZONE, TODAY), '11:40 PM · Op 1 · Dr. Naomi Abernathy · Emergency · 30 min');
    const crossing: ChartVisitPayload = {
      ...read,
      provider_segments: [
        { role: 'dentist', provider_id: 'p', provider_name: 'Dr. Rao', starts_local: '2026-11-11T23:40:00', ends_local: '2026-11-12T00:10:00' },
      ],
    };
    assert.equal(visitText(null, crossing, ZONE, TODAY), '11:40 PM · Dr. Rao · 30 min');
  });

  const earlier = {
    starts_local: '2026-11-10T23:40:00',
    ends_local: '2026-11-11T00:10:00',
    operatory: 'Op 1',
    provider: 'Dr. Naomi Abernathy',
    appointment_type: 'Emergency',
    procedure_codes: [],
    flow: null,
  };
  const earlierRead: ChartVisitPayload = {
    ...read,
    provider_segments: [
      { role: 'dentist', provider_id: 'p', provider_name: 'Dr. Rao', starts_local: '2026-11-10T23:40:00', ends_local: '2026-11-11T00:10:00' },
    ],
  };

  it('says Yesterday before the time of a visit that started the day before', () => {
    assert.equal(visitChipText(earlier, null, ZONE, TODAY), 'Yesterday 11:40 PM · Dr. Naomi Abernathy');
    assert.equal(visitChipText(null, earlierRead, ZONE, TODAY), 'Yesterday 11:40 PM · Dr. Rao · 30 min');
    assert.equal(visitChip(earlier, null, true, ZONE, TODAY), 'Yesterday 11:40 PM · Dr. Naomi Abernathy');
  });

  it('keeps only the time on the short visit chip and leaves the provider for the tooltip', async () => {
    const banner = await import('./banner.ts');
    assert.equal(banner.visitChipShort(earlier, null, ZONE, TODAY), 'Yesterday 11:40 PM');
    assert.equal(banner.visitChipShort(null, earlierRead, ZONE, TODAY), 'Yesterday 11:40 PM');
    assert.equal(
      banner.visitChipShort(
        { ...earlier, starts_local: '2026-11-09T23:40:00' },
        null,
        ZONE,
        TODAY,
      ),
      'Nov 9, 2026 11:40 PM',
    );
    assert.equal(banner.visitChipShort({ ...earlier, starts_local: '2026-11-11T08:00:00', ends_local: '2026-11-11T09:00:00' }, null, ZONE, TODAY), '8:00 AM');
    assert.equal(banner.visitChipShort(null, null, ZONE, TODAY), NO_VISIT_TODAY);
    assert.notEqual(banner.visitChipShort(earlier, null, ZONE, TODAY), visitChipText(earlier, null, ZONE, TODAY));
  });

  it('gives the tooltip the same Yesterday time before the rest of the line', () => {
    assert.equal(visitText(earlier, null, ZONE, TODAY), 'Yesterday 11:40 PM · Op 1 · Dr. Naomi Abernathy · Emergency · 30 min');
    assert.equal(visitText(null, earlierRead, ZONE, TODAY), 'Yesterday 11:40 PM · Dr. Rao · 30 min');
  });

  it('gives the short date of a visit that started two or more days back', () => {
    const older = { ...earlier, starts_local: '2026-11-09T23:40:00', ends_local: '2026-11-11T00:10:00' };
    assert.equal(visitChipText(older, null, ZONE, TODAY), 'Nov 9, 2026 11:40 PM · Dr. Naomi Abernathy');
    assert.equal(visitText(older, null, ZONE, TODAY), 'Nov 9, 2026 11:40 PM · Op 1 · Dr. Naomi Abernathy · Emergency · 1470 min');
  });

  it('counts a month boundary as yesterday', () => {
    const lastNight = { ...earlier, starts_local: '2026-10-31T23:40:00', ends_local: '2026-11-01T00:10:00' };
    assert.equal(visitChipText(lastNight, null, ZONE, '2026-11-01'), 'Yesterday 11:40 PM · Dr. Naomi Abernathy');
  });

  it('adds nothing before the time of a visit that starts today', () => {
    const today = { ...earlier, starts_local: '2026-11-11T00:20:00', ends_local: '2026-11-11T01:00:00' };
    assert.equal(visitChipText(today, null, ZONE, TODAY), '12:20 AM · Dr. Naomi Abernathy');
    assert.equal(visitText(today, null, ZONE, TODAY), '12:20 AM · Op 1 · Dr. Naomi Abernathy · Emergency · 40 min');
  });

  it('adds nothing before the time of a visit that starts today and ends after midnight', () => {
    const tonight = { ...earlier, starts_local: '2026-11-11T23:40:00', ends_local: '2026-11-12T00:10:00' };
    assert.equal(visitChipText(tonight, null, ZONE, TODAY), '11:40 PM · Dr. Naomi Abernathy');
    assert.equal(visitText(tonight, null, ZONE, TODAY), '11:40 PM · Op 1 · Dr. Naomi Abernathy · Emergency · 30 min');
  });

  it('adds nothing while the chart has no date yet', () => {
    assert.equal(visitChipText(earlier, null, ZONE, ''), '11:40 PM · Dr. Naomi Abernathy');
  });

  it('says there is no visit today when neither read has one', () => {
    assert.equal(visitText(null, null, ZONE, TODAY), NO_VISIT_TODAY);
  });
});

describe('banner person fields', () => {
  it('puts the quoted preferred name first in the meta line', () => {
    assert.deepEqual(
      identityParts({
        birthDate: '1982-05-01',
        today: TODAY,
        preferredName: 'Dima',
        chartNumber: 'C-1006',
        responsible: null,
      }),
      ['\u201CDima\u201D', '44 y', 'DOB 1982-05-01', 'C-1006'],
    );
  });

  it('omits the preferred name when there is none', () => {
    assert.deepEqual(
      identityParts({ birthDate: null, today: TODAY, preferredName: null, chartNumber: null, responsible: null }),
      [DOB_NOT_RECORDED],
    );
  });

  it('names the language of an interpreter chip and sorts it first among warnings, after alerts and before status', () => {
    const shown = chips({
      history: history({ allergies: [allergy('1', 'Penicillin', null)] }),
      summary: summary({
        identity: { ...PLAIN_IDENTITY, language: 'ru', interpreter_needed: true },
        money: { balance_cents: 41200, patient_due_cents: 15000, insurance_pending_cents: 61200 },
      }),
    });
    assert.deepEqual(
      shown.map((chip) => [chip.kind, chip.text, chip.testid]),
      [
        ['alert', 'Penicillin', 'banner-allergy'],
        ['warning', 'Interpreter \u00B7 Russian', 'banner-interpreter'],
        ['warning', HISTORY_NOT_REVIEWED, 'banner-review'],
      ],
    );
  });

  it('adds no interpreter chip for a language alone', () => {
    const shown = chips({ summary: summary({ identity: { ...PLAIN_IDENTITY, language: 'es' } }) });
    assert.deepEqual(shown.map((chip) => chip.testid), ['banner-review']);
  });

  it('names a language by its common name and returns an unknown code as typed', () => {
    assert.equal(languageName('ru'), 'Russian');
    assert.equal(languageName('es'), 'Spanish');
    assert.equal(languageName('hmn'), 'hmn');
  });

  it('carries sex, language and provider of record in the name tooltip, each only when present', () => {
    const identity = {
      ...PLAIN_IDENTITY,
      sex: 'female',
      language: 'es',
      provider_of_record: { id: 'p1', name: 'Dr. Naomi Abernathy' },
    };
    assert.equal(nameTitle(identity), 'female \u00B7 Spanish \u00B7 Provider of record Dr. Naomi Abernathy');
    assert.equal(nameTitle({ ...PLAIN_IDENTITY, language: 'ru' }), 'Russian');
    assert.equal(nameTitle(PLAIN_IDENTITY), undefined);
    assert.equal(nameTitle(null), undefined);
  });
});

describe('banner chips', () => {
  it('uses the substance as an allergy short form and the flag label, not the drug, as a risk short form', () => {
    const shown = chips({
      history: history({
        last_review: REVIEW,
        allergies: [allergy('1', 'Penicillin', 'Rash')],
        risk_flags: [
          flag('premedication', 'Amoxicillin 2 g, 1 hour before'),
          flag('anticoagulant', 'Warfarin'),
        ],
      }),
    });
    const allergyChip = shown.find((chip) => chip.testid === 'banner-allergy');
    const premed = shown.find((chip) => chip.testid === 'banner-premed');
    const anticoagulant = shown.find((chip) => chip.testid === 'banner-flag-anticoagulant');
    assert.ok(allergyChip);
    assert.ok(premed);
    assert.ok(anticoagulant);
    assert.equal(allergyChip.text, 'Penicillin · Rash');
    assert.equal(allergyChip.short, 'Penicillin');
    assert.equal(premed.text, 'Premed · Amoxicillin 2 g, 1 hour before');
    assert.equal(premed.short, 'Premed');
    assert.notEqual(premed.short, 'Amoxicillin 2 g, 1 hour before');
    assert.equal(anticoagulant.text, 'Anticoagulant · Warfarin');
    assert.equal(anticoagulant.short, 'Anticoagulant');
    assert.notEqual(anticoagulant.short, 'Warfarin');
  });

  it('leaves Allergies not asked unchanged as its own short form', () => {
    const unknown = chips({ history: history({ allergy_status: 'unknown_history' }) })[0];
    assert.equal(unknown?.text, ALLERGIES_NOT_ASKED);
    assert.equal(unknown?.short, ALLERGIES_NOT_ASKED);
  });

  it('shows each active allergy with its reaction as an alert, before warnings and status', () => {
    const shown = chips({
      history: history({ allergies: [allergy('1', 'Penicillin', 'rash'), allergy('2', 'Latex', null), allergy('3', 'Old', 'x', 'entered_in_error')] }),
      summary: summary({ money: { balance_cents: 41200, patient_due_cents: 15000, insurance_pending_cents: 61200 } }),
    });
    assert.deepEqual(
      shown.map((chip) => [chip.kind, chip.text]),
      [
        ['alert', 'Penicillin · rash'],
        ['alert', 'Latex'],
        ['warning', HISTORY_NOT_REVIEWED],
      ],
    );
  });

  it('keeps the unasked allergy warning, because an unknown history is a safety risk, and says nothing for no known allergies', () => {
    assert.deepEqual(chips({ history: history({ allergy_status: 'unknown_history' }) })[0], {
      key: 'allergies-unknown',
      kind: 'alert-unknown',
      text: ALLERGIES_NOT_ASKED,
      short: ALLERGIES_NOT_ASKED,
      testid: 'banner-allergy-unknown',
    });
    assert.deepEqual(chips({ history: history({ allergy_status: 'no_known_allergies' }) }).map((chip) => chip.key), ['review']);
  });

  it('falls back to the header alerts when the history read failed', () => {
    assert.deepEqual(
      chips({ history: null, alerts: ['Penicillin'] }).map((chip) => [chip.kind, chip.text]),
      [['alert', 'Penicillin']],
    );
  });

  it('warns that the history is not reviewed and says nothing once it is', () => {
    const reviewed = chips({
      history: history({ last_review: { user_name: 'M. Rao', recorded_at: '2026-09-14 10:00:00', lists: ['allergy'], patient_confirmed: false, at_visit: false } }),
    });
    assert.deepEqual(reviewed, []);
  });

  it('leaves money, coverage and a due recall off the banner', () => {
    const shown = chips({
      history: history({ last_review: { user_name: 'M. Rao', recorded_at: '2026-09-14 10:00:00', lists: [], patient_confirmed: false, at_visit: false } }),
      summary: summary({
        coverage: [COVERAGE, { ...COVERAGE, carrier: 'Aetna', plan_name: 'HMO', ordinal: 'secondary', annual_max_kind: 'unlimited', annual_max_cents: null }],
        recall: { last_trigger_date: '2026-05-11', due_date: TODAY },
        money: { balance_cents: 106750, patient_due_cents: 15000, insurance_pending_cents: 73250, write_off_pending_cents: 33500 },
      }),
    });
    assert.deepEqual(shown, []);
  });

  it('shows no chip for an absence: no coverage, no recall due date, or no balance owed', () => {
    const absent = chips({
      history: history({ last_review: { user_name: 'M. Rao', recorded_at: '2026-09-14 10:00:00', lists: [], patient_confirmed: false, at_visit: false } }),
      summary: summary({
        coverage: [],
        recall: { last_trigger_date: '2026-06-01', due_date: null },
        money: { balance_cents: 0, patient_due_cents: 0, insurance_pending_cents: 5000 },
      }),
    });
    assert.deepEqual(absent, []);
  });

  it('shows no money chip for a balance above zero, at zero, or below zero', () => {
    const money = (balance: number) =>
      chips({
        summary: summary({ money: { balance_cents: balance, patient_due_cents: 0, insurance_pending_cents: 0, write_off_pending_cents: 0 } }),
      }).some((chip) => chip.testid === 'banner-money');
    assert.equal(money(1), false);
    assert.equal(money(0), false);
    assert.equal(money(-500), false);
  });
});

describe('banner chip rows', () => {
  it('keeps the chips that fit on the first row, in order, and sends the rest to the second row', () => {
    assert.equal(chipsThatFit([100, 100, 100], 6, 400), 3);
    assert.equal(chipsThatFit([100, 100, 100], 6, 206), 2);
    assert.equal(chipsThatFit([100, 100, 100], 6, 205), 1);
    assert.equal(chipsThatFit([100], 6, 50), 0);
    assert.equal(chipsThatFit([], 6, 0), 0);
  });

  it('switches the single longest alert to its short form and leaves the shorter one full', () => {
    const fitted = fitAlertRow([200, 100], [50, 40], [true, true], 0, 150, 128);
    assert.deepEqual(fitted.form, ['short', 'full']);
    assert.deepEqual(fitted.rowOne, [0, 1]);
    assert.deepEqual(fitted.rowTwo, []);
  });

  it('switches only the first alert when two full widths tie', () => {
    const fitted = fitAlertRow([100, 100], [40, 40], [true, true], 0, 140, 128);
    assert.deepEqual(fitted.form, ['short', 'full']);
    assert.deepEqual(fitted.limits, [null, null]);
  });

  it('does not switch back to a longer form once a later short step makes room', () => {
    const fitted = fitAlertRow([300, 200, 180], [100, 150, 50], [true, true, true], 0, 400, 128);
    assert.deepEqual(fitted.form, ['short', 'short', 'short']);
    assert.deepEqual(fitted.rowOne, [0, 1, 2]);
  });

  it('ellipsizes one short form down to the minimum and sends the other alert to row two', () => {
    const fitted = fitAlertRow([400, 400], [200, 200], [true, true], 0, 228, 128);
    assert.deepEqual(fitted.form, ['short', 'full']);
    assert.deepEqual(fitted.limits, [128, null]);
    assert.deepEqual(fitted.rowOne, [0]);
    assert.deepEqual(fitted.rowTwo, [1]);
  });

  it('uses the minimum constant when the caller omits it, so a lower floor would keep both alerts on row one', async () => {
    const banner = await import('./banner.ts');
    const room = banner.ALERT_SHORT_MINIMUM + 100;
    const fitted = banner.fitAlertRow([400, 400], [200, 200], [true, true], 0, room);
    assert.equal(fitted.limits[0], banner.ALERT_SHORT_MINIMUM);
    assert.deepEqual(fitted.rowOne, [0]);
    assert.deepEqual(fitted.rowTwo, [1]);
    assert.equal(fitted.form[1], 'full');
  });

  it('does not ellipsize a short form at or under the minimum and sends it to row two instead', () => {
    const fitted = fitAlertRow([300], [100], [true], 0, 80, 128);
    assert.deepEqual(fitted.rowOne, []);
    assert.deepEqual(fitted.rowTwo, [0]);
    assert.equal(fitted.limits[0], null);
    assert.equal(fitted.form[0], 'full');
    const atFloor = fitAlertRow([300], [128], [true], 0, 80, 128);
    assert.deepEqual(atFloor.rowTwo, [0]);
    assert.equal(atFloor.limits[0], null);
  });

  it('keeps a warning at full text on row two when the alerts cannot make room without going under the minimum', () => {
    const fitted = fitAlertRow([200, 200], [200, 160], [true, false], 0, 100, 128);
    assert.deepEqual(fitted.rowOne, []);
    assert.deepEqual(fitted.rowTwo, [0, 1]);
    assert.equal(fitted.form[1], 'full');
    assert.equal(fitted.limits[1], null);
  });

  it('shortens the alert and keeps the warning full when both still fit on row one', () => {
    const fitted = fitAlertRow([100, 80], [40, 80], [true, false], 0, 150, 128);
    assert.deepEqual(fitted.form, ['short', 'full']);
    assert.deepEqual(fitted.limits, [null, null]);
    assert.deepEqual(fitted.rowOne, [0, 1]);
    assert.deepEqual(fitted.rowTwo, []);
  });

  it('counts the gap, so an alert and a warning that miss by one pixel split rows', () => {
    const fitted = fitAlertRow([100, 80], [40, 80], [true, false], 4, 123, 128);
    assert.deepEqual(fitted.rowOne, [0]);
    assert.deepEqual(fitted.rowTwo, [1]);
    assert.equal(fitted.form[0], 'short');
    assert.equal(fitted.form[1], 'full');
  });

  it('puts an alert that cannot fit at the minimum on row two ahead of every warning', () => {
    const fitted = fitAlertRow([50, 200, 70, 80], [50, 200, 70, 80], [true, true, false, false], 0, 60, 128);
    assert.deepEqual(fitted.rowOne, [0]);
    assert.deepEqual(fitted.rowTwo, [1, 2, 3]);
    assert.equal(fitted.limits[0], null);
    assert.equal(fitted.limits[1], null);
    assert.equal(fitted.form[1], 'full');
    assert.equal(fitted.form[2], 'full');
    assert.equal(fitted.form[3], 'full');
  });

  it('leaves a full form alone when its short form is not narrower', () => {
    const fitted = fitAlertRow([90, 40], [100, 10], [true, true], 0, 100, 128);
    assert.deepEqual(fitted.form, ['full', 'short']);
  });

  it('ellipsizes an alert that is already as short as its text, and stops at the minimum', () => {
    const fitted = fitAlertRow([200], [200], [true], 0, 150, 128);
    assert.deepEqual(fitted.form, ['short']);
    assert.deepEqual(fitted.limits, [150]);
    assert.deepEqual(fitted.rowOne, [0]);
    const floored = fitAlertRow([400, 280], [200, 180], [true, true], 0, 300, 128);
    assert.deepEqual(floored.form, ['short', 'short']);
    assert.deepEqual(floored.limits, [128, 172]);
    assert.deepEqual(floored.rowOne, [0, 1]);
  });
});

describe('banner tool labels', () => {
  it('moves a guarantor into the name tooltip only below the wide tools, and names a guardian differently', async () => {
    const banner = await import('./banner.ts');
    const base = 'female · Spanish';
    const guarantor = 'Guarantor Daniel Chen (other)';
    const guardian = 'Guardian Ana Ruiz (guardian)';
    assert.equal(banner.whoTitleForWidth(base, guarantor, false), base);
    assert.equal(banner.whoTitleForWidth(base, guarantor, true), `${base} · ${guarantor}`);
    assert.equal(banner.whoTitleForWidth(base, null, true), base);
    assert.equal(banner.whoTitleForWidth(undefined, guardian, true), guardian);
    assert.equal(
      banner.identityResponsible({ name: 'Ana Ruiz', relationship: 'guardian', is_guardian: true }),
      guardian,
    );
    assert.equal(
      banner.identityResponsible({ name: 'Daniel Chen', relationship: 'other', is_guardian: false }),
      guarantor,
    );
    assert.equal(banner.identityResponsible({ name: 'Marisol Vega', relationship: 'self', is_guardian: false }), null);
    assert.equal(banner.identityResponsible(null), null);
  });
});

describe('alert pill titles', () => {
  it('puts the full alert text in the title and keeps a warning title as it is', () => {
    assert.equal(chipTitle({ key: 'a', kind: 'alert', text: 'Penicillin · Rash', testid: 'banner-allergy' }), 'Penicillin · Rash');
    assert.equal(
      chipTitle({
        key: 'p',
        kind: 'alert',
        text: 'Premed · Amoxicillin 2 g, 1 hour before',
        testid: 'banner-premed',
        title: 'Recorded by Dana Reyes',
      }),
      'Premed · Amoxicillin 2 g, 1 hour before · Recorded by Dana Reyes',
    );
    assert.equal(
      chipTitle({
        key: 'w',
        kind: 'alert',
        text: 'Anticoagulant · Warfarin',
        testid: 'banner-flag-anticoagulant',
        title: 'Recorded by Dr. Naomi Abernathy',
      }),
      'Anticoagulant · Warfarin · Recorded by Dr. Naomi Abernathy',
    );
    assert.equal(
      chipTitle({ key: 'asa', kind: 'warning', text: 'ASA III', testid: 'banner-asa', title: 'Recorded by Dana Reyes' }),
      'Recorded by Dana Reyes',
    );
    assert.equal(chipTitle({ key: 'r', kind: 'warning', text: 'History not reviewed', testid: 'banner-review' }), undefined);
  });
});

const ALL_ALERT_FLAGS = [
  flag('prosthetic_joint', 'L knee 2021'),
  flag('immunosuppression', 'steroids'),
  flag('bisphosphonate', 'alendronate'),
  flag('anticoagulant', 'warfarin'),
  flag('pregnancy', 'due Mar 2027'),
  flag('premedication', 'amoxicillin 2 g'),
];

const flagChips = (risk_flags: HistoryEntryPayload[], extra: Partial<MedicalHistoryPayload> = {}) =>
  chips({ history: history({ allergy_status: 'no_known_allergies', last_review: REVIEW, risk_flags, ...extra }) });

const REVIEW = {
  user_name: 'Dana Reyes',
  recorded_at: '2026-11-01T15:00:00Z',
  lists: ['allergies'],
  patient_confirmed: false,
  at_visit: false,
};

describe('risk flag and vital sign chips', () => {
  it('shows every flag except ASA as a red alert chip in the fixed order whatever order they were recorded in', () => {
    const result = flagChips([...ALL_ALERT_FLAGS, flag('asa', 'II')]);
    const alerts = result.filter((chip) => chip.kind === 'alert');
    assert.deepEqual(
      alerts.map((chip) => chip.text),
      [
        'Premed · amoxicillin 2 g',
        'Pregnant · due Mar 2027',
        'Anticoagulant · warfarin',
        'Bisphosphonate · alendronate',
        'Immunosuppressed · steroids',
        'Prosthetic joint · L knee 2021',
      ],
    );
  });

  it('omits an inactive or entered-in-error flag', () => {
    const result = flagChips([flag('anticoagulant', 'warfarin', 'inactive'), flag('pregnancy', 'x', 'entered_in_error')]);
    assert.deepEqual(result, []);
  });

  it('drops a taken premed from the banner and keeps the other alert chips', () => {
    const taken = { user_name: 'Rosa Kim', recorded_at: '2026-11-11T13:40:00Z' };
    const result = flagChips([flag('premedication', 'amoxicillin 2 g'), flag('anticoagulant', 'warfarin')], {
      premed_taken_today: taken,
    });
    assert.equal(result.some((chip) => chip.testid === 'banner-premed-taken'), false);
    assert.equal(result.some((chip) => chip.testid === 'banner-premed'), false);
    assert.deepEqual(
      result.map((chip) => [chip.kind, chip.text, chip.testid]),
      [['alert', 'Anticoagulant · warfarin', 'banner-flag-anticoagulant']],
    );
  });

  it('keeps ASA III and above as warnings and drops ASA I and II', () => {
    const chip = (level: string) => flagChips([flag('asa', level)])[0];
    assert.equal(chip('I'), undefined);
    assert.equal(chip('II'), undefined);
    assert.deepEqual(
      ['III', 'IV', 'V', 'VI'].map((level) => [chip(level).text, chip(level).kind]),
      [
        ['ASA III', 'warning'],
        ['ASA IV', 'warning'],
        ['ASA V', 'warning'],
        ['ASA VI', 'warning'],
      ],
    );
  });

  it('warns on a systolic of 180 or a diastolic of 110 and drops a reading one point below either', () => {
    const chip = (bp: string) => flagChips([], { vitals: [reading(bp, null, '2026-11-11T15:00:00Z', TODAY)] })[0];
    assert.equal(chip('180/90')?.kind, 'warning');
    assert.equal(chip('180/90')?.text, 'BP 180/90');
    assert.equal(chip('150/110')?.kind, 'warning');
    assert.equal(chip('150/110')?.text, 'BP 150/110');
    assert.equal(chip('179/109'), undefined);
    assert.equal(chip('120/80'), undefined);
  });

  it('puts pulse, time and recorder on a dangerous blood pressure and drops a normal reading', () => {
    const warning = flagChips([], { vitals: [reading('180/90', '72', '2026-11-11T13:40:00Z', TODAY)] });
    assert.equal(warning[0].text, 'BP 180/90');
    assert.equal(warning[0].title, 'pulse 72 · 7:40 AM · recorded by Dana Reyes');
    const normal = flagChips([], { vitals: [reading('128/82', '72', '2026-11-11T13:40:00Z', TODAY)] });
    assert.deepEqual(normal, []);
  });

  it('shows no blood pressure chip for a reading from an earlier day', () => {
    const result = flagChips([], { vitals: [reading('120/80', null, '2026-11-10T15:00:00Z', '2026-11-10')] });
    assert.deepEqual(result, []);
  });

  it('shows the latest active reading of today only, and drops it when that reading is not a warning', () => {
    const latestWarning = flagChips([], {
      vitals: [
        reading('120/80', null, '2026-11-11T15:00:00Z', TODAY),
        reading('190/120', null, '2026-11-11T17:00:00Z', TODAY),
      ],
    });
    assert.deepEqual(latestWarning.map((chip) => chip.text), ['BP 190/120']);
    const latestStatus = flagChips([], {
      vitals: [
        reading('180/90', null, '2026-11-11T15:00:00Z', TODAY),
        reading('140/90', null, '2026-11-11T16:00:00Z', TODAY),
        { ...reading('190/120', null, '2026-11-11T17:00:00Z', TODAY), status: 'entered_in_error' },
      ],
    });
    assert.deepEqual(latestStatus, []);
  });

  it('keeps alert chips before warnings and drops a normal blood pressure', () => {
    const result = flagChips([flag('asa', 'III'), flag('anticoagulant', 'warfarin')], {
      vitals: [reading('120/80', null, '2026-11-11T15:00:00Z', TODAY)],
    });
    assert.deepEqual(
      result.map((chip) => [chip.kind, chip.testid]),
      [
        ['alert', 'banner-flag-anticoagulant'],
        ['warning', 'banner-asa'],
      ],
    );
  });

  it('shows no flag or vital chip when the history read is missing', () => {
    assert.deepEqual(chips({ history: null }), []);
  });
});

function labCase(overrides: Partial<SummaryLabCasePayload>): SummaryLabCasePayload {
  return {
    id: 'l1',
    items: [{ plan_item_id: 'i1', item_text: '#14 D2740 Crown' }],
    lab_id: 'lab-1',
    lab_name: 'Dental Arts',
    provider_name: 'Dr. Naomi Abernathy',
    material: 'Zirconia',
    shade: null,
    impression_on: '2026-11-04',
    impression_method: 'impression',
    stage: 'sent',
    due_on: '2026-11-11',
    sent_on: '2026-11-05',
    at_lab_on: null,
    shipped_on: null,
    received_on: null,
    cost_cents: null,
    invoice_number: null,
    invoiced_on: null,
    fee_cents: null,
    margin_cents: null,
    visit_date: null,
    visit_date_withheld: false,
    seat_visits: [],
    overdue: true,
    allowed_actions: ['acknowledge', 'ship', 'receive', 'invoice', 'link_visit'],
    ...overrides,
  };
}

describe('banner lab chip', () => {
  const reviewed = history({ last_review: { user_name: 'M. Rao', recorded_at: '2026-09-14 10:00:00', lists: [], patient_confirmed: false, at_visit: false } });

  it('shows one warning chip named Lab not back when a case is overdue, however many are', () => {
    const shown = chips({
      history: reviewed,
      summary: summary({ lab_cases: [labCase({ id: 'a' }), labCase({ id: 'b', lab_name: 'Other Lab' })] }),
    });
    assert.deepEqual(
      shown.map((chip) => [chip.kind, chip.text, chip.testid]),
      [['warning', 'Lab not back', 'banner-lab']],
    );
    assert.equal(shown[0].title, '#14 D2740 Crown · due Nov 11; #14 D2740 Crown · due Nov 11');
  });

  it('shows the year in the tooltip for a due date outside the current office year', () => {
    const shown = chips({ history: reviewed, summary: summary({ lab_cases: [labCase({ due_on: '2025-12-30' })] }) });
    assert.equal(shown[0].title, '#14 D2740 Crown · due Dec 30, 2025');
  });

  it('shows no chip for a case that is sent but not due, or received', () => {
    const cases = [labCase({ id: 'a', overdue: false }), labCase({ id: 'b', stage: 'received', received_on: '2026-11-08', overdue: false })];
    assert.deepEqual(chips({ history: reviewed, summary: summary({ lab_cases: cases }) }), []);
  });

  it('puts the chip after the alerts', () => {
    const shown = chips({
      history: history({ allergies: [allergy('a1', 'Penicillin', null)] }),
      summary: summary({ lab_cases: [labCase({})] }),
    });
    assert.deepEqual(
      shown.map((chip) => chip.kind),
      ['alert', 'warning', 'warning'],
    );
    assert.equal(shown[2].text, 'Lab not back');
  });
});

describe('banner alerts and warnings', () => {
  it('keeps alerts and every warning and drops neutral status chips', () => {
    const shown = chips({
      history: history({
        allergy_status: 'unknown_history',
        risk_flags: [flag('asa', 'III')],
        vitals: [reading('180/90', '72', '2026-11-11T15:00:00Z', TODAY)],
      }),
      summary: summary({
        identity: { ...PLAIN_IDENTITY, language: 'ru', interpreter_needed: true },
        money: { balance_cents: 41200, patient_due_cents: 15000, insurance_pending_cents: 61200, write_off_pending_cents: 0 },
        coverage: [COVERAGE],
        recall: { last_trigger_date: '2026-05-11', due_date: TODAY },
        lab_cases: [labCase({})],
      }),
    });
    assert.deepEqual(
      shown.map((chip) => [chip.kind, chip.text, chip.testid, chip.title ?? '']),
      [
        ['alert-unknown', ALLERGIES_NOT_ASKED, 'banner-allergy-unknown', ''],
        ['warning', 'Interpreter · Russian', 'banner-interpreter', ''],
        ['warning', HISTORY_NOT_REVIEWED, 'banner-review', ''],
        ['warning', 'ASA III', 'banner-asa', 'Recorded by Dana Reyes'],
        ['warning', 'Lab not back', 'banner-lab', '#14 D2740 Crown · due Nov 11'],
        ['warning', 'BP 180/90', 'banner-bp', 'pulse 72 · 9:00 AM · recorded by Dana Reyes'],
      ],
    );
  });

  it('drops neutral chips and keeps only the alert chips that name a risk', () => {
    const shown = chips({
      history: history({
        last_review: REVIEW,
        allergies: [allergy('1', 'Penicillin', 'rash')],
        risk_flags: [flag('premedication', 'amoxicillin 2 g'), flag('anticoagulant', 'warfarin'), flag('asa', 'II')],
        vitals: [reading('128/82', '72', '2026-11-11T13:40:00Z', TODAY)],
        premed_taken_today: { user_name: 'Rosa Kim', recorded_at: '2026-11-11T13:40:00Z' },
      }),
      summary: summary({
        money: { balance_cents: 29500, patient_due_cents: 0, insurance_pending_cents: 29500, write_off_pending_cents: 0 },
        coverage: [COVERAGE],
        recall: { last_trigger_date: '2026-06-01', due_date: '2026-12-01' },
      }),
    });
    assert.deepEqual(
      shown.map((chip) => [chip.kind, chip.text, chip.testid]),
      [
        ['alert', 'Penicillin · rash', 'banner-allergy'],
        ['alert', 'Anticoagulant · warfarin', 'banner-flag-anticoagulant'],
      ],
    );
  });
});
