import assert from 'node:assert/strict';
import { describe, it } from 'node:test';

import { ApiError } from '../api/api.ts';
import type { EobPostedPayload, PostEobRequest } from '../api/types.ts';
import { MenuCancel } from './controller.ts';
import { ClaimsRefused, REASON_REQUIRED, postConfirmingDisplacement } from './claims.ts';

const WARNING =
  'Patient cannot be billed above the contracted allowed amount of $1180.00 for DEMO-CRN. A manager override with a reason is required.';
const REQUEST = {
  office_id: 'office-1',
  method: 'check' as const,
  lines: [
    {
      procedure_id: 'proc-1',
      allowed_cents: 118_000,
      write_off_cents: 0,
      paid_cents: 0,
      patient_cents: 145_000,
      open_cents: 0,
    },
  ],
};
const POSTED: EobPostedPayload = {
  receipt_id: null,
  write_off_cents: 0,
  paid_cents: 0,
  patient_cents: 145_000,
  displaced_cents: 0,
};

function blocked(overridable: boolean): ApiError {
  return new ApiError(409, 'balance_billing_blocked', {
    error: 'balance_billing_blocked',
    message: WARNING,
    code: 'DEMO-CRN',
    contracted_allowed_cents: 118_000,
    attempted_cents: 145_000,
    overridable,
  });
}

function displaced(cents: number): ApiError {
  return new ApiError(409, 'eob_displaces_patient_payments', {
    error: 'eob_displaces_patient_payments',
    message: 'Delta is paying $40.00 that the patient already paid on DEMO-CRN. Move $40.00 of the patient\'s payments to credit?',
    displaced_cents: cents,
  });
}

describe('postConfirmingDisplacement balance-billing guard', () => {
  it('blocks non-overridable balance billing with the warning sentence and posts nothing further', async () => {
    const sent: PostEobRequest[] = [];
    const prompts: string[] = [];
    await assert.rejects(
      () =>
        postConfirmingDisplacement(
          {
            patientName: 'Ada Lovelace',
            menu: {
              select: async (_options, opts) => {
                prompts.push(opts?.prompt ?? '');
                return 'post';
              },
              input: async (prompt) => {
                prompts.push(prompt);
                return 'ignored';
              },
              typed: async () => null,
            },
            post: async (body) => {
              sent.push(body);
              throw blocked(false);
            },
            newKey: () => `k-${sent.length + 1}`,
          },
          REQUEST,
        ),
      (error: unknown) => error instanceof ClaimsRefused && error.message === WARNING,
    );
    assert.equal(sent.length, 1);
    assert.deepEqual(prompts, []);
  });

  it('asks for an override reason, confirms it, reposts with the reason, and handles displacement', async () => {
    const sent: PostEobRequest[] = [];
    const prompts: string[] = [];
    const posted = await postConfirmingDisplacement(
      {
        patientName: 'Ada Lovelace',
        menu: {
          select: async (_options, opts) => {
            prompts.push(opts?.prompt ?? '');
            return 'post';
          },
          input: async (prompt) => {
            prompts.push(prompt);
            return '  Non-covered service under state law  ';
          },
          typed: async () => null,
        },
        post: async (body) => {
          sent.push(body);
          if (sent.length === 1) throw blocked(true);
          if (sent.length === 2) throw displaced(4_000);
          return { ...POSTED, displaced_cents: 4_000 };
        },
        newKey: () => `k-${sent.length + 1}`,
      },
      REQUEST,
    );
    assert.equal(posted.displaced_cents, 4_000);
    assert.deepEqual(prompts, [
      `${WARNING} Override reason`,
      'Bill above the $1180.00 contracted amount for Ada Lovelace? Reason: Non-covered service under state law',
      'Delta is paying $40.00 that the patient already paid on DEMO-CRN. Move $40.00 of the patient\'s payments to credit?',
    ]);
    assert.equal(sent.length, 3);
    assert.equal(sent[0]?.balance_billing_override, undefined);
    assert.equal(sent[1]?.balance_billing_override, 'Non-covered service under state law');
    assert.equal(sent[2]?.balance_billing_override, 'Non-covered service under state law');
    assert.equal(sent[2]?.confirmed_displaced_cents, 4_000);
    assert.notEqual(sent[0]?.idempotency_key, sent[1]?.idempotency_key);
    assert.notEqual(sent[1]?.idempotency_key, sent[2]?.idempotency_key);
  });

  it('refuses a blank override reason and cancels cleanly on Escape without reposting', async () => {
    const blankSent: PostEobRequest[] = [];
    await assert.rejects(
      () =>
        postConfirmingDisplacement(
          {
            patientName: 'Ada Lovelace',
            menu: {
              select: async () => 'post',
              input: async () => '   ',
              typed: async () => null,
            },
            post: async (body) => {
              blankSent.push(body);
              throw blocked(true);
            },
            newKey: () => `k-${blankSent.length + 1}`,
          },
          REQUEST,
        ),
      (error: unknown) => error instanceof ClaimsRefused && error.message === REASON_REQUIRED,
    );
    assert.equal(blankSent.length, 1);

    const cancelledSent: PostEobRequest[] = [];
    await assert.rejects(
      () =>
        postConfirmingDisplacement(
          {
            patientName: 'Ada Lovelace',
            menu: {
              select: async () => {
                throw new MenuCancel();
              },
              input: async () => 'Non-covered service',
              typed: async () => null,
            },
            post: async (body) => {
              cancelledSent.push(body);
              throw blocked(true);
            },
            newKey: () => `k-${cancelledSent.length + 1}`,
          },
          REQUEST,
        ),
      (error: unknown) => error instanceof MenuCancel,
    );
    assert.equal(cancelledSent.length, 1);
  });
});
