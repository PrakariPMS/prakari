import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ChartEntryPayload, ChartNotePayload, HistoryDatePayload, OpenPlannedItemPayload, ProcedureCodePayload } from '../api/types.ts';
import { HISTORY_LABELS, MOUTH_TITLE, PLANNED_LABEL, entryState, mouthColumns, panelTitle, toothPanelColumns } from './toothPanel.ts';

function entry(overrides: Partial<ChartEntryPayload>): ChartEntryPayload {
  return {
    id: 'e',
    stream: 'finding',
    command_id: 'c',
    tooth: '14',
    surfaces: null,
    region_kind: null,
    region: null,
    kind: 'caries',
    material: null,
    label: '',
    status: 'recorded',
    date: '2026-01-01',
    provider: null,
    position: 1,
    undoable_by_reader: false,
    undo_command_id: null,
    allowed_actions: [],
    enter_in_error_refusal: null,
    ...overrides,
  };
}

function planned(id: string, tooth: string, codeId: string): OpenPlannedItemPayload {
  return {
    plan_item_id: id,
    procedure_code_id: codeId,
    label: 'crown',
    phase: 1,
    material: null,
    alloy: null,
    target: { numbering_system: 'universal', tooth, surfaces: null, region_kind: null, region: null },
  };
}

function note(id: string, teeth: string[], body: string, recordedAt: string): ChartNotePayload {
  return {
    id,
    body,
    revision_event_id: 'r',
    revision_hash: 'h',
    recorded_at: recordedAt,
    author_name: 'Dr. Rao',
    provider_name: null,
    appointment_id: null,
    teeth,
    procedure_ids: [],
    signed: null,
    allowed_actions: [],
    revisions: [],
  };
}

const CODES: ProcedureCodePayload[] = [
  { id: 'k1', code: 'D2740', label: 'Crown PFM', treatment_area: null, surface_count: null, chart_effect: null },
  { id: 'k2', code: 'D2391', label: 'Resin one surface', treatment_area: null, surface_count: null, chart_effect: null },
];

function columns(
  teeth: string[],
  entries: ChartEntryPayload[],
  plannedItems: OpenPlannedItemPayload[] = [],
  notes: ChartNotePayload[] = [],
  viewedDay: string | null = null,
) {
  const shown = toothPanelColumns({ teeth, entries, plannedItems, notes, codes: CODES, timeZone: 'UTC', viewedDay });
  return Object.fromEntries(shown.map((column) => [column.title, column.rows.map((row) => row.text)]));
}

describe('tooth panel title', () => {
  it('names one tooth, a span by its ends, and scattered teeth by list', () => {
    assert.equal(panelTitle([]), '');
    assert.equal(panelTitle(['14']), 'Tooth 14');
    assert.equal(panelTitle(['22', '20', '21']), 'Selected 20–22');
    assert.equal(panelTitle(['3', '7', '5']), 'Selected 3, 5, 7');
  });
});

describe('tooth panel columns', () => {
  it('sorts a tooth entries into existing, completed, planned, conditions and notes, newest first', () => {
    const shown = columns(
      ['14'],
      [
        entry({ id: 'f1', kind: 'existing_restoration', surfaces: 'O', date: '2025-05-01' }),
        entry({ id: 'p1', stream: 'procedure', kind: 'restoration', label: 'D2391', surfaces: 'B', date: '2026-03-02', provider: 'Dr. Rao', status: 'completed' }),
        entry({ id: 'p2', stream: 'procedure', kind: 'crown', label: 'D2740', date: '2026-11-11', provider: 'Dr. Rao', status: 'completed' }),
        entry({ id: 'c1', kind: 'fracture', date: '2026-04-01' }),
        entry({ id: 'other', kind: 'caries', tooth: '15' }),
      ],
      [planned('i1', '14', 'k1'), planned('i2', '15', 'k1')],
      [note('n1', ['14'], 'S: Cracked cusp\nO: mesial', '2026-11-10 23:30:00'), note('n2', ['3'], 'Other tooth', '2026-11-11 08:00:00')],
    );
    assert.deepEqual(shown, {
      Existing: ['2025-05-01 · Restoration · O'],
      Completed: ['2026-11-11 · D2740 Crown PFM · Dr. Rao', '2026-03-02 · D2391 Resin one surface · B · Dr. Rao'],
      Planned: [`${PLANNED_LABEL} · D2740 Crown PFM`],
      Conditions: ['2026-04-01 · Fracture'],
      Notes: ['2026-11-10 · S: Cracked cusp'],
    });
  });

  it('keeps the entry id on chart entries so a click selects it, and none on plan items or notes', () => {
    const shown = toothPanelColumns({
      teeth: ['14'],
      entries: [entry({ id: 'f1' })],
      plannedItems: [planned('i1', '14', 'k1')],
      notes: [note('n1', ['14'], 'x', '2026-11-11 08:00:00')],
      codes: CODES,
      timeZone: 'UTC',
      viewedDay: null,
    });
    assert.deepEqual(
      shown.flatMap((column) => column.rows.map((row) => [row.state, row.entryId])),
      [
        ['planned', null],
        ['condition', 'f1'],
        ['note', null],
      ],
    );
  });

  it('prefixes each row with its tooth when several teeth are selected', () => {
    const shown = columns(['20', '21'], [entry({ id: 'a', tooth: '20', kind: 'caries' }), entry({ id: 'b', tooth: '21', kind: 'caries' })]);
    assert.deepEqual(shown.Conditions, ['2026-01-01 · #20 · Caries', '2026-01-01 · #21 · Caries']);
  });

  it('lists the newest note first on one date and dates a note on the office day it was written', () => {
    const shown = toothPanelColumns({
      teeth: ['14'],
      entries: [],
      plannedItems: [],
      notes: [note('first', ['14'], 'First', '2026-11-11 15:00:00'), note('second', ['14'], '\nSecond', '2026-11-11 16:00:00')],
      codes: CODES,
      timeZone: 'America/Los_Angeles',
      viewedDay: null,
    });
    assert.deepEqual(shown.find((column) => column.key === 'note')?.rows.map((row) => row.text), [
      '2026-11-11 · Second',
      '2026-11-11 · First',
    ]);
  });

  it('names a restoration by its material and other entries by kind or code, then material, then surfaces', () => {
    const shown = columns(['14'], [
      entry({ id: 'r', kind: 'existing_restoration', material: 'amalgam', surfaces: 'O', date: '2026-01-03' }),
      entry({ id: 'c', kind: 'existing_crown', material: 'porcelain_fused_to_metal', date: '2026-01-02' }),
      entry({ id: 'u', kind: 'existing_restoration', material: 'unknown', surfaces: 'MO', date: '2026-01-01' }),
      entry({ id: 'p', stream: 'procedure', kind: 'crown', label: 'D2740', material: 'gold', date: '2026-01-04', provider: 'Dr. Rao' }),
    ]);
    assert.deepEqual(shown.Existing, [
      '2026-01-03 · Amalgam · O',
      '2026-01-02 · Crown · Porcelain fused to metal',
      '2026-01-01 · Restoration · MO',
    ]);
    assert.deepEqual(shown.Completed, ['2026-01-04 · D2740 Crown PFM · Gold · Dr. Rao']);
  });

  it('places a procedure under completed, an existing finding under existing and any other finding under conditions', () => {
    assert.equal(entryState({ stream: 'procedure', kind: 'crown' }), 'completed');
    assert.equal(entryState({ stream: 'finding', kind: 'existing_crown' }), 'existing');
    assert.equal(entryState({ stream: 'finding', kind: 'missing' }), 'condition');
  });
});

const VIEWED_DAY = '2022-03-10';
const DAY_BEFORE = '2022-03-09';
const DAY_AFTER = '2022-03-11';

function findingOn(id: string, date: string, kind: string): ChartEntryPayload {
  return entry({ id, kind, date, tooth: '14' });
}

function procedureOn(id: string, date: string, label: string): ChartEntryPayload {
  return entry({ id, stream: 'procedure', kind: 'crown', label, date, provider: 'Dr. Rao', status: 'completed', tooth: '14' });
}

describe('tooth panel on a viewed day', () => {
  it('lists a finding dated on the viewed day and the day before, and drops the finding dated the next day', () => {
    const shown = columns(
      ['14'],
      [
        findingOn('f-before', DAY_BEFORE, 'caries'),
        findingOn('f-on', VIEWED_DAY, 'fracture'),
        findingOn('f-after', DAY_AFTER, 'impacted'),
      ],
      [],
      [],
      VIEWED_DAY,
    );
    assert.deepEqual(shown, {
      Existing: [],
      Completed: [],
      Planned: [],
      Conditions: [`${VIEWED_DAY} · Fracture`, `${DAY_BEFORE} · Caries`],
      Notes: [],
    });
  });

  it('lists a procedure by its entry date on the viewed day and the day before, and drops the procedure dated the next day', () => {
    const shown = columns(
      ['14'],
      [
        procedureOn('p-before', DAY_BEFORE, 'D2391'),
        procedureOn('p-on', VIEWED_DAY, 'D2740'),
        procedureOn('p-after', DAY_AFTER, 'DEMO-RCT'),
      ],
      [],
      [],
      VIEWED_DAY,
    );
    assert.deepEqual(shown, {
      Existing: [],
      Completed: [`${VIEWED_DAY} · D2740 Crown PFM · Dr. Rao`, `${DAY_BEFORE} · D2391 Resin one surface · Dr. Rao`],
      Planned: [],
      Conditions: [],
      Notes: [],
    });
  });

  it('lists no plan items on a past view and still lists an entry dated that day', () => {
    const shown = columns(
      ['14'],
      [findingOn('f-on', VIEWED_DAY, 'fracture')],
      [planned('plan-crown', '14', 'k1'), planned('plan-other', '15', 'k2')],
      [],
      VIEWED_DAY,
    );
    assert.deepEqual(shown, {
      Existing: [],
      Completed: [],
      Planned: [],
      Conditions: [`${VIEWED_DAY} · Fracture`],
      Notes: [],
    });
  });

  it('lists a resolved finding dated on the viewed day, and lists it on today as well', () => {
    const resolved = entry({ id: 'f-resolved', kind: 'caries', date: VIEWED_DAY, status: 'resolved', tooth: '14' });
    const past = columns(['14'], [resolved], [], [], VIEWED_DAY);
    const today = columns(['14'], [resolved]);
    assert.deepEqual(past.Conditions, [`${VIEWED_DAY} · Caries`]);
    assert.deepEqual(today.Conditions, [`${VIEWED_DAY} · Caries`]);
  });

  it('on a past view the Notes column shows the text the note had that office day and omits a note written the next office day', () => {
    const earlier = note('old', ['14'], 'Corrected text', '2026-01-16 18:00:00');
    earlier.revisions = [
      {
        event_id: 'rev-1',
        body: 'Earlier text',
        recorded_at: '2026-01-14 20:00:00',
        author_name: 'Dr. Cole',
        reason: null,
        corrects_signed_event_id: null,
        signed: null,
      },
      {
        event_id: 'rev-2',
        body: 'Corrected text',
        recorded_at: '2026-01-16 18:00:00',
        author_name: 'Dr. Cole',
        reason: 'Wrong tooth',
        corrects_signed_event_id: null,
        signed: null,
      },
    ];
    earlier.revision_event_id = 'rev-2';
    const later = note('later', ['14'], 'Written after office midnight', '2026-01-16 08:30:00');
    later.revisions = [
      {
        event_id: 'later-rev',
        body: 'Written after office midnight',
        recorded_at: '2026-01-16 08:30:00',
        author_name: 'Dr. Cole',
        reason: null,
        corrects_signed_event_id: null,
        signed: null,
      },
    ];
    const shown = toothPanelColumns({
      teeth: ['14'],
      entries: [],
      plannedItems: [],
      notes: [earlier, later],
      codes: CODES,
      timeZone: 'America/Los_Angeles',
      viewedDay: '2026-01-15',
    });
    assert.deepEqual(shown.find((column) => column.key === 'note')?.rows.map((row) => row.text), ['2026-01-14 · Earlier text']);
  });

  it('lists a later finding, a later procedure and the plan item when the view is today', () => {
    const shown = columns(
      ['14'],
      [
        findingOn('f-before', DAY_BEFORE, 'caries'),
        findingOn('f-on', VIEWED_DAY, 'fracture'),
        findingOn('f-after', DAY_AFTER, 'impacted'),
        procedureOn('p-before', DAY_BEFORE, 'D2391'),
        procedureOn('p-on', VIEWED_DAY, 'D2740'),
        procedureOn('p-after', DAY_AFTER, 'DEMO-RCT'),
      ],
      [planned('plan-crown', '14', 'k1')],
      [],
      null,
    );
    assert.deepEqual(shown, {
      Existing: [],
      Completed: [
        `${DAY_AFTER} · DEMO-RCT · Dr. Rao`,
        `${VIEWED_DAY} · D2740 Crown PFM · Dr. Rao`,
        `${DAY_BEFORE} · D2391 Resin one surface · Dr. Rao`,
      ],
      Planned: [`${PLANNED_LABEL} · D2740 Crown PFM`],
      Conditions: [`${DAY_AFTER} · Impacted`, `${VIEWED_DAY} · Fracture`, `${DAY_BEFORE} · Caries`],
      Notes: [],
    });
  });
});

describe('mouth history columns', () => {
  const PROPHY: HistoryDatePayload = { kind: 'prophy', service_date: '2026-06-02', code: 'D1110', description: 'Adult cleaning' };
  const FMX: HistoryDatePayload = { kind: 'full_mouth', service_date: '2024-10-04', code: 'D0210', description: 'Full series' };

  it('is titled Mouth', () => {
    assert.equal(MOUTH_TITLE, 'Mouth');
  });

  it('makes one column per served kind in served order and none for absent kinds', () => {
    const columns = mouthColumns([PROPHY, FMX]);
    assert.deepEqual(columns.map((column) => [column.key, column.title]), [['prophy', 'Prophy'], ['full_mouth', 'FMX']]);
  });

  it('leads the row with the full date and follows with the code and its description, as a completed row nobody can select', () => {
    const [row] = mouthColumns([PROPHY])[0].rows;
    assert.deepEqual(
      [row.lead, row.what, row.text, row.state, row.entryId, row.by],
      ['2026-06-02', 'D1110 Adult cleaning', '2026-06-02 · D1110 Adult cleaning', 'completed', null, null],
    );
  });

  it('gives no columns when there are no history dates', () => {
    assert.deepEqual(mouthColumns([]), []);
  });

  it('labels all seven kinds and falls back to the raw kind for an unknown one', () => {
    const kinds = ['prophy', 'srp', 'exam', 'bitewings', 'full_mouth', 'panoramic', 'periapical'];
    const titles = mouthColumns(kinds.map((kind) => ({ ...PROPHY, kind }))).map((column) => column.title);
    assert.deepEqual(titles, ['Prophy', 'SRP', 'Exam', 'BWX', 'FMX', 'Pano', 'PA']);
    assert.equal(Object.keys(HISTORY_LABELS).length, 7);
    assert.equal(mouthColumns([{ ...PROPHY, kind: 'cephalometric' }])[0].title, 'cephalometric');
  });
});
