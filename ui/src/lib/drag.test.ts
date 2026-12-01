import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  EDGE_BAND_PX,
  EDGE_MAX_SPEED_PX,
  dropTarget,
  edgeScrollStep,
  localAt,
  moveRequest,
  sameTarget,
  scrollRoom,
  type GridGeometry,
} from './drag.ts';
import type { VisitPlacement } from './menu/booking.ts';

const geometry: GridGeometry = {
  width: 600,
  columns: 3,
  range: { from: 420, to: 1080 },
  pixelsPerMinute: 2,
};

const pointer = (x: number, y: number, grabMinutes = 0) => ({ x, y, grabMinutes });

describe('dropTarget', () => {
  it('maps the top edge to the first minute of the grid', () => {
    assert.deepEqual(dropTarget(geometry, pointer(10, 0), 30), { column: 0, from: 420 });
  });

  it('snaps down below the half slot and up above it', () => {
    assert.equal(dropTarget(geometry, pointer(10, 128), 30).from, 480);
    assert.equal(dropTarget(geometry, pointer(10, 132), 30).from, 490);
  });

  it('rounds exactly half a slot up', () => {
    assert.equal(dropTarget(geometry, pointer(10, 130), 30).from, 490);
  });

  it('scales with pixels per minute', () => {
    const compact = { ...geometry, pixelsPerMinute: 1.4 };
    assert.equal(dropTarget(compact, pointer(10, 1.4 * 60), 30).from, 480);
  });

  it('keeps the card under the grab point by subtracting the grab offset', () => {
    assert.equal(dropTarget(geometry, pointer(10, 200, 20), 30).from, 500);
  });

  it('picks the column from the horizontal position', () => {
    assert.equal(dropTarget(geometry, pointer(199, 100), 30).column, 0);
    assert.equal(dropTarget(geometry, pointer(200, 100), 30).column, 1);
    assert.equal(dropTarget(geometry, pointer(599, 100), 30).column, 2);
  });

  it('clamps columns when the pointer leaves the grid sideways', () => {
    assert.equal(dropTarget(geometry, pointer(-40, 100), 30).column, 0);
    assert.equal(dropTarget(geometry, pointer(900, 100), 30).column, 2);
  });

  it('clamps above the grid to its first minute', () => {
    assert.equal(dropTarget(geometry, pointer(10, -500), 30).from, 420);
  });

  it('clamps below the grid so the visit still ends inside it on a slot', () => {
    assert.equal(dropTarget(geometry, pointer(10, 5000), 45).from, 1030);
    assert.equal(dropTarget(geometry, pointer(10, 5000), 60).from, 1020);
  });

  it('lets a visit that crosses midnight start on the grid last slot whatever its length', () => {
    assert.equal(dropTarget(geometry, pointer(10, 5000), 45, true).from, 1070);
    assert.equal(dropTarget(geometry, pointer(10, 5000), 600, true).from, 1070);
  });

  it('keeps a visit that crosses midnight on a start it already has near the grid end', () => {
    assert.equal(dropTarget(geometry, pointer(10, (1060 - 420) * 2), 90, true).from, 1060);
  });

  it('still clamps a visit that does not cross midnight so it ends inside the grid', () => {
    assert.equal(dropTarget(geometry, pointer(10, 5000), 45, false).from, 1030);
  });

  it('keeps the visit at the grid start when it is longer than the grid', () => {
    assert.equal(dropTarget(geometry, pointer(10, 300), 2000).from, 420);
  });

  it('handles a single column', () => {
    const one = { ...geometry, columns: 1 };
    assert.equal(dropTarget(one, pointer(599, 100), 30).column, 0);
  });
});

describe('sameTarget', () => {
  it('compares column and start', () => {
    assert.equal(sameTarget({ column: 1, from: 500 }, { column: 1, from: 500 }), true);
    assert.equal(sameTarget({ column: 1, from: 500 }, { column: 2, from: 500 }), false);
    assert.equal(sameTarget({ column: 1, from: 500 }, { column: 1, from: 510 }), false);
  });
});

describe('localAt', () => {
  it('writes the date and zero-padded clock', () => {
    assert.equal(localAt('2027-01-04', 8 * 60 + 5), '2027-01-04T08:05:00');
    assert.equal(localAt('2027-01-04', 15 * 60 + 40), '2027-01-04T15:40:00');
  });
});

describe('moveRequest', () => {
  const visit: VisitPlacement = {
    appointmentId: 'a',
    patientId: 'p',
    patientName: 'Pat',
    appointmentTypeId: 't',
    minutes: 60,
    providerId: 'h',
    examDentist: 'none',
  };

  it('sends no exam dentist when the visit has none', () => {
    assert.deepEqual(moveRequest(visit, '2027-01-04T10:00:00', 'chair'), {
      starts_local: '2027-01-04T10:00:00',
      minutes: 60,
      operatory_id: 'chair',
      provider_id: 'h',
      exam_dentist_id: null,
    });
  });

  it('carries the dropped time, the visit length, the chair and the provider', () => {
    const request = moveRequest({ ...visit, minutes: 50 }, '2027-01-04T13:10:00', 'chair-2');
    assert.equal(request.starts_local, '2027-01-04T13:10:00');
    assert.equal(request.minutes, 50);
    assert.equal(request.operatory_id, 'chair-2');
    assert.equal(request.provider_id, 'h');
  });

  it('keeps the exam dentist', () => {
    const request = moveRequest({ ...visit, examDentist: 'd' }, '2027-01-04T10:00:00', 'chair');
    assert.equal(request.exam_dentist_id, 'd');
  });
});

describe('edgeScrollStep', () => {
  it('names a 48px band and a 12px frame cap', () => {
    assert.equal(EDGE_BAND_PX, 48);
    assert.equal(EDGE_MAX_SPEED_PX, 12);
  });

  it('is zero outside either band', () => {
    assert.equal(edgeScrollStep(200, 0, 400), 0);
    assert.equal(edgeScrollStep(48, 0, 400), 0);
    assert.equal(edgeScrollStep(352, 0, 400), 0);
    assert.equal(edgeScrollStep(300, 100, 500), 0);
  });

  it('reaches the cap, negative, on the low edge and stays there past it', () => {
    assert.equal(edgeScrollStep(0, 0, 400), -12);
    assert.equal(edgeScrollStep(-48, 0, 400), -12);
    assert.equal(edgeScrollStep(100, 100, 500), -12);
  });

  it('reaches the cap, positive, on the high edge and stays there past it', () => {
    assert.equal(edgeScrollStep(400, 0, 400), 12);
    assert.equal(edgeScrollStep(448, 0, 400), 12);
    assert.equal(edgeScrollStep(500, 100, 500), 12);
  });

  it('rises linearly from zero at the inner edge to the cap at the outer edge', () => {
    assert.equal(edgeScrollStep(24, 0, 400), -6);
    assert.equal(edgeScrollStep(12, 0, 400), -9);
    assert.equal(edgeScrollStep(47, 0, 400), -0.25);
    assert.equal(edgeScrollStep(376, 0, 400), 6);
    assert.equal(edgeScrollStep(388, 0, 400), 9);
    assert.equal(edgeScrollStep(353, 0, 400), 0.25);
    assert.equal(edgeScrollStep(124, 100, 500), -6);
    assert.equal(edgeScrollStep(476, 100, 500), 6);
  });

  it('pulls toward the nearer edge when the bands overlap, and cancels when they match', () => {
    assert.equal(edgeScrollStep(20, 0, 40), 0);
    assert.equal(edgeScrollStep(0, 0, 40), -12);
    assert.equal(edgeScrollStep(40, 0, 40), 12);
    assert.equal(edgeScrollStep(10, 0, 40), -9.5);
  });
});

describe('scrollRoom', () => {
  it('returns a step that stays inside the range unchanged', () => {
    assert.equal(scrollRoom(12, 100, 400), 12);
    assert.equal(scrollRoom(-8, 100, 400), -8);
    assert.equal(scrollRoom(0, 0, 400), 0);
  });

  it('returns zero for a positive step when there is no room below', () => {
    assert.equal(scrollRoom(12, 400, 400), 0);
    assert.equal(scrollRoom(1, 250, 250), 0);
  });

  it('returns zero for a negative step at the start of the range', () => {
    assert.equal(scrollRoom(-12, 0, 400), 0);
    assert.equal(scrollRoom(-1, 0, 0), 0);
  });

  it('shortens a positive step that would pass the end', () => {
    assert.equal(scrollRoom(12, 395, 400), 5);
    assert.equal(scrollRoom(12, 399.5, 400), 0.5);
  });

  it('shortens a negative step that would pass the start', () => {
    assert.equal(scrollRoom(-12, 5, 400), -5);
    assert.equal(scrollRoom(-3, 0.25, 400), -0.25);
  });
});
