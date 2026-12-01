import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { offersPrimaryTeeth } from './primaryTeeth.ts';

describe('offersPrimaryTeeth', () => {
  it('a patient who turns 13 today is not offered primary teeth', () => {
    assert.equal(offersPrimaryTeeth('2013-11-03', '2026-11-03', false), false);
  });

  it('a patient one day younger than 13 is offered primary teeth', () => {
    assert.equal(offersPrimaryTeeth('2013-11-04', '2026-11-03', false), true);
  });

  it('a nine year old is offered primary teeth', () => {
    assert.equal(offersPrimaryTeeth('2017-11-04', '2026-11-04', false), true);
  });

  it('a patient with no birth date is not offered primary teeth', () => {
    assert.equal(offersPrimaryTeeth(null, '2026-11-03', false), false);
  });

  it('a fourteen-year-old with primary teeth shown is offered the toggle', () => {
    assert.equal(offersPrimaryTeeth('2012-11-03', '2026-11-03', true), true);
  });

  it('a fourteen-year-old with primary teeth hidden is not offered the toggle', () => {
    assert.equal(offersPrimaryTeeth('2012-11-03', '2026-11-03', false), false);
  });

  it('a patient who turns 13 today with primary teeth shown is still offered the toggle', () => {
    assert.equal(offersPrimaryTeeth('2013-11-03', '2026-11-03', true), true);
  });

  it('a patient with no birth date whose primary teeth are shown is offered the toggle', () => {
    assert.equal(offersPrimaryTeeth(null, '2026-11-03', true), true);
  });
});
