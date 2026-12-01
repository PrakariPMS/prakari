import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { DocumentPayload } from '../api/types.ts';
import { imagesForTeeth } from './toothImages.ts';

function doc(overrides: Partial<DocumentPayload> & { id: string }): DocumentPayload {
  return {
    kind: 'radiograph',
    media_type: 'image/png',
    status: 'active',
    teeth: ['14'],
    procedure_id: null,
    provider_name: 'Dr. Naomi Abernathy',
    acquired_on: '2026-10-01',
    registered_at: '2026-10-01T15:00:00Z',
    ...overrides,
  };
}

describe('imagesForTeeth', () => {
  it('returns empty when no teeth are selected', () => {
    assert.deepEqual(imagesForTeeth([doc({ id: 'd1' })], [], '2026-11-28'), []);
  });

  it('filters to documents matching any selected tooth and excludes entered_in_error', () => {
    const rows = [
      doc({ id: 'd1', teeth: ['14'] }),
      doc({ id: 'd2', teeth: ['15'] }),
      doc({ id: 'd3', teeth: ['19'] }),
      doc({ id: 'd4', teeth: ['14'], status: 'entered_in_error' }),
    ];
    const result = imagesForTeeth(rows, ['14', '15'], '2026-11-28');
    assert.deepEqual(
      result.map((item) => item.id),
      ['d1', 'd2'],
    );
  });

  it('orders images by most recent acquired_on, falling back to registered_at', () => {
    const rows = [
      doc({ id: 'oldest', acquired_on: '2025-05-01', registered_at: '2025-05-01T10:00:00Z' }),
      doc({ id: 'middle-a', acquired_on: '2026-08-15', registered_at: '2026-08-15T09:00:00Z' }),
      doc({ id: 'middle-b', acquired_on: '2026-08-15', registered_at: '2026-08-15T14:00:00Z' }),
      doc({ id: 'newest', acquired_on: '2026-11-20', registered_at: '2026-11-20T11:00:00Z' }),
      doc({ id: 'no-acquired', acquired_on: null, registered_at: '2026-11-25T08:00:00Z' }),
    ];
    const result = imagesForTeeth(rows, ['14'], '2026-11-28');
    assert.deepEqual(
      result.map((item) => item.id),
      ['no-acquired', 'newest', 'middle-b', 'middle-a', 'oldest'],
    );
  });

  it('marks inline image types and radiographs accurately', () => {
    const rows = [
      doc({ id: 'xray', kind: 'radiograph', media_type: 'image/jpeg', acquired_on: '2026-11-02' }),
      doc({ id: 'pdf', kind: 'narrative', media_type: 'application/pdf', acquired_on: '2026-11-01' }),
    ];
    const result = imagesForTeeth(rows, ['14'], '2026-11-28');
    assert.equal(result[0]?.id, 'xray');
    assert.equal(result[0]?.showsInline, true);
    assert.equal(result[0]?.radiograph, true);
    assert.equal(result[1]?.id, 'pdf');
    assert.equal(result[1]?.showsInline, false);
    assert.equal(result[1]?.radiograph, false);
  });
});
