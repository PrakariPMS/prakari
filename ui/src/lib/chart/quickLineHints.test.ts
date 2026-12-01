import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { applyQuickLineOption, suggestQuickLineNext } from './quickLineHints.ts';

describe('suggestQuickLineNext', () => {
  it('suggests target starters on an empty chart line with no selection', () => {
    const hints = suggestQuickLineNext({ text: '', caret: 0, perioTab: false, selection: [] });
    assert.equal(hints.heading, 'Start a chart quick line');
    assert.ok(hints.options.some((o) => o.token === '14'));
    assert.ok(hints.options.some((o) => o.token === 'ur'));
    assert.ok(hints.options.some((o) => o.token === 'prophy'));
  });

  it('suggests concepts and states on an empty chart line when teeth are selected', () => {
    const hints = suggestQuickLineNext({ text: '', caret: 0, perioTab: false, selection: [14] });
    assert.equal(hints.heading, 'Next for selected tooth 14');
    assert.ok(hints.options.some((o) => o.token === 'r'));
    assert.ok(hints.options.some((o) => o.token === 'c'));
    assert.ok(hints.options.some((o) => o.token === 'p'));
  });

  it('suggests surfaces and states after a tooth and surface-taking concept', () => {
    const hints = suggestQuickLineNext({ text: '14 r ', caret: 5, perioTab: false, selection: [] });
    assert.ok(hints.options.some((o) => o.token === 'mo'));
    assert.ok(hints.options.some((o) => o.token === 'mod'));
    assert.ok(hints.options.some((o) => o.token === 'p'));
  });

  it('suggests materials after a crown concept and alloy grades after gold', () => {
    const crownHints = suggestQuickLineNext({ text: '14 c ', caret: 5, perioTab: false, selection: [] });
    assert.ok(crownHints.options.some((o) => o.token === 'porcelain'));
    assert.ok(crownHints.options.some((o) => o.token === 'gold'));

    const alloyHints = suggestQuickLineNext({ text: '14 crown gold ', caret: 14, perioTab: false, selection: [] });
    assert.ok(alloyHints.options.some((o) => o.token === 'high-noble'));
    assert.ok(alloyHints.options.some((o) => o.token === 'noble'));
  });

  it('suggests missing reasons after tooth and missing state', () => {
    const hints = suggestQuickLineNext({ text: '32 m ', caret: 5, perioTab: false, selection: [] });
    assert.ok(hints.options.some((o) => o.token === 'extracted'));
    assert.ok(hints.options.some((o) => o.token === 'congenital'));
  });

  it('completes partial prefixes including CDT codes', () => {
    const materialPrefix = suggestQuickLineNext({ text: '14 crown por', caret: 12, perioTab: false, selection: [] });
    assert.equal(materialPrefix.heading, 'Completions for "por"');
    assert.equal(materialPrefix.options[0]?.token, 'porcelain');

    const codePrefix = suggestQuickLineNext({
      text: '14 D27',
      caret: 6,
      perioTab: false,
      selection: [],
      codes: [
        { id: '1', code: 'D2740', label: 'Crown - porcelain/ceramic', treatment_area: 'tooth', surface_count: null, chart_effect: null, first_effective_from: null },
        { id: '2', code: 'D2392', label: 'Resin composite two surfaces', treatment_area: 'surface', surface_count: 2, chart_effect: null, first_effective_from: null },
      ],
    });
    assert.equal(codePrefix.options[0]?.token, 'D2740');
  });

  it('suggests perio depths and modifiers in perio mode', () => {
    const start = suggestQuickLineNext({ text: '', caret: 0, perioTab: true, selection: [14] });
    assert.equal(start.options[0]?.token, '14');
    assert.ok(start.options.some((o) => o.token === 'carry'));

    const afterTooth = suggestQuickLineNext({ text: '14 ', caret: 3, perioTab: true, selection: [] });
    assert.ok(afterTooth.options.some((o) => o.token === '3'));
    assert.ok(afterTooth.options.some((o) => o.token === 'bleeding'));
  });

  it('applies a chosen option replacing a partial prefix or appending cleanly', () => {
    const replaced = applyQuickLineOption('14 crown por', 12, {
      token: 'porcelain',
      label: 'Porcelain / ceramic',
      detail: 'material',
      insert: 'porcelain',
    });
    assert.deepEqual(replaced, { text: '14 crown porcelain ', caret: 19 });

    const appended = applyQuickLineOption('14 ', 3, {
      token: 'mo',
      label: 'Mesial-Occlusal',
      detail: 'surface',
      insert: 'mo',
    });
    assert.deepEqual(appended, { text: '14 mo ', caret: 6 });
  });
});
