import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { PerioExamPayload } from '../api/types.ts';
import { PERIO_CAL_FORMULA } from './perioGrid.ts';
import {
  READINGS_BEING_SAVED,
  EXAM_IN_ERROR_NOT_PRINTED,
  NO_EXAM_TO_PRINT,
  printRefusal,
  reportHeader,
  reportLegend,
  type ReportContext,
} from './perioReport.ts';

function exam(overrides: Partial<PerioExamPayload> = {}): PerioExamPayload {
  return {
    id: 'exam-1',
    chart_id: 'chart-1',
    exam_on: '2026-11-13',
    recorded_at: '2026-11-13 15:00:00',
    status: 'recorded',
    finished_at: null,
    carried_from: null,
    sites_assessed: 120,
    sites_eligible: 168,
    bleeding_sites: 45,
    bleeding_pct_tenths: 375,
    coverage: 'partial',
    sites_carried: 0,
    recorded_by: [],
    last_event_id: 'event-1',
    stage: null,
    grade: null,
    bone_loss_pct: null,
    sites: [],
    teeth: [],
    absent_teeth: [],
    allowed_actions: [],
    enter_in_error_refusal: null,
    finish_refusal: null,
    ...overrides,
  };
}

const context: ReportContext = {
  patientName: 'Marisol Vega',
  birthDate: '1984-03-09',
  chartNumber: 'C-1042',
  today: '2026-11-15',
  timeZone: 'America/Chicago',
};

const FROM_NOV_9 = { exam_id: 'old', exam_on: '2026-11-09' };

function header(overrides: Partial<PerioExamPayload> = {}, over: Partial<ReportContext> = {}): string[] {
  return reportHeader(exam(overrides), { ...context, ...over });
}

describe('perio report header', () => {
  it('opens with the title, the patient line, the exam line, coverage and bleeding, and closes with the print line, for a draft', () => {
    assert.deepEqual(header(), [
      'Periodontal exam report',
      'Marisol Vega · born Mar 9, 1984 · chart C-1042',
      'Exam Nov 13, 2026 · In progress, not finished',
      'Coverage: 120/168 sites assessed · partial',
      'Bleeding on probing 37.5% of probed sites (45 of 120)',
      'Printed Nov 15, 2026 · measurements in mm',
    ]);
  });

  it('names the finish date in the office zone, not the UTC date', () => {
    const lines = header({ status: 'finished', finished_at: '2026-11-14 02:30:00', coverage: 'complete' });
    assert.equal(lines[2], 'Exam Nov 13, 2026 · Finished Nov 13, 2026');
    assert.equal(lines[3], 'Coverage: 120/168 sites assessed · complete');
  });

  it('marks a finished exam with partial coverage as incomplete', () => {
    const lines = header({ status: 'finished', finished_at: '2026-11-13 18:00:00', coverage: 'partial' });
    assert.equal(lines[2], 'Exam Nov 13, 2026 · Finished Nov 13, 2026 · incomplete');
  });

  it('leaves out the born date and the chart number the patient does not have', () => {
    assert.equal(header({}, { birthDate: null, chartNumber: null })[1], 'Marisol Vega');
    assert.equal(header({}, { chartNumber: null })[1], 'Marisol Vega · born Mar 9, 1984');
    assert.equal(header({}, { birthDate: null })[1], 'Marisol Vega · chart C-1042');
  });

  it('says no site was assessed when the percentage is null', () => {
    const lines = header({ bleeding_pct_tenths: null, bleeding_sites: 0, sites_assessed: 0 });
    assert.equal(lines[4], 'Bleeding on probing — (no site assessed)');
    assert.equal(lines.some((line) => line.includes('% of probed')), false);
  });

  it('writes the percentage with one decimal', () => {
    assert.equal(header({ bleeding_pct_tenths: 1000, bleeding_sites: 120 })[4], 'Bleeding on probing 100.0% of probed sites (120 of 120)');
    assert.equal(
      header({ bleeding_pct_tenths: 5, bleeding_sites: 1, sites_assessed: 20 })[4],
      'Bleeding on probing 0.5% of probed sites (1 of 20)',
    );
  });

  it('lists the teeth with no readings on the exam date in the order sent', () => {
    assert.ok(header({ absent_teeth: [1, 16, 17, 32] }).includes('No readings on the exam date (missing, unerupted or pontic): #1, #16, #17, #32'));
    assert.equal(header().some((line) => line.startsWith('No readings')), false);
  });

  it('names who recorded the exam, joined by commas, and omits the line when nobody did', () => {
    assert.ok(header({ recorded_by: ['Rosa Kim', 'Dr. Cole'] }).includes('Recorded by Rosa Kim, Dr. Cole'));
    assert.equal(header({ recorded_by: [] }).some((line) => line.startsWith('Recorded by')), false);
  });

  it('counts the carried sites and names the exam they came from', () => {
    assert.ok(
      header({ sites_carried: 48, carried_from: FROM_NOV_9 }).includes('48 sites show values carried from the Nov 9, 2026 exam, not remeasured'),
    );
    assert.equal(header({ sites_carried: 0, carried_from: FROM_NOV_9 }).some((line) => line.includes('carried')), false);
  });

  it('says one carried site in the singular and an unknown source as an earlier exam', () => {
    assert.ok(
      header({ sites_carried: 1, carried_from: FROM_NOV_9 }).includes('1 site shows values carried from the Nov 9, 2026 exam, not remeasured'),
    );
    assert.ok(header({ sites_carried: 3 }).includes('3 sites show values carried from an earlier exam, not remeasured'));
  });

  it('prints stage, grade and bone loss as entered, each only when set', () => {
    assert.ok(header({ stage: 3, grade: 'B', bone_loss_pct: 33 }).includes('Stage III · Grade B · bone loss 33% (as entered; not computed)'));
    assert.ok(header({ stage: 2 }).includes('Stage II (as entered; not computed)'));
    assert.ok(header({ bone_loss_pct: 15 }).includes('bone loss 15% (as entered; not computed)'));
    assert.equal(header().some((line) => line.includes('as entered')), false);
  });

  it('keeps the printed line last and the recorded, carried and staging lines in the design order', () => {
    const lines = header({ recorded_by: ['Rosa Kim'], absent_teeth: [1], stage: 1, sites_carried: 2, carried_from: FROM_NOV_9 });
    assert.deepEqual(lines.slice(5), [
      'No readings on the exam date (missing, unerupted or pontic): #1',
      'Recorded by Rosa Kim',
      '2 sites show values carried from the Nov 9, 2026 exam, not remeasured',
      'Stage I (as entered; not computed)',
      'Printed Nov 15, 2026 · measurements in mm',
    ]);
  });
});

describe('perio report legend', () => {
  const fixed = [
    'Under each row of sites: Rec mm, then CAL mm.',
    PERIO_CAL_FORMULA,
    '– = assessed, exact depth not recorded (under threshold protocol). Blank = not measured. ! = depth and recession inconsistent, no CAL.',
    'Filled dot = bleeding. Square = suppuration. Small digit lower left = furcation 0–3. Digit under the tooth number = mobility 0–3.',
    'Bold = 4–5 mm. Bold in a heavy box = 6 mm or more.',
    'Struck column = no readings on the exam date.',
  ];

  it('prints the six fixed lines for an exam with no carried values, the struck column line last', () => {
    assert.deepEqual(reportLegend(exam()), fixed);
  });

  it('adds the carried line before the struck column line when sites are carried', () => {
    assert.deepEqual(reportLegend(exam({ sites_carried: 4, carried_from: FROM_NOV_9 })), [
      ...fixed.slice(0, 5),
      'Italic underlined = carried from the Nov 9, 2026 exam, not remeasured. Hollow dot = carried bleeding. Carried values are not counted as assessed.',
      fixed[5],
    ]);
  });

  it('names an earlier exam when the carried source is unknown', () => {
    assert.ok(
      reportLegend(exam({ sites_carried: 1 })).includes(
        'Italic underlined = carried from an earlier exam, not remeasured. Hollow dot = carried bleeding. Carried values are not counted as assessed.',
      ),
    );
  });
});

describe('perio report refusals', () => {
  it('refuses a new exam and an entered-in-error exam, each with its own sentence', () => {
    assert.equal(printRefusal(null, '', false), 'No perio exam to print.');
    assert.equal(printRefusal(exam({ status: 'entered_in_error' }), '', false), 'This exam was entered in error and is not printed.');
    assert.deepEqual(
      [NO_EXAM_TO_PRINT, EXAM_IN_ERROR_NOT_PRINTED],
      ['No perio exam to print.', 'This exam was entered in error and is not printed.'],
    );
  });

  it('allows a draft and a finished exam', () => {
    assert.equal(printRefusal(exam(), '', false), null);
    assert.equal(printRefusal(exam({ status: 'finished', finished_at: '2026-11-13 18:00:00' }), '', false), null);
  });

  it('refuses a printable exam with the held sentence it is given, and lets each standing refusal win over it', () => {
    const held = 'Send or discard the unsaved readings first (Ctrl+Space r u).';
    assert.equal(printRefusal(exam(), held, false), held);
    assert.equal(printRefusal(exam({ status: 'finished', finished_at: '2026-11-13 18:00:00' }), held, false), held);
    assert.equal(printRefusal(null, held, false), NO_EXAM_TO_PRINT);
    assert.equal(printRefusal(exam({ status: 'entered_in_error' }), held, false), EXAM_IN_ERROR_NOT_PRINTED);
  });

  it('refuses a printable exam while readings are being sent, and the held sentence and each standing refusal win over it', () => {
    const held = 'Send or discard the unsaved readings first (Ctrl+Space r u).';
    assert.equal(printRefusal(exam(), '', true), 'Wait for the readings to be saved.');
    assert.equal(READINGS_BEING_SAVED, 'Wait for the readings to be saved.');
    assert.equal(printRefusal(exam(), held, true), held);
    assert.equal(printRefusal(null, '', true), NO_EXAM_TO_PRINT);
    assert.equal(printRefusal(exam({ status: 'entered_in_error' }), '', true), EXAM_IN_ERROR_NOT_PRINTED);
  });
});
