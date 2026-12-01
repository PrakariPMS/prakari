import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { entryContextRows, perioContextRows, perioUndoCommands, toothContextRows } from './contextRows.ts';
import { parse, type CodeInfo, type CodeLookup, type QuickLineContext } from './quickLine.ts';

const codes: CodeLookup = {
  forKey(key, shape) {
    const n = Math.min(Math.max(shape.surfaceCount, 1), 4);
    const tooth = (id: string, label: string): CodeInfo => ({
      id,
      label,
      treatmentArea: 'tooth',
      surfaceCount: null,
    });
    switch (key) {
      case 'resin':
        return { id: `ph-resin-${n}`, label: `resin ${n}`, treatmentArea: 'surface', surfaceCount: n };
      case 'amalgam':
        return { id: `ph-amalgam-${n}`, label: `amalgam ${n}`, treatmentArea: 'surface', surfaceCount: n };
      case 'crown':
        return tooth('ph-crown', 'crown');
      case 'root_canal':
        return tooth(`ph-rc-${shape.toothClass ?? 'molar'}`, 'root canal');
      case 'extraction':
        return tooth('ph-extraction', 'extraction');
      case 'sealant':
        return tooth('ph-sealant', 'sealant');
      case 'implant':
        return tooth('ph-implant', 'implant');
      case 'bridge_retainer':
        return tooth('ph-retainer', 'retainer');
      case 'bridge_pontic':
        return tooth('ph-pontic', 'pontic');
      case 'scaling':
        return { id: 'ph-scaling', label: 'scaling', treatmentArea: 'quadrant', surfaceCount: null };
      case 'prophy':
        return { id: 'ph-prophy', label: 'prophy', treatmentArea: 'mouth', surfaceCount: null };
    }
  },
  byNumber(word) {
    return word === 'x9999' ? { id: 'ph-x9999', label: 'x9999', treatmentArea: 'tooth', surfaceCount: null } : null;
  },
};

function ctx(): QuickLineContext {
  return {
    selection: [],
    perioTab: false,
    chartId: 'chart-1',
    today: '2026-11-06',
    providerId: 'prov-1',
    officeId: 'office-1',
    codeEdition: 'ph-edition',
    codes,
  };
}

describe('context rows', () => {
  it('offers undo only when the reader can undo and entered in error only when that action is allowed', () => {
    assert.deepEqual(
      entryContextRows({
        undoable_by_reader: true,
        undo_command_id: 'cmd-1',
        allowed_actions: ['revised'],
      }),
      [{ id: 'undo', label: 'Undo', kind: 'undo', commandId: 'cmd-1' }],
    );
    assert.deepEqual(
      entryContextRows({
        undoable_by_reader: false,
        undo_command_id: 'cmd-1',
        allowed_actions: ['revised', 'entered_in_error'],
      }),
      [{ id: 'enter_in_error', label: 'Entered in error', kind: 'enter_in_error' }],
    );
    assert.deepEqual(
      entryContextRows({
        undoable_by_reader: true,
        undo_command_id: 'cmd-1',
        allowed_actions: ['entered_in_error'],
      }).map((row) => row.id),
      ['undo', 'enter_in_error'],
    );
    assert.deepEqual(
      entryContextRows({
        undoable_by_reader: false,
        undo_command_id: null,
        allowed_actions: ['revised'],
      }),
      [],
    );
  });

  it('offers a tooth row only when that quick-line entry is allowed', () => {
    assert.deepEqual(toothContextRows('28', ['chart.record'], (line) => line === '28 missing'), [
      { id: 'record.missing', label: 'Missing', kind: 'line', line: '28 missing' },
      { id: 'record.missing_reason', label: 'Missing reason', kind: 'menu', route: 'record.missing_reason' },
      { id: 'record.condition', label: 'Condition', kind: 'menu', route: 'record.condition' },
      { id: 'record.existing', label: 'Existing', kind: 'menu', route: 'record.existing' },
      { id: 'record.plan', label: 'Plan', kind: 'menu', route: 'record.plan' },
    ]);
    const rows = toothContextRows('28', ['chart.record'], (line) => parse(line, ctx()).ok);
    assert.deepEqual(
      rows.find((row) => row.id === 'record.missing'),
      { id: 'record.missing', label: 'Missing', kind: 'line', line: '28 missing' },
    );
    assert.equal(
      rows.some((row) => row.id === 'caries'),
      false,
    );
  });

  it('dims every tooth row and names chart.record when the user lacks it', () => {
    const shut = toothContextRows('28', [], () => true);
    assert.deepEqual(
      shut.map((row) => ({ id: row.id, dimmed: row.dimmed, permission: row.permission })),
      [
        { id: 'record.missing', dimmed: true, permission: 'chart.record' },
        { id: 'record.missing_reason', dimmed: true, permission: 'chart.record' },
        { id: 'record.condition', dimmed: true, permission: 'chart.record' },
        { id: 'record.existing', dimmed: true, permission: 'chart.record' },
        { id: 'record.plan', dimmed: true, permission: 'chart.record' },
      ],
    );
    const open = toothContextRows('28', ['chart.record'], () => true);
    assert.ok(open.every((row) => row.dimmed !== true && row.permission === undefined));
  });
});

describe('perio context rows', () => {
  const own = { undoable_by_reader: true, undo_command_id: 'cmd-own' };
  const other = { undoable_by_reader: false, undo_command_id: null };
  const ctx = { permissions: ['chart.correct_own', 'chart.view'], screen: 'perio', hasPerioExam: true };

  it('offers one undo for the distinct commands behind the selected readings only when every reading is undoable', () => {
    assert.deepEqual(perioUndoCommands([own, { ...own }, { undoable_by_reader: true, undo_command_id: 'cmd-two' }]), [
      'cmd-own',
      'cmd-two',
    ]);
    assert.equal(perioUndoCommands([own, other]), null);
    assert.equal(perioUndoCommands([]), null);
  });

  it('lists undo, then revise and exam-in-error as menu rows, dimming the two menu rows on a missing permission', () => {
    assert.deepEqual(
      perioContextRows([own], ctx).map((row) => [row.id, row.kind, row.dimmed, row.disabled]),
      [
        ['undo', 'perio_undo', undefined, undefined],
        ['record.revise', 'menu', undefined, undefined],
        ['record.exam_error', 'menu', undefined, undefined],
      ],
    );
    const dimmed = perioContextRows([other], { ...ctx, permissions: ['chart.view'] });
    assert.deepEqual(
      dimmed.map((row) => [row.id, row.dimmed, row.permission]),
      [
        ['record.revise', true, 'chart.correct_own'],
        ['record.exam_error', true, 'chart.correct_own'],
      ],
    );
  });

  it('enables Revise and Exam entered in error when a reading is held on a first exam or the New exam view, disables them with their reasons when nothing is held, and leaves a past exam shown enabled', () => {
    const heldNoAnswer = ['retry', 'discard'];
    const signedOut = ['sign_in'];
    const idle: string[] = [];
    const disabled = [
      ['record.revise', 'Revise perio values', true, 'No perio exam to revise.'],
      ['record.exam_error', 'Exam entered in error', true, 'No perio exam to mark.'],
    ];
    const enabled = [
      ['record.revise', 'Revise perio values', undefined, undefined],
      ['record.exam_error', 'Exam entered in error', undefined, undefined],
    ];
    const listed = (context: { hasPerioExam: boolean; perioNewExam: boolean; probeActions: readonly string[] }) =>
      perioContextRows([], { ...ctx, ...context }).map((row) => [row.id, row.label, row.disabled, row.reason]);
    assert.deepEqual(listed({ hasPerioExam: false, perioNewExam: true, probeActions: idle }), disabled);
    assert.deepEqual(listed({ hasPerioExam: false, perioNewExam: true, probeActions: heldNoAnswer }), enabled);
    assert.deepEqual(listed({ hasPerioExam: false, perioNewExam: true, probeActions: signedOut }), enabled);
    assert.deepEqual(listed({ hasPerioExam: true, perioNewExam: true, probeActions: idle }), disabled);
    assert.deepEqual(listed({ hasPerioExam: true, perioNewExam: true, probeActions: heldNoAnswer }), enabled);
    assert.deepEqual(listed({ hasPerioExam: true, perioNewExam: true, probeActions: signedOut }), enabled);
    assert.deepEqual(listed({ hasPerioExam: true, perioNewExam: false, probeActions: idle }), enabled);
    assert.deepEqual(listed({ hasPerioExam: true, perioNewExam: false, probeActions: heldNoAnswer }), enabled);
  });
});
