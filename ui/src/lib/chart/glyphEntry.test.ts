import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ChartStatePayload, LayerPayload, SurfacesPayload, ToothStatePayload } from '../api/types.ts';
import {
  entryIdsForGlyph,
  orderToothHistory,
  selectionForGlyph,
  selectionForTooth,
  type HistoryEntry,
} from './glyphEntry.ts';

function surfaces(): SurfacesPayload {
  return { mesial: [], occlusal_incisal: [], distal: [], buccal_facial: [], lingual: [] };
}

function tooth(id: string): ToothStatePayload {
  return {
    tooth: id,
    parent: null,
    presence: { kind: 'erupted' },
    presence_set_by: null,
    layers: [],
    surfaces: surfaces(),
  };
}

function layer(
  kind: LayerPayload['kind'],
  source: LayerPayload['source'],
  material: LayerPayload['material'] = null,
): LayerPayload {
  return {
    kind,
    legend: source.kind === 'plan_item' ? 'planned' : 'existing',
    material,
    alloy: null,
    label: null,
    source,
    visit: null,
    subject: null,
    referred: false,
  };
}

function chart(teeth: ToothStatePayload[]): ChartStatePayload {
  return {
    as_of: '2026-11-08',
    teeth,
    upper_arch: [],
    lower_arch: [],
    regions: [],
    unplaced: [],
    show_primary_teeth: false,
    birth_date: null,
    history_dates: [],
  };
}

function entry(over: Partial<HistoryEntry> & Pick<HistoryEntry, 'id'>): HistoryEntry {
  return {
    stream: 'finding',
    tooth: '14',
    surfaces: null,
    date: '2026-11-08',
    kind: 'existing_restoration',
    status: 'recorded',
    provider: null,
    position: 0,
    ...over,
  };
}

describe('entryIdsForGlyph', () => {
  it('maps a crown glyph to the finding that drew it', () => {
    const crown = tooth('19');
    crown.layers = [layer('crown', { kind: 'finding', id: 'crown-19' })];
    const other = tooth('3');
    other.layers = [layer('crown', { kind: 'finding', id: 'crown-3' })];
    const entries = [entry({ id: 'crown-19', tooth: '19', kind: 'existing_crown' }), entry({ id: 'crown-3', tooth: '3', kind: 'existing_crown' })];
    assert.deepEqual(entryIdsForGlyph(chart([crown, other]), entries, 'glyph-19-crown'), ['crown-19']);
  });

  it('maps both surfaces of one restoration to that entry', () => {
    const molar = tooth('14');
    const source = { kind: 'finding' as const, id: 'amalgam-14' };
    molar.surfaces.mesial = [layer('restoration', source, 'amalgam')];
    molar.surfaces.occlusal_incisal = [layer('restoration', source, 'amalgam')];
    const entries = [entry({ id: 'amalgam-14', surfaces: 'MO' })];
    const state = chart([molar]);
    assert.deepEqual(entryIdsForGlyph(state, entries, 'surface-14-M'), ['amalgam-14']);
    assert.deepEqual(entryIdsForGlyph(state, entries, 'surface-14-O'), ['amalgam-14']);
    assert.deepEqual(selectionForGlyph(state, entries, 'surface-14-M'), { action: 'select', entryId: 'amalgam-14' });
  });

  it('maps a surface with two layers to both entries', () => {
    const molar = tooth('14');
    molar.surfaces.occlusal_incisal = [
      layer('restoration', { kind: 'finding', id: 'older' }, 'amalgam'),
      layer('caries', { kind: 'finding', id: 'newer' }),
    ];
    const entries = [
      entry({ id: 'older', date: '2026-11-01', kind: 'existing_restoration' }),
      entry({ id: 'newer', date: '2026-11-08', kind: 'caries' }),
    ];
    const state = chart([molar]);
    assert.deepEqual(entryIdsForGlyph(state, entries, 'surface-14-O'), ['older', 'newer']);
    assert.deepEqual(selectionForGlyph(state, entries, 'surface-14-O'), {
      action: 'choose',
      tooth: '14',
      entryIds: ['older', 'newer'],
    });
  });

  it('maps a missing glyph through the presence that set it', () => {
    const missing = tooth('28');
    missing.presence = { kind: 'missing', reason: 'extracted' };
    missing.presence_set_by = { kind: 'finding', id: 'missing-28' };
    const entries = [entry({ id: 'missing-28', tooth: '28', kind: 'missing', status: 'recorded' })];
    assert.deepEqual(entryIdsForGlyph(chart([missing]), entries, 'glyph-28-missing'), ['missing-28']);
  });

  it('does not map a plan item glyph to a chart entry', () => {
    const planned = tooth('32');
    planned.layers = [layer('extraction', { kind: 'plan_item', id: 'plan-32' })];
    const entries = [entry({ id: 'plan-32', tooth: '32', stream: 'procedure', kind: 'extraction' })];
    assert.deepEqual(entryIdsForGlyph(chart([planned]), entries, 'glyph-32-extraction'), []);
    assert.deepEqual(selectionForGlyph(chart([planned]), entries, 'glyph-32-extraction'), { action: 'none' });
  });

  it('does not map the planned glyph stacked on an existing crown to the existing entry', () => {
    const crown = tooth('19');
    crown.layers = [
      layer('crown', { kind: 'finding', id: 'crown-19' }),
      layer('crown', { kind: 'plan_item', id: 'plan-19' }),
    ];
    const entries = [entry({ id: 'crown-19', tooth: '19', kind: 'existing_crown' })];
    assert.deepEqual(entryIdsForGlyph(chart([crown]), entries, 'glyph-19-crown'), ['crown-19']);
    assert.deepEqual(entryIdsForGlyph(chart([crown]), entries, 'glyph-19-crown~planned'), []);
  });

  it('ignores an entry whose stream does not match the layer source', () => {
    const crown = tooth('19');
    crown.layers = [layer('crown', { kind: 'finding', id: 'crown-19' })];
    const entries = [entry({ id: 'crown-19', tooth: '19', stream: 'procedure', kind: 'crown' })];
    assert.deepEqual(entryIdsForGlyph(chart([crown]), entries, 'glyph-19-crown'), []);
  });
});

describe('orderToothHistory', () => {
  it('lists the older entry first', () => {
    const newer = entry({ id: 'newer', date: '2026-11-08', kind: 'caries' });
    const older = entry({ id: 'older', date: '2026-10-01', kind: 'existing_restoration' });
    assert.deepEqual(
      orderToothHistory([newer, older], '14').map((item) => item.id),
      ['older', 'newer'],
    );
  });

  it('orders same-day entries by position ahead of kind and load order', () => {
    const finding = entry({ id: 'seen', kind: 'caries', position: 9 });
    const procedure = entry({
      id: 'done',
      stream: 'procedure',
      kind: 'crown',
      status: 'completed',
      provider: 'Dr. Grace',
      position: 2,
    });
    assert.deepEqual(
      orderToothHistory([finding, procedure], '14').map((item) => item.id),
      ['done', 'seen'],
    );
  });

  it('keeps the loaded order when the date and stream match', () => {
    const first = entry({ id: 'first', kind: 'caries' });
    const second = entry({ id: 'second', kind: 'existing_restoration', surfaces: 'MO' });
    assert.deepEqual(
      orderToothHistory([first, second], '14').map((item) => item.id),
      ['first', 'second'],
    );
  });

  it('leaves entries on other teeth out of the list', () => {
    const here = entry({ id: 'here', tooth: '28' });
    const elsewhere = entry({ id: 'elsewhere', tooth: '14' });
    assert.deepEqual(
      orderToothHistory([elsewhere, here], '28').map((item) => item.id),
      ['here'],
    );
  });

  it('asks for the history panel only when the tooth has two entries', () => {
    const first = entry({ id: 'first', tooth: '28', kind: 'caries' });
    const second = entry({ id: 'second', tooth: '28', kind: 'existing_restoration' });
    assert.deepEqual(selectionForTooth([first], '28'), { action: 'none' });
    assert.deepEqual(selectionForTooth([first, second], '28'), {
      action: 'choose',
      entryIds: ['first', 'second'],
    });
  });

  it('keeps a missing provider empty instead of filling one in', () => {
    const rows = orderToothHistory(
      [
        entry({ id: 'first', date: '2026-11-01', provider: null }),
        entry({ id: 'second', tooth: '3', provider: 'Dr. Naomi Abernathy' }),
      ],
      '14',
    );
    assert.deepEqual(
      rows.map((row) => row.provider),
      [null],
    );
    assert.equal(rows[0]?.id, 'first');
  });

  it('keeps the provider stored on the entry', () => {
    const rows = orderToothHistory(
      [entry({ id: 'done', stream: 'procedure', provider: 'Dr. Grace', position: 4 })],
      '14',
    );
    assert.equal(rows[0]?.provider, 'Dr. Grace');
  });
});
