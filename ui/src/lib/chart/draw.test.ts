import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ChartStatePayload, LayerPayload, SurfacesPayload, ToothStatePayload } from '../api/types.ts';
import { chartDrawing } from './draw.ts';

function surfaces(): SurfacesPayload {
  return { mesial: [], occlusal_incisal: [], distal: [], buccal_facial: [], lingual: [] };
}

function tooth(id: string, parent: string | null = null): ToothStatePayload {
  return {
    tooth: id,
    parent,
    presence: { kind: 'erupted' },
    presence_set_by: null,
    layers: [],
    surfaces: surfaces(),
  };
}

function layer(kind: LayerPayload['kind'], legend: LayerPayload['legend'], material: LayerPayload['material'] = null): LayerPayload {
  return {
    kind,
    legend,
    material,
    alloy: material === 'porcelain_fused_to_metal' ? 'high_noble' : null,
    label: null,
    source: { kind: 'finding', id: `${kind}-${legend}` },
    visit: null,
    subject: null,
    referred: false,
  };
}

function chart(teeth: ToothStatePayload[]): ChartStatePayload {
  return {
    as_of: '2026-11-07',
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

describe('chartDrawing', () => {
  it('hides primary teeth until the prop asks for them and still draws a targeted supernumerary', () => {
    const state = chart([tooth('1'), tooth('A'), tooth('51', '1')]);
    const hidden = chartDrawing(state, [], false);
    assert.deepEqual(hidden.teeth.map((item) => item.id), ['1', '51']);
    assert.equal(hidden.teeth.find((item) => item.id === '51')?.place.supernumerary, true);
    const shown = chartDrawing(state, [], true);
    assert.deepEqual(shown.teeth.map((item) => item.id), ['1', 'A', '51']);
    const withSuccessor = chartDrawing(chart([tooth('4'), tooth('A')]), [], true);
    const permanent = withSuccessor.teeth.find((item) => item.id === '4');
    const primary = withSuccessor.teeth.find((item) => item.id === 'A');
    assert.equal(primary?.place.column, permanent?.place.column);
    assert.equal(primary?.place.arch, 'upper');
  });

  it('paints a porcelain-fused-to-metal crown light and an amalgam restoration dark', () => {
    const molar = tooth('14');
    molar.surfaces.occlusal_incisal = [layer('restoration', 'existing', 'amalgam')];
    const crown = tooth('19');
    crown.layers = [layer('crown', 'existing', 'porcelain_fused_to_metal')];
    const drawn = chartDrawing(chart([molar, crown]), [], false);
    const amalgam = drawn.teeth.find((item) => item.id === '14')?.surfaces.find((item) => item.slot === 'O');
    const pfm = drawn.teeth.find((item) => item.id === '19')?.glyphs.find((item) => item.kind === 'crown');
    assert.equal(amalgam?.testId, 'surface-14-O');
    assert.equal(amalgam?.shade, 'dark');
    assert.equal(pfm?.testId, 'glyph-19-crown');
    assert.equal(pfm?.shade, 'light');
    assert.equal(pfm?.dash, 'none');
  });

  it('marks a tooth referred when a planned layer on it is referred and no other tooth', () => {
    const wholeTooth = tooth('32');
    wholeTooth.layers = [{ ...layer('extraction', 'planned'), referred: true }];
    const surfaceWork = tooth('14');
    surfaceWork.surfaces.occlusal_incisal = [{ ...layer('restoration', 'planned'), referred: true }];
    const plain = tooth('30');
    plain.layers = [layer('crown', 'planned')];
    const drawn = chartDrawing(chart([wholeTooth, surfaceWork, plain]), [], false);
    const referred = (id: string) => drawn.teeth.find((item) => item.id === id)?.referred;
    assert.equal(referred('32'), true);
    assert.equal(referred('14'), true);
    assert.equal(referred('30'), false);
  });

  it('marks a region entry referred from its own layer', () => {
    const state = chart([]);
    state.regions = [
      {
        region_kind: 'quadrant',
        region: 'upper_right',
        layers: [{ ...layer('region_work', 'planned'), referred: true }, layer('region_work', 'planned')],
      },
    ];
    state.upper_arch = [layer('region_work', 'planned')];
    const drawn = chartDrawing(state, [], false);
    assert.deepEqual(
      drawn.regions.map((item) => item.referred),
      [false, true, false],
    );
  });

  it('dashes a planned glyph and leaves a completed one solid', () => {
    const planned = tooth('32');
    planned.layers = [layer('extraction', 'planned')];
    const completed = tooth('5');
    completed.layers = [layer('bridge_retainer', 'completed')];
    const drawn = chartDrawing(chart([planned, completed]), [], false);
    assert.equal(drawn.teeth.find((item) => item.id === '32')?.glyphs[0]?.dash, '4 2');
    assert.equal(drawn.teeth.find((item) => item.id === '5')?.glyphs[0]?.dash, 'none');
  });

  it('joins contiguous retainers and pontics of one state into a single bridge bar', () => {
    const five = tooth('5');
    five.layers = [layer('bridge_retainer', 'completed')];
    const six = tooth('6');
    six.layers = [layer('pontic', 'completed')];
    six.presence = { kind: 'pontic' };
    const seven = tooth('7');
    seven.layers = [layer('bridge_retainer', 'completed')];
    const twenty = tooth('20');
    twenty.layers = [layer('bridge_retainer', 'planned', 'porcelain_fused_to_metal')];
    const twentyOne = tooth('21');
    twentyOne.layers = [layer('pontic', 'planned', 'porcelain_fused_to_metal')];
    const twentyTwo = tooth('22');
    twentyTwo.layers = [layer('bridge_retainer', 'planned', 'porcelain_fused_to_metal')];
    const drawn = chartDrawing(chart([five, six, seven, twenty, twentyOne, twentyTwo]), [], false);
    const completed = drawn.bridges.find((item) => item.testId === 'bridge-5-7');
    const planned = drawn.bridges.find((item) => item.testId === 'bridge-20-22');
    assert.equal(completed?.dash, 'none');
    assert.equal(completed?.shade, 'base');
    assert.equal(planned?.dash, '4 2');
    assert.equal(planned?.shade, 'light');
    assert.equal(drawn.teeth.find((item) => item.id === '6')?.hideRoots, true);
  });

  it('draws an existing and a planned crown on one tooth as two glyphs, planned painted last', () => {
    const crowned = tooth('19');
    crowned.layers = [layer('crown', 'planned', 'porcelain_fused_to_metal'), layer('crown', 'existing', 'gold')];
    const drawn = chartDrawing(chart([crowned]), [], false).teeth[0];
    assert.deepEqual(
      drawn?.glyphs.map((item) => [item.testId, item.legend]),
      [
        ['glyph-19-crown', 'existing'],
        ['glyph-19-crown~planned', 'planned'],
      ],
    );
    assert.deepEqual(
      drawn?.tags.map((item) => [item.text, item.legend]),
      [['CR', 'existing']],
    );
  });

  it('tags a planned crown only as planned', () => {
    const crowned = tooth('19');
    crowned.layers = [layer('crown', 'planned')];
    assert.deepEqual(chartDrawing(chart([crowned]), [], false).teeth[0]?.tags, [{ text: 'CR', legend: 'planned' }]);
  });

  it('keeps a root canal visible beside existing and planned crowns', () => {
    const crowned = tooth('19');
    crowned.layers = [layer('crown', 'existing'), layer('crown', 'planned'), layer('root_canal', 'existing')];
    const tags = chartDrawing(chart([crowned]), [], false).teeth[0]?.tags;
    assert.deepEqual(tags, [{ text: 'CR', legend: 'existing' }, { text: 'RCT', legend: 'existing' }]);
    assert.equal(tags?.length, 2);
  });

  it('uses the first non-planned crown legend', () => {
    const crowned = tooth('19');
    crowned.layers = [layer('crown', 'planned'), layer('crown', 'completed')];
    assert.deepEqual(chartDrawing(chart([crowned]), [], false).teeth[0]?.tags, [{ text: 'CR', legend: 'completed' }]);
  });

  it('replaces a planned surface tag legend with the first non-planned legend', () => {
    const sealed = tooth('13');
    sealed.surfaces.mesial = [layer('sealant', 'planned')];
    sealed.surfaces.occlusal_incisal = [layer('sealant', 'completed')];
    sealed.surfaces.distal = [layer('sealant', 'existing')];
    assert.deepEqual(chartDrawing(chart([sealed]), [], false).teeth[0]?.tags, [{ text: 'SEAL', legend: 'completed' }]);
  });

  it('draws two layers with the same legend and kind on one tooth once', () => {
    const crowned = tooth('19');
    crowned.layers = [layer('crown', 'planned', 'porcelain_fused_to_metal'), layer('crown', 'planned', 'gold')];
    const drawn = chartDrawing(chart([crowned]), [], false).teeth[0];
    assert.deepEqual(drawn?.glyphs.map((item) => item.testId), ['glyph-19-crown']);
    assert.deepEqual(drawn?.tags.map((item) => item.text), ['CR']);
  });

  it('draws an existing and a planned bridge on one span as two bars with distinct testids and keys', () => {
    const span = (id: string, kind: LayerPayload['kind']) => {
      const item = tooth(id);
      item.layers = [layer(kind, 'planned'), layer(kind, 'existing')];
      return item;
    };
    const drawn = chartDrawing(
      chart([span('24', 'bridge_retainer'), span('25', 'pontic'), span('26', 'bridge_retainer')]),
      [],
      false,
    );
    assert.deepEqual(
      drawn.bridges.map((item) => [item.testId, item.legend]),
      [
        ['bridge-24-26', 'existing'],
        ['bridge-24-26~planned', 'planned'],
      ],
    );
    for (const item of drawn.teeth) {
      assert.deepEqual(
        item.glyphs.map((glyphItem) => [glyphItem.testId, glyphItem.legend]),
        [
          [`glyph-${item.id}-${item.id === '25' ? 'pontic' : 'bridge_retainer'}`, 'existing'],
          [`glyph-${item.id}-${item.id === '25' ? 'pontic' : 'bridge_retainer'}~planned`, 'planned'],
        ],
      );
    }
  });

  it('gives every glyph and bridge on a stacked chart a unique testid', () => {
    const stacked = (id: string, kind: LayerPayload['kind']) => {
      const item = tooth(id);
      item.layers = [
        layer(kind, 'planned'),
        layer(kind, 'existing'),
        layer(kind, 'planned'),
        layer(kind, 'completed'),
        layer('crown', 'existing'),
        layer('crown', 'planned'),
      ];
      return item;
    };
    const drawn = chartDrawing(
      chart([stacked('24', 'bridge_retainer'), stacked('25', 'pontic'), stacked('26', 'bridge_retainer')]),
      [],
      false,
    );
    const ids = [...drawn.teeth.flatMap((item) => item.glyphs.map((glyphItem) => glyphItem.testId)), ...drawn.bridges.map((item) => item.testId)];
    assert.equal(new Set(ids).size, ids.length);
    assert.equal(drawn.bridges.length, 3);
  });

  it('draws a missing tooth, an implant screw, and an unerupted or impacted pose from presence', () => {
    const missing = tooth('1');
    missing.presence = { kind: 'missing', reason: 'extracted' };
    const implant = tooth('30');
    implant.presence = { kind: 'implant' };
    const unerupted = tooth('16');
    unerupted.presence = { kind: 'unerupted', impacted: false };
    const impacted = tooth('17');
    impacted.presence = { kind: 'unerupted', impacted: true };
    const drawn = chartDrawing(chart([missing, implant, unerupted, impacted]), [], false);
    assert.equal(drawn.teeth.find((item) => item.id === '1')?.glyphs[0]?.testId, 'glyph-1-missing');
    assert.equal(drawn.teeth.find((item) => item.id === '1')?.ghost, true);
    assert.equal(drawn.teeth.find((item) => item.id === '30')?.glyphs[0]?.kind, 'implant');
    assert.equal(drawn.teeth.find((item) => item.id === '30')?.screw, true);
    assert.equal(drawn.teeth.find((item) => item.id === '16')?.pose, 'unerupted');
    assert.equal(drawn.teeth.find((item) => item.id === '17')?.pose, 'impacted');
  });

  it('places an upper quadrant bracket over the teeth and a whole-mouth layer in a chip', () => {
    const state = chart([tooth('3')]);
    state.regions = [
      {
        region_kind: 'quadrant',
        region: 'upper_right',
        layers: [layer('region_work', 'completed')],
      },
      {
        region_kind: 'whole_mouth',
        region: null,
        layers: [layer('region_work', 'completed')],
      },
    ];
    state.upper_arch = [layer('denture_partial', 'existing')];
    const drawn = chartDrawing(state, [], false);
    const quadrant = drawn.regions.find((item) => item.testId === 'region-quadrant-upper_right');
    const mouth = drawn.regions.find((item) => item.testId === 'region-whole-mouth');
    const arch = drawn.regions.find((item) => item.testId === 'region-upper');
    assert.equal(quadrant?.place, 'over');
    assert.equal(quadrant?.fromColumn, 0);
    assert.equal(quadrant?.toColumn, 7);
    assert.equal(mouth?.place, 'chip');
    assert.equal(arch?.place, 'over');
    assert.equal(arch?.lift, 1);
  });

  it('tags whole-tooth glyphs with the prototype abbreviations', () => {
    const missing = tooth('1');
    missing.presence = { kind: 'missing', reason: 'extracted' };
    const canal = tooth('3');
    canal.layers = [layer('root_canal', 'existing')];
    const post = tooth('4');
    post.layers = [layer('post_core', 'existing')];
    const retainer = tooth('5');
    retainer.layers = [layer('bridge_retainer', 'completed')];
    const pontic = tooth('6');
    pontic.presence = { kind: 'pontic' };
    pontic.layers = [layer('pontic', 'completed')];
    const veneer = tooth('8');
    veneer.layers = [layer('veneer', 'existing', 'porcelain_ceramic')];
    const busy = tooth('9');
    busy.layers = [layer('crown', 'completed'), layer('root_canal', 'existing'), layer('post_core', 'existing')];
    const sealed = tooth('13');
    sealed.surfaces.occlusal_incisal = [layer('sealant', 'existing')];
    const fracture = tooth('15');
    fracture.layers = [layer('fracture', 'condition')];
    const unerupted = tooth('16');
    unerupted.presence = { kind: 'unerupted', impacted: false };
    const impacted = tooth('17');
    impacted.presence = { kind: 'unerupted', impacted: true };
    const lesion = tooth('18');
    lesion.layers = [layer('periapical_lesion', 'condition')];
    const crown = tooth('19');
    crown.layers = [layer('crown', 'existing', 'porcelain_fused_to_metal')];
    const doubled = tooth('29');
    doubled.presence = { kind: 'implant' };
    doubled.layers = [layer('implant', 'existing')];
    const implant = tooth('30');
    implant.presence = { kind: 'implant' };
    const extraction = tooth('32');
    extraction.layers = [layer('extraction', 'planned')];
    const drawn = chartDrawing(
      chart([
        missing,
        canal,
        post,
        retainer,
        pontic,
        veneer,
        busy,
        sealed,
        fracture,
        unerupted,
        impacted,
        lesion,
        crown,
        doubled,
        implant,
        extraction,
      ]),
      [],
      false,
    );
    const tags = (id: string) => drawn.teeth.find((item) => item.id === id)?.tags.map((item) => item.text);
    assert.deepEqual(tags('1'), []);
    assert.equal(drawn.teeth.find((item) => item.id === '1')?.ghost, true);
    assert.deepEqual(tags('3'), ['RCT']);
    assert.deepEqual(tags('4'), ['P&C']);
    assert.deepEqual(tags('5'), ['RET']);
    assert.deepEqual(tags('6'), ['PON']);
    assert.deepEqual(tags('8'), ['VN']);
    assert.deepEqual(tags('9'), ['CR', 'RCT', 'P&C']);
    assert.equal(drawn.teeth.find((item) => item.id === '9')?.tags.length, 3);
    assert.deepEqual(tags('13'), ['SEAL']);
    assert.equal(drawn.teeth.find((item) => item.id === '13')?.tags[0]?.legend, 'existing');
    assert.deepEqual(tags('15'), ['FX']);
    assert.deepEqual(tags('16'), ['UNE']);
    assert.deepEqual(tags('17'), ['IMPA']);
    assert.deepEqual(tags('18'), ['PA']);
    assert.deepEqual(tags('19'), ['CR']);
    assert.deepEqual(tags('29'), ['IMP']);
    assert.deepEqual(tags('30'), ['IMP']);
    assert.deepEqual(tags('32'), ['EXT']);
    assert.equal(drawn.teeth.find((item) => item.id === '32')?.tags[0]?.legend, 'planned');
  });
});

describe('region labels', () => {
  it('reads the procedure description and the finding name, keeping the codes as secondary text', () => {
    const procedure: LayerPayload = {
      ...layer('region_work', 'completed'),
      subject: { kind: 'procedure_code', code: 'D4341', description: 'Scaling and root planing' },
    };
    const denture: LayerPayload = {
      ...layer('denture_partial', 'existing'),
    };
    const state: ChartStatePayload = {
      ...chart([]),
      upper_arch: [denture],
      regions: [{ region_kind: 'quadrant', region: 'upper_right', layers: [procedure] }],
    };
    const regions = chartDrawing(state, [], false).regions;
    assert.deepEqual(
      regions.map((region) => [region.label, region.code]),
      [
        ['Partial denture', 'existing_denture_partial'],
        ['Scaling and root planing', 'D4341'],
      ],
    );
  });
});
