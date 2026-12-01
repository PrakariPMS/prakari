import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { parse, type CodeInfo, type CodeLookup, type QuickLineContext } from './quickLine.ts';

const codes: CodeLookup = {
  forKey(key, shape) {
    const tooth = (id: string, label: string): CodeInfo => ({
      id,
      label,
      treatmentArea: 'tooth',
      surfaceCount: null,
    });
    if (key === 'extraction') return tooth('ph-extraction', 'extraction');
    if (key === 'crown') return tooth('ph-crown', 'crown');
    if (key === 'resin') {
      return {
        id: `ph-resin-${shape.surfaceCount}`,
        label: 'resin',
        treatmentArea: 'surface',
        surfaceCount: shape.surfaceCount,
      };
    }
    return null;
  },
  byNumber() {
    return null;
  },
};

function ctx(): QuickLineContext {
  return {
    selection: [],
    perioTab: false,
    chartId: 'chart-1',
    today: '2026-11-07',
    providerId: 'prov-1',
    officeId: 'office-1',
    codeEdition: 'ph-edition',
    codes,
  };
}

describe('quick line preview', () => {
  it('previews a missing tooth', () => {
    const parsed = parse('m 28', ctx());
    assert.equal(parsed.ok, true);
    if (!parsed.ok) return;
    assert.equal(parsed.preview, 'Missing #28');
  });

  it('previews a planned extraction', () => {
    const parsed = parse('28 x', ctx());
    assert.equal(parsed.ok, true);
    if (!parsed.ok) return;
    assert.equal(parsed.preview, 'Plan extraction #28');
  });

  it('previews a done crown with its material', () => {
    const parsed = parse('d 19 crown pfm', ctx());
    assert.equal(parsed.ok, true);
    if (!parsed.ok) return;
    assert.equal(parsed.preview, 'Done PFM crown #19');
  });
});
