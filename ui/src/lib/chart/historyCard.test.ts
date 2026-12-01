import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { HistoryEntryPayload } from '../api/types.ts';
import {
  NOT_RECORDED,
  NOT_REVIEWED,
  activeEntries,
  entryText,
  latestVital,
  reviewText,
  riskLineText,
  statusText,
  supersededText,
  vitalsText,
} from './historyCard.ts';

describe('history card text', () => {
  it('names each allergy status', () => {
    assert.equal(statusText('unknown_history'), 'Allergies not asked');
    assert.equal(statusText('no_known_allergies'), 'No known allergies');
    assert.equal(statusText('has_allergies'), 'Has allergies');
  });

  it('says who reviewed, when and which lists, or that no review exists', () => {
    assert.equal(reviewText(null, 'UTC'), NOT_REVIEWED);
    assert.equal(
      reviewText(
        {
          user_name: 'Dr. Cole',
          recorded_at: '2026-11-11 09:00:00',
          lists: ['allergy', 'medication', 'risk_flag'],
          patient_confirmed: false,
          at_visit: false,
        },
        'America/Los_Angeles',
      ),
      'Reviewed by Dr. Cole · 2026-11-11 01:00 · allergies, medications, risk flags',
    );
  });

  it('adds the patient confirmation and the visit only when each is true', () => {
    const review = {
      user_name: 'Dr. Cole',
      recorded_at: '2026-11-11 09:00:00',
      lists: ['allergy', 'medication', 'risk_flag'],
    };
    const base = 'Reviewed by Dr. Cole · 2026-11-11 01:00 · allergies, medications, risk flags';
    assert.equal(
      reviewText({ ...review, patient_confirmed: false, at_visit: false }, 'America/Los_Angeles'),
      base,
    );
    assert.equal(
      reviewText({ ...review, patient_confirmed: true, at_visit: false }, 'America/Los_Angeles'),
      `${base} · confirmed by the patient`,
    );
    assert.equal(
      reviewText({ ...review, patient_confirmed: false, at_visit: true }, 'America/Los_Angeles'),
      `${base} · at the visit`,
    );
    assert.equal(
      reviewText({ ...review, patient_confirmed: true, at_visit: true }, 'America/Los_Angeles'),
      `${base} · confirmed by the patient · at the visit`,
    );
  });

  it('lists only active entries, so an entry entered in error leaves the card', () => {
    const entry = (id: string, status: string): HistoryEntryPayload => ({
      id,
      name: id,
      detail: null,
      source: null,
      status,
      provenance: 'recorded',
      recorded_at: '2026-11-11T15:00:00Z',
      recorded_on: '2026-11-11',
      recorded_by: 'Dana Reyes',
      allowed_actions: [],
      superseded: [],
    });
    assert.deepEqual(
      activeEntries([entry('a', 'active'), entry('b', 'entered_in_error'), entry('c', 'active')]).map((item) => item.id),
      ['a', 'c'],
    );
  });

  it('joins an entry name and its detail and drops a missing detail', () => {
    assert.equal(entryText({ name: 'Penicillin', detail: 'Hives' }), 'Penicillin · Hives');
    assert.equal(entryText({ name: 'Latex', detail: null }), 'Latex');
  });

  it('writes a superseded version as was, date and reason', () => {
    assert.equal(
      supersededText({ name: 'Penicillin', detail: 'Hives', source: null, superseded_at: '2026-11-11 10:30:00', reason: 'Typo' }, 'UTC'),
      'was: Penicillin · Hives, superseded 2026-11-11, Typo',
    );
  });

  it('dates a superseded version by the office day when the UTC day is the next one', () => {
    assert.equal(
      supersededText(
        { name: 'Penicillin', detail: null, source: null, superseded_at: '2026-11-12T03:30:00.000Z', reason: 'Typo' },
        'America/Los_Angeles',
      ),
      'was: Penicillin, superseded 2026-11-11, Typo',
    );
  });
});

function risk(name: string, detail: string | null, status = 'active'): HistoryEntryPayload {
  return {
    id: name,
    name,
    detail,
    source: null,
    status,
    provenance: 'recorded',
    recorded_at: '2026-11-11T15:00:00Z',
    recorded_on: '2026-11-11',
    recorded_by: 'Dana Reyes',
    allowed_actions: [],
    superseded: [],
  };
}

describe('medical card risk and vitals text', () => {
  it('puts ASA first and the other active flags in the fixed order on one line', () => {
    const line = riskLineText(
      [
        risk('prosthetic_joint', 'L knee 2021'),
        risk('anticoagulant', 'warfarin'),
        risk('asa', 'III'),
        risk('premedication', 'amoxicillin 2 g'),
        risk('pregnancy', 'x', 'inactive'),
      ],
      null,
      'UTC',
    );
    assert.equal(line, 'ASA III; Premed · amoxicillin 2 g; Anticoagulant · warfarin; Prosthetic joint · L knee 2021');
  });

  it('adds the time premed was taken, in office time, to the premed item only', () => {
    const taken = { user_name: 'Rosa Kim', recorded_at: '2026-11-11T13:40:00Z' };
    assert.equal(
      riskLineText([risk('premedication', 'amoxicillin 2 g'), risk('anticoagulant', 'warfarin')], taken, 'America/Chicago'),
      'Premed · amoxicillin 2 g · taken 7:40 AM; Anticoagulant · warfarin',
    );
  });

  it('says the latest reading with pulse and time, naming the day only when it is not today, or that none is recorded', () => {
    const older = { ...risk('140/90', null), recorded_at: '2026-11-09T15:00:00Z', recorded_on: '2026-11-09' };
    const newer = { ...risk('120/80', '64'), recorded_at: '2026-11-10T15:00:00Z', recorded_on: '2026-11-10' };
    const gone = { ...risk('200/100', null, 'entered_in_error'), recorded_at: '2026-11-11T15:00:00Z' };
    const latest = latestVital([newer, older, gone]);
    assert.equal(vitalsText(latest, '2026-11-11', 'America/Chicago'), '120/80 · pulse 64 · 2026-11-10 9:00 AM');
    assert.equal(vitalsText(latest, '2026-11-10', 'America/Chicago'), '120/80 · pulse 64 · today 9:00 AM');
    assert.equal(vitalsText(latestVital([]), '2026-11-11', 'UTC'), NOT_RECORDED);
    assert.equal(NOT_RECORDED, 'Not recorded');
  });
});
