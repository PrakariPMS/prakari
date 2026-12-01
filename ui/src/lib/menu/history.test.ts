import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { CoreCommandPayload, HistoryEntryPayload, MedicalHistoryPayload } from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import { assertStopsBeforeWrites, guardedMenu } from './heldKeyGuard.ts';
import type { SelectOption } from './model.ts';
import {
  HistoryRefused,
  sentenceLabel,
  NEEDS_A_MEDICATION,
  NEEDS_A_REASON,
  NEEDS_AN_ALLERGEN,
  NOTHING_IN_ERROR,
  NOTHING_TO_CORRECT,
  runAllergy,
  runCorrect,
  runEnded,
  runEnteredInError,
  runPremedTaken,
  runRiskFlag,
  runVitals,
  NEEDS_A_BLOOD_PRESSURE,
  NOTHING_ENDED,
  runMedication,
  runNoKnownAllergies,
  runReviewed,
  type HistoryFlow,
} from './history.ts';

type Answer = { input: string } | { select: string } | { cancel: true };

type Seen = {
  inputs: Array<{ prompt: string; initial: string | undefined }>;
  selects: Array<{ prompt: string; options: readonly SelectOption[] }>;
  posts: CoreCommandPayload[];
};

function entry(overrides: Partial<HistoryEntryPayload>): HistoryEntryPayload {
  return {
    id: 'entry-1',
    name: 'Penicillin',
    detail: 'Hives',
    source: null,
    status: 'active',
    provenance: 'recorded',
    recorded_at: '2026-11-11 15:00:00',
    recorded_on: '2026-11-11',
    recorded_by: 'Dr. Reyes',
    allowed_actions: ['revise', 'enter_in_error'],
    superseded: [],
    ...overrides,
  };
}

function history(overrides: Partial<MedicalHistoryPayload> = {}): MedicalHistoryPayload {
  return {
    allergy_status: 'has_allergies',
    last_review: null,
    allergies: [],
    medications: [],
    risk_flags: [],
    vitals: [],
    premed_taken_today: null,
    ...overrides,
  };
}

function harness(answers: Answer[], read: MedicalHistoryPayload = history(), appointmentId: string | null = null) {
  const seen: Seen = { inputs: [], selects: [], posts: [] };
  const waited: unknown[] = [];
  const queue = [...answers];
  const next = (): Answer => {
    const answer = queue.shift();
    if (answer === undefined) throw new Error('the flow asked more than the test answered');
    if ('cancel' in answer) throw new MenuCancel();
    return answer;
  };
  const flow: HistoryFlow = {
    menu: {
      select: async (options, opts) => {
        seen.selects.push({ prompt: opts?.prompt ?? '', options });
        const answer = next();
        if (!('select' in answer)) throw new Error('expected a select answer');
        return answer.select;
      },
      input: async (prompt, opts) => {
        seen.inputs.push({ prompt, initial: opts?.initial });
        const answer = next();
        if (!('input' in answer)) throw new Error('expected an input answer');
        return answer.input;
      },
      wait: <T>(read: Promise<T>): Promise<T> => {
        waited.push(read);
        return read;
      },
    },
    readHistory: async () => read,
    post: async (command) => {
      seen.posts.push(command);
    },
    patientName: 'Marisol Vega',
    appointmentId,
  };
  return { flow, seen, waited, left: () => queue.length };
}

const YES = { select: 'confirm' };

describe('recording an allergy or a medication', () => {
  it('asks Allergen then Reaction, confirms with the patient named, and posts the allergy', async () => {
    const { flow, seen } = harness([{ input: ' Penicillin ' }, { input: 'Hives' }, YES]);
    await runAllergy(flow);
    assert.deepEqual(
      seen.inputs.map((item) => item.prompt),
      ['Allergen', 'Reaction'],
    );
    assert.equal(seen.selects[0]?.prompt, 'Record allergy');
    assert.equal(seen.selects[0]?.options[0]?.label, 'Record allergy Penicillin for Marisol Vega?');
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'allergy', name: 'Penicillin', detail: 'Hives' }]);
  });

  it('posts a blank reaction as null', async () => {
    const { flow, seen } = harness([{ input: 'Latex' }, { input: '  ' }, YES]);
    await runAllergy(flow);
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'allergy', name: 'Latex', detail: null }]);
  });

  it('refuses a blank allergen after the first step and posts nothing', async () => {
    const { flow, seen } = harness([{ input: ' ' }]);
    await assert.rejects(runAllergy(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_AN_ALLERGEN);
    assert.deepEqual(seen.posts, []);
  });

  it('asks Medication, Dosage and optional Source and posts the medication', async () => {
    const withSource = harness([{ input: 'Warfarin' }, { input: '5 mg daily' }, { input: ' Patient ' }, YES]);
    await runMedication(withSource.flow);
    assert.deepEqual(
      withSource.seen.inputs.map((item) => item.prompt),
      ['Medication', 'Dosage', 'Source'],
    );
    assert.deepEqual(withSource.seen.posts, [
      { command: 'record_history', kind: 'medication', name: 'Warfarin', detail: '5 mg daily', source: 'Patient' },
    ]);
  });

  it('refuses a blank medication name', async () => {
    const { flow, seen } = harness([{ input: '' }]);
    await assert.rejects(runMedication(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_A_MEDICATION);
    assert.deepEqual(seen.posts, []);
  });

  it('posts nothing when the confirm is cancelled', async () => {
    const { flow, seen } = harness([{ input: 'Latex' }, { input: '' }, { cancel: true }]);
    await assert.rejects(runAllergy(flow), MenuCancel);
    assert.deepEqual(seen.posts, []);
  });
});

describe('no known allergies and reviewed', () => {
  it('confirms then posts no_known_allergies', async () => {
    const { flow, seen } = harness([YES]);
    await runNoKnownAllergies(flow);
    assert.equal(seen.selects[0]?.options[0]?.label, 'Record no known allergies for Marisol Vega?');
    assert.deepEqual(seen.posts, [{ command: 'no_known_allergies' }]);
  });

  it('posts nothing when no known allergies is cancelled', async () => {
    const { flow, seen } = harness([{ cancel: true }]);
    await assert.rejects(runNoKnownAllergies(flow), MenuCancel);
    assert.deepEqual(seen.posts, []);
  });

  it('confirms then reviews the allergy and medication lists', async () => {
    const { flow, seen } = harness([{ select: 'n' }, YES]);
    await runReviewed(flow);
    assert.equal(seen.selects[0]?.prompt, 'Patient confirmed');
    assert.equal(seen.selects[1]?.options[0]?.label, 'Mark the allergy, medication and risk flag lists reviewed for Marisol Vega?');
    assert.deepEqual(seen.posts, [{ command: 'review_history', lists: ['allergy', 'medication', 'risk_flag'], patient_confirmed: false }]);
    assert.equal(Object.hasOwn(seen.posts[0] ?? {}, 'appointment_id'), false);
  });

  it('the reviewed flow asks whether the patient confirmed and posts the answer with the visit', async () => {
    const confirmed = harness([{ select: 'y' }, YES], history(), 'visit-today');
    await runReviewed(confirmed.flow);
    assert.deepEqual(
      confirmed.seen.selects[0]?.options.map((option) => [option.id, option.key, option.label]),
      [
        ['y', 'y', 'The patient confirmed the lists'],
        ['n', 'n', 'Reviewed without the patient'],
      ],
    );
    assert.equal(confirmed.seen.selects[0]?.prompt, 'Patient confirmed');
    assert.equal(
      confirmed.seen.selects[1]?.options[0]?.label,
      'Mark the allergy, medication and risk flag lists reviewed and confirmed by the patient for Marisol Vega?',
    );
    assert.deepEqual(confirmed.seen.posts, [
      {
        command: 'review_history',
        lists: ['allergy', 'medication', 'risk_flag'],
        patient_confirmed: true,
        appointment_id: 'visit-today',
      },
    ]);

    const declined = harness([{ select: 'n' }, YES], history(), 'visit-today');
    await runReviewed(declined.flow);
    assert.equal(
      declined.seen.selects[1]?.options[0]?.label,
      'Mark the allergy, medication and risk flag lists reviewed for Marisol Vega?',
    );
    assert.deepEqual(declined.seen.posts, [
      {
        command: 'review_history',
        lists: ['allergy', 'medication', 'risk_flag'],
        patient_confirmed: false,
        appointment_id: 'visit-today',
      },
    ]);

    const noVisit = harness([{ select: 'y' }, YES]);
    await runReviewed(noVisit.flow);
    assert.deepEqual(noVisit.seen.posts, [
      {
        command: 'review_history',
        lists: ['allergy', 'medication', 'risk_flag'],
        patient_confirmed: true,
      },
    ]);
    assert.equal(Object.hasOwn(noVisit.seen.posts[0] ?? {}, 'appointment_id'), false);
  });

  it('escape at the patient confirmed step posts nothing', async () => {
    const { flow, seen } = harness([{ cancel: true }]);
    await assert.rejects(runReviewed(flow), MenuCancel);
    assert.equal(seen.selects[0]?.prompt, 'Patient confirmed');
    assert.equal(seen.selects.length, 1);
    assert.deepEqual(seen.posts, []);
  });

  it('posts nothing when the review is cancelled', async () => {
    const { flow, seen } = harness([{ select: 'y' }, { cancel: true }]);
    await assert.rejects(runReviewed(flow), MenuCancel);
    assert.equal(seen.selects[1]?.prompt, 'Reviewed');
    assert.deepEqual(seen.posts, []);
  });
});

describe('correcting an entry', () => {
  const listed = history({
    allergies: [
      entry({ id: 'a-1' }),
      entry({ id: 'a-2', name: 'Latex', detail: null, allowed_actions: ['enter_in_error'] }),
    ],
    medications: [entry({ id: 'm-1', name: 'Warfarin', detail: '5 mg', source: 'Patient' })],
  });

  it('lists only the entries that allow revise, labelled by kind', async () => {
    const { flow, seen } = harness([{ cancel: true }], listed);
    await assert.rejects(runCorrect(flow), MenuCancel);
    assert.deepEqual(
      seen.selects[0]?.options.map((option) => [option.id, option.label]),
      [
        ['a-1', 'Allergy · Penicillin · Hives'],
        ['m-1', 'Medication · Warfarin · 5 mg'],
      ],
    );
  });

  it('asks the reason before the fields, prefills the fields and posts the revision with the reason', async () => {
    const { flow, seen } = harness(
      [{ select: 'a-1' }, { input: ' Charted for the wrong patient ' }, { input: 'Amoxicillin' }, { input: 'Rash' }, YES],
      listed,
    );
    await runCorrect(flow);
    assert.deepEqual(seen.inputs, [
      { prompt: 'Reason', initial: undefined },
      { prompt: 'Allergen', initial: 'Penicillin' },
      { prompt: 'Reaction', initial: 'Hives' },
    ]);
    assert.deepEqual(seen.posts, [
      {
        command: 'revise_history',
        kind: 'allergy',
        id: 'a-1',
        name: 'Amoxicillin',
        detail: 'Rash',
        reason: 'Charted for the wrong patient',
      },
    ]);
  });

  it('uses the medication prompts including prefilled source for a medication', async () => {
    const updated = harness(
      [{ select: 'm-1' }, { input: 'Pharmacy confirmed' }, { input: 'Warfarin' }, { input: '2.5 mg' }, { input: ' Pharmacy ' }, YES],
      listed,
    );
    await runCorrect(updated.flow);
    assert.deepEqual(updated.seen.inputs, [
      { prompt: 'Reason', initial: undefined },
      { prompt: 'Medication', initial: 'Warfarin' },
      { prompt: 'Dosage', initial: '5 mg' },
      { prompt: 'Source', initial: 'Patient' },
    ]);
    assert.deepEqual(updated.seen.posts, [
      {
        command: 'revise_history',
        kind: 'medication',
        id: 'm-1',
        name: 'Warfarin',
        detail: '2.5 mg',
        source: 'Pharmacy',
        reason: 'Pharmacy confirmed',
      },
    ]);

    const cleared = harness(
      [{ select: 'm-1' }, { input: 'Dose changed' }, { input: 'Warfarin' }, { input: '' }, { input: '' }, YES],
      listed,
    );
    await runCorrect(cleared.flow);
    assert.deepEqual(cleared.seen.posts, [
      { command: 'revise_history', kind: 'medication', id: 'm-1', name: 'Warfarin', detail: null, reason: 'Dose changed' },
    ]);
    assert.equal(Object.hasOwn(cleared.seen.posts[0] ?? {}, 'source'), false);
  });

  it('refuses a blank reason before asking for any field and posts nothing', async () => {
    const { flow, seen } = harness([{ select: 'a-1' }, { input: '  ' }], listed);
    await assert.rejects(runCorrect(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_A_REASON);
    assert.equal(seen.inputs.length, 1);
    assert.deepEqual(seen.posts, []);
  });

  it('refuses a blank corrected name', async () => {
    const { flow, seen } = harness([{ select: 'a-1' }, { input: 'Typo' }, { input: '' }], listed);
    await assert.rejects(runCorrect(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_AN_ALLERGEN);
    assert.deepEqual(seen.posts, []);
  });

  it('says there is nothing to correct when no entry allows revise', async () => {
    const { flow } = harness([], history({ allergies: [entry({ allowed_actions: ['enter_in_error'] })] }));
    await assert.rejects(runCorrect(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NOTHING_TO_CORRECT);
  });
});

describe('entering an entry in error', () => {
  const listed = history({
    allergies: [entry({ id: 'a-1', allowed_actions: ['revise'] }), entry({ id: 'a-2', name: 'Latex', detail: null })],
  });

  it('lists only the entries that allow enter_in_error, asks a reason, confirms and posts', async () => {
    const { flow, seen } = harness([{ select: 'a-2' }, { input: 'Wrong chart' }, YES], listed);
    await runEnteredInError(flow);
    assert.deepEqual(
      seen.selects[0]?.options.map((option) => option.id),
      ['a-2'],
    );
    assert.equal(seen.selects[1]?.options[0]?.label, 'Mark allergy Latex entered in error for Marisol Vega?');
    assert.deepEqual(seen.posts, [
      { command: 'history_entered_in_error', kind: 'allergy', id: 'a-2', reason: 'Wrong chart' },
    ]);
  });

  it('refuses a blank reason and posts nothing', async () => {
    const { flow, seen } = harness([{ select: 'a-2' }, { input: '' }], listed);
    await assert.rejects(runEnteredInError(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_A_REASON);
    assert.deepEqual(seen.posts, []);
  });

  it('says there is nothing to mark when no entry allows it', async () => {
    const { flow } = harness([], history());
    await assert.rejects(runEnteredInError(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NOTHING_IN_ERROR);
  });
});

describe('recording vitals', () => {
  it('asks blood pressure then pulse, confirms and posts the vital sign with the typed text', async () => {
    const { flow, seen } = harness([{ input: ' 128/82 ' }, { input: '72' }, YES]);
    await runVitals(flow);
    assert.deepEqual(
      seen.inputs.map((item) => item.prompt),
      ['Blood pressure', 'Pulse'],
    );
    assert.equal(seen.selects[0]?.options[0]?.label, 'Record blood pressure 128/82 for Marisol Vega?');
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'vital_sign', name: '128/82', detail: '72' }]);
  });

  it('posts a skipped pulse as null', async () => {
    const { flow, seen } = harness([{ input: '120/80' }, { input: '' }, YES]);
    await runVitals(flow);
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'vital_sign', name: '120/80', detail: null }]);
  });

  it('leaves a malformed pressure for the server to refuse', async () => {
    const { flow, seen } = harness([{ input: '80/120' }, { input: '' }, YES]);
    await runVitals(flow);
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'vital_sign', name: '80/120', detail: null }]);
  });

  it('refuses a blank pressure before asking the pulse', async () => {
    const { flow, seen } = harness([{ input: ' ' }]);
    await assert.rejects(runVitals(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_A_BLOOD_PRESSURE);
    assert.equal(seen.inputs.length, 1);
    assert.deepEqual(seen.posts, []);
  });
});

describe('recording a risk flag', () => {
  it('numbers the nine flags 1 to 9 in the design order', async () => {
    const { flow, seen } = harness([{ cancel: true }]);
    await assert.rejects(runRiskFlag(flow), MenuCancel);
    assert.deepEqual(
      seen.selects[0]?.options.map((option) => [option.key, option.id]),
      [
        ['1', 'asa'],
        ['2', 'pregnancy'],
        ['3', 'premedication'],
        ['4', 'anticoagulant'],
        ['5', 'bisphosphonate'],
        ['6', 'immunosuppression'],
        ['7', 'prosthetic_joint'],
        ['8', 'tobacco'],
        ['9', 'diabetes'],
      ],
    );
  });

  const prompts: Array<[string, string, string]> = [
    ['asa', 'Class', 'II'],
    ['pregnancy', 'Due date or weeks', '2027-03-10'],
    ['premedication', 'Regimen', 'amoxicillin 2 g'],
    ['anticoagulant', 'Drug', 'warfarin'],
    ['bisphosphonate', 'Drug', 'alendronate'],
    ['immunosuppression', 'Cause', 'transplant'],
    ['prosthetic_joint', 'Joint and year', 'L knee 2021'],
    ['tobacco', 'Tobacco use', '10+/day'],
    ['diabetes', 'HbA1c percent, none or hba1c unknown', '7.2'],
  ];
  for (const [flag, prompt, detail] of prompts) {
    it(`asks ${prompt} for ${flag} and posts that detail`, async () => {
      const { flow, seen } = harness([{ select: flag }, { input: detail }, YES]);
      await runRiskFlag(flow);
      assert.deepEqual(seen.inputs, [{ prompt, initial: undefined }]);
      assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'risk_flag', name: flag, detail }]);
    });
  }

  it('uppercases an ASA class', async () => {
    const { flow, seen } = harness([{ select: 'asa' }, { input: 'iii' }, YES]);
    await runRiskFlag(flow);
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'risk_flag', name: 'asa', detail: 'III' }]);
  });

  it('lowercases a tobacco use and a diabetes detail', async () => {
    for (const [flag, typed, sent] of [
      ['tobacco', 'Former', 'former'],
      ['diabetes', 'HbA1c Unknown', 'hba1c unknown'],
    ]) {
      const { flow, seen } = harness([{ select: flag }, { input: typed }, YES]);
      await runRiskFlag(flow);
      assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'risk_flag', name: flag, detail: sent }]);
    }
  });

  it('posts a skipped optional detail as null', async () => {
    const { flow, seen } = harness([{ select: 'anticoagulant' }, { input: '' }, YES]);
    await runRiskFlag(flow);
    assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'risk_flag', name: 'anticoagulant', detail: null }]);
  });

  it('refuses a blank regimen and a blank class without posting', async () => {
    for (const [flag, message] of [
      ['premedication', 'Enter the premedication regimen.'],
      ['asa', 'Enter the ASA class, I to VI.'],
      ['tobacco', 'Enter the tobacco use: never, former, <10/day or 10+/day.'],
      ['diabetes', 'Enter none, hba1c unknown, or the HbA1c percent, for example 7.2.'],
    ]) {
      const { flow, seen } = harness([{ select: flag }, { input: ' ' }]);
      await assert.rejects(runRiskFlag(flow), (error: unknown) => error instanceof HistoryRefused && error.message === message);
      assert.deepEqual(seen.posts, []);
    }
  });

  it('skips the flag choice when the flag is named and asks only that flag its detail', async () => {
    for (const [flag, prompt, typed, sent] of [
      ['tobacco', 'Tobacco use', 'Never', 'never'],
      ['diabetes', 'HbA1c percent, none or hba1c unknown', '7.2', '7.2'],
    ]) {
      const { flow, seen } = harness([{ input: typed }, YES]);
      await runRiskFlag(flow, flag);
      assert.deepEqual(seen.inputs, [{ prompt, initial: undefined }]);
      assert.deepEqual(seen.selects.map((select) => select.prompt), ['Record risk flag']);
      assert.deepEqual(seen.posts, [{ command: 'record_history', kind: 'risk_flag', name: flag, detail: sent }]);
    }
  });

  it('confirms with the flag and the patient named', async () => {
    const { flow, seen } = harness([{ select: 'prosthetic_joint' }, { input: 'L knee 2021' }, YES]);
    await runRiskFlag(flow);
    assert.equal(seen.selects[1]?.options[0]?.label, 'Record prosthetic joint for Marisol Vega?');
  });
});

describe('premed taken', () => {
  const premed = entry({ id: 'f-1', name: 'premedication', detail: 'amoxicillin 2 g' });

  it('names the active regimen in the confirm and posts premed_taken', async () => {
    const { flow, seen } = harness([YES], history({ risk_flags: [premed] }));
    await runPremedTaken(flow);
    assert.equal(seen.selects[0]?.options[0]?.label, 'Record premedication (amoxicillin 2 g) taken for Marisol Vega?');
    assert.deepEqual(seen.posts, [{ command: 'premed_taken' }]);
  });

  it('ignores an ended premedication flag when naming the regimen', async () => {
    const ended = entry({ id: 'f-0', name: 'premedication', detail: 'old regimen', status: 'inactive' });
    const { flow, seen } = harness([YES], history({ risk_flags: [ended] }));
    await runPremedTaken(flow);
    assert.equal(seen.selects[0]?.options[0]?.label, 'Record premedication taken for Marisol Vega?');
  });

  it('still posts when no premed flag exists so the server gives the refusal', async () => {
    const { flow, seen } = harness([YES]);
    await runPremedTaken(flow);
    assert.deepEqual(seen.posts, [{ command: 'premed_taken' }]);
  });

  it('posts nothing when cancelled', async () => {
    const { flow, seen } = harness([{ cancel: true }], history({ risk_flags: [premed] }));
    await assert.rejects(runPremedTaken(flow), MenuCancel);
    assert.deepEqual(seen.posts, []);
  });
});

describe('ending an entry', () => {
  const listed = history({
    allergies: [entry({ id: 'a-1', allowed_actions: ['revise'] })],
    medications: [entry({ id: 'm-1', name: 'Warfarin', detail: '5 mg', allowed_actions: ['inactivate'] })],
    risk_flags: [
      entry({ id: 'f-1', name: 'anticoagulant', detail: 'warfarin', allowed_actions: ['revise', 'enter_in_error', 'inactivate'] }),
      entry({ id: 'f-2', name: 'asa', detail: 'II', status: 'inactive', allowed_actions: ['enter_in_error'] }),
    ],
  });

  it('lists only the entries that allow inactivate, labelled by kind', async () => {
    const { flow, seen } = harness([{ cancel: true }], listed);
    await assert.rejects(runEnded(flow), MenuCancel);
    assert.deepEqual(
      seen.selects[0]?.options.map((option) => [option.id, option.label]),
      [
        ['m-1', 'Medication · Warfarin · 5 mg'],
        ['f-1', 'Risk flag · Anticoagulant · warfarin'],
      ],
    );
  });

  it('asks a required reason, confirms and posts history_inactivated with the entry kind', async () => {
    const { flow, seen } = harness([{ select: 'f-1' }, { input: ' Stopped warfarin ' }, YES], listed);
    await runEnded(flow);
    assert.equal(seen.selects[1]?.options[0]?.label, 'End risk flag Anticoagulant for Marisol Vega?');
    assert.deepEqual(seen.posts, [
      { command: 'history_inactivated', kind: 'risk_flag', id: 'f-1', reason: 'Stopped warfarin' },
    ]);
  });

  it('refuses a blank reason and posts nothing', async () => {
    const { flow, seen } = harness([{ select: 'f-1' }, { input: ' ' }], listed);
    await assert.rejects(runEnded(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NEEDS_A_REASON);
    assert.deepEqual(seen.posts, []);
  });

  it('says there is nothing to end when no entry allows it', async () => {
    const { flow } = harness([], history());
    await assert.rejects(runEnded(flow), (error: unknown) => error instanceof HistoryRefused && error.message === NOTHING_ENDED);
  });
});

describe('correcting and entering in error the new kinds', () => {
  const listed = history({
    risk_flags: [entry({ id: 'f-1', name: 'premedication', detail: 'amoxicillin 2 g' })],
    vitals: [entry({ id: 'v-1', name: '120/80', detail: '72' })],
  });

  it('lists risk flags and vitals among the entries to correct', async () => {
    const { flow, seen } = harness([{ cancel: true }], listed);
    await assert.rejects(runCorrect(flow), MenuCancel);
    assert.deepEqual(
      seen.selects[0]?.options.map((option) => [option.id, option.label]),
      [
        ['f-1', 'Risk flag · Premedication · amoxicillin 2 g'],
        ['v-1', 'Vitals · 120/80 · pulse 72'],
      ],
    );
  });

  it('corrects a flag through its own detail prompt, prefilled, keeping the flag', async () => {
    const { flow, seen } = harness([{ select: 'f-1' }, { input: 'Dose changed' }, { input: 'amoxicillin 3 g' }, YES], listed);
    await runCorrect(flow);
    assert.deepEqual(seen.inputs, [
      { prompt: 'Reason', initial: undefined },
      { prompt: 'Regimen', initial: 'amoxicillin 2 g' },
    ]);
    assert.deepEqual(seen.posts, [
      { command: 'revise_history', kind: 'risk_flag', id: 'f-1', name: 'premedication', detail: 'amoxicillin 3 g', reason: 'Dose changed' },
    ]);
  });

  it('refuses a blank corrected regimen', async () => {
    const { flow, seen } = harness([{ select: 'f-1' }, { input: 'Typo' }, { input: '' }], listed);
    await assert.rejects(
      runCorrect(flow),
      (error: unknown) => error instanceof HistoryRefused && error.message === 'Enter the premedication regimen.',
    );
    assert.deepEqual(seen.posts, []);
  });

  it('corrects vitals through the blood pressure and pulse prompts', async () => {
    const { flow, seen } = harness([{ select: 'v-1' }, { input: 'Misread' }, { input: '118/76' }, { input: '' }, YES], listed);
    await runCorrect(flow);
    assert.deepEqual(seen.inputs, [
      { prompt: 'Reason', initial: undefined },
      { prompt: 'Blood pressure', initial: '120/80' },
      { prompt: 'Pulse', initial: '72' },
    ]);
    assert.deepEqual(seen.posts, [
      { command: 'revise_history', kind: 'vital_sign', id: 'v-1', name: '118/76', detail: null, reason: 'Misread' },
    ]);
  });

  it('marks a flag entered in error with its label in the confirm and its kind in the post', async () => {
    const { flow, seen } = harness([{ select: 'f-1' }, { input: 'Wrong chart' }, YES], listed);
    await runEnteredInError(flow);
    assert.equal(seen.selects[1]?.options[0]?.label, 'Mark risk flag Premedication entered in error for Marisol Vega?');
    assert.deepEqual(seen.posts, [
      { command: 'history_entered_in_error', kind: 'risk_flag', id: 'f-1', reason: 'Wrong chart' },
    ]);
  });
});

describe('risk flag confirm wording', () => {
  it('keeps an acronym and lower-cases only the first letter of a word', () => {
    assert.equal(sentenceLabel('ASA class'), 'ASA class');
    assert.equal(sentenceLabel('Premedication'), 'premedication');
    assert.equal(sentenceLabel('Prosthetic joint'), 'prosthetic joint');
  });
});

describe('history reads', () => {
  const listed = history({
    allergies: [entry({ id: 'a-1', allowed_actions: ['revise', 'enter_in_error', 'inactivate'] })],
    risk_flags: [entry({ id: 'f-1', name: 'premedication', detail: 'amoxicillin 2 g' })],
  });

  it('reads the history through wait for correct, enter in error, premed taken and ending', async () => {
    const correct = harness([{ cancel: true }], listed);
    await assert.rejects(runCorrect(correct.flow), MenuCancel);
    const error = harness([{ cancel: true }], listed);
    await assert.rejects(runEnteredInError(error.flow), MenuCancel);
    const premed = harness([{ cancel: true }], listed);
    await assert.rejects(runPremedTaken(premed.flow), MenuCancel);
    const ended = harness([{ cancel: true }], listed);
    await assert.rejects(runEnded(ended.flow), MenuCancel);
    assert.deepEqual([correct, error, premed, ended].map((run) => run.waited.length), [1, 1, 1, 1]);
  });
});

describe('held keys stop before a write', () => {
  const RICH = history({
    allergies: [entry({ id: 'a-1' })],
    medications: [entry({ id: 'm-1', name: 'Warfarin', detail: '5 mg', allowed_actions: ['revise', 'enter_in_error', 'inactivate'] })],
    risk_flags: [entry({ id: 'f-1', name: 'premedication', detail: 'amoxicillin 2 g', allowed_actions: ['revise', 'enter_in_error', 'inactivate'] })],
  });
  const FLOWS: Array<[string, (flow: HistoryFlow) => Promise<void>, string]> = [
    ['allergy', runAllergy, 'Record allergy'],
    ['medication', runMedication, 'Record medication'],
    ['no known allergies', runNoKnownAllergies, 'No known allergies'],
    ['reviewed', runReviewed, 'Reviewed'],
    ['correct', runCorrect, 'Save correction'],
    ['entered in error', runEnteredInError, 'Entered in error'],
    ['vitals', runVitals, 'Record vitals'],
    ['risk flag', runRiskFlag, 'Record risk flag'],
    ['premed taken', runPremedTaken, 'Premed taken'],
    ['ended', runEnded, 'End entry'],
  ];

  for (const [name, run, prompt] of FLOWS) {
    it(`${name} stops at its confirm with nothing posted`, async () => {
      const { flow, seen } = harness([], RICH);
      const guard = guardedMenu({}, { 'Blood pressure': '128/82', Pulse: '72' });
      Object.assign(flow, { menu: { ...flow.menu, ...guard.menu } });
      await assertStopsBeforeWrites(guard, () => run(flow), () => seen.posts, prompt);
    });
  }
});
