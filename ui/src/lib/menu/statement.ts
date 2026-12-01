import type { FamilyStatementPayload, LedgerPayload, LedgerRowKindPayload } from '../api/types.ts';
import { shortDate } from '../time.ts';
import { NO_VALUE, dayGroups, formatCents, isReversedEntry, tenderCell, tenderLabel, type RowView } from './ledger.ts';
import { localDateOf } from './notes.ts';

const KIND_LABEL: Readonly<Record<LedgerRowKindPayload, string>> = {
  charge: 'Charge',
  late_cancel_fee: 'Late cancellation fee',
  fee_waiver: 'Fee waiver',
  payment: 'Payment',
  credit_applied: 'Credit applied',
  unapplied: 'Un-applied',
  refund: 'Refund',
  write_off: 'Write-off',
  insurance_payment: 'Insurance payment',
  insurance_recoupment: 'Insurance recoupment',
  insurance_unposted: 'Insurance payment un-posted',
  reversal: 'Reversal',
};

export type StatementMember = {
  patientId: string;
  name: string;
  balance: string;
  awaitingInsurance: string;
  due: string;
};

export type StatementRow = {
  key: string;
  date: string;
  patient: string;
  kind: string;
  description: string;
  code: string;
  tooth: string;
  tender: string;
  amount: string;
  state: string;
};

export type StatementClaim = { id: string; text: string };

export type StatementDocument = {
  title: string;
  office: string;
  forWhom: string;
  date: string;
  members: StatementMember[];
  rows: StatementRow[];
  due: string;
  estimate: string | null;
  insurance: string | null;
  claims: StatementClaim[];
  writeOff: string | null;
  writeOffEstimate: string | null;
  balance: string;
  credit: string | null;
};

function moneyLine(cents: number, text: string): string | null {
  if (cents <= 0) return null;
  return text;
}

function reversedState(reversed: boolean): string {
  return reversed ? 'reversed' : '';
}

function statementRow(date: string, row: RowView): StatementRow {
  return {
    key: row.key,
    date,
    patient: '',
    kind: row.label,
    description: '',
    code: row.code,
    tooth: row.tooth,
    tender: tenderCell(row.payer, row.tender),
    amount: row.amount,
    state: reversedState(row.reversed),
  };
}

function statementRows(ledger: LedgerPayload): StatementRow[] {
  const rows: StatementRow[] = [];
  for (const group of dayGroups(ledger)) {
    const date = shortDate(group.date);
    for (const row of group.rows) rows.push(statementRow(date, row));
  }
  return rows;
}

function submittedClaims(claims: LedgerPayload['pending_claims'], timeZone: string): StatementClaim[] {
  const lines: StatementClaim[] = [];
  for (const claim of claims) {
    const submitted = claim.submitted_at;
    if (submitted === null) continue;
    lines.push({ id: claim.claim_id, text: `Claim submitted ${shortDate(localDateOf(timeZone, submitted))}` });
  }
  return lines;
}

function claimLines(ledger: LedgerPayload, timeZone: string): StatementClaim[] {
  if (ledger.insurance_pending_cents <= 0) return [];
  return submittedClaims(ledger.pending_claims, timeZone);
}

export function statementDocument(
  ledger: LedgerPayload,
  name: string,
  officeName: string,
  timeZone: string,
  today: string,
): StatementDocument {
  const estimateCents = ledger.insurance_estimate_cents;
  const insuranceCents = ledger.insurance_pending_cents;
  const writeOffEstimateCents = ledger.write_off_estimate_cents;
  const writeOffCents = ledger.write_off_pending_cents;
  const creditCents = ledger.credit_cents;
  return {
    title: 'Statement',
    office: officeName,
    forWhom: `For ${name}`,
    date: `Statement date ${shortDate(today)}`,
    members: [],
    rows: statementRows(ledger),
    due: `Amount due now: ${formatCents(ledger.patient_due_cents)}`,
    estimate: moneyLine(estimateCents, `Insurance estimate: ${formatCents(estimateCents)}. Not yet billed; not due now.`),
    insurance: moneyLine(
      insuranceCents,
      `Awaiting insurance: ${formatCents(insuranceCents)}. This amount is with your insurance and is not due now.`,
    ),
    claims: claimLines(ledger, timeZone),
    writeOff: moneyLine(writeOffCents, `Insurance adjustment pending: ${formatCents(writeOffCents)}. Not due now.`),
    writeOffEstimate: moneyLine(
      writeOffEstimateCents,
      `Insurance adjustment expected: ${formatCents(writeOffEstimateCents)}. Not due now.`,
    ),
    balance: `Account balance: ${formatCents(ledger.balance_cents)}`,
    credit: moneyLine(creditCents, `Credit on account: ${formatCents(creditCents)}`),
  };
}

function familyClaimLines(statement: FamilyStatementPayload, timeZone: string): StatementClaim[] {
  if (statement.total_awaiting_insurance_cents <= 0) return [];
  const lines: StatementClaim[] = [];
  for (const claim of statement.pending_claims) {
    if (claim.submitted_at === null) continue;
    lines.push({
      id: claim.claim_id,
      text: `${claim.patient_name}: Claim submitted ${shortDate(localDateOf(timeZone, claim.submitted_at))} (${formatCents(claim.awaiting_insurance_cents)})`,
    });
  }
  return lines;
}

export function familyStatementDocument(
  statement: FamilyStatementPayload,
  officeName: string,
  timeZone: string,
): StatementDocument {
  const estimateCents = statement.total_insurance_estimate_cents;
  const insuranceCents = statement.total_awaiting_insurance_cents;
  const writeOffEstimateCents = statement.total_write_off_estimate_cents;
  const writeOffCents = statement.total_write_off_pending_cents;
  const creditCents = statement.credit_cents;
  return {
    title: 'Family statement',
    office: officeName,
    forWhom: `For ${statement.guarantor_name}`,
    date: `Statement date ${shortDate(statement.as_of)}`,
    members: statement.members.map((member) => ({
      patientId: member.patient_id,
      name: member.patient_name,
      balance: formatCents(member.balance_cents),
      awaitingInsurance: formatCents(member.awaiting_insurance_cents),
      due: formatCents(member.patient_due_cents),
    })),
    rows: statement.rows.map((row, index) => ({
      key: `${row.kind}:${row.entry_id}:${index}`,
      date: shortDate(row.posted_on),
      patient: row.patient_name,
      kind: KIND_LABEL[row.kind],
      description: row.description,
      code: row.code ?? NO_VALUE,
      tooth: row.tooth ?? NO_VALUE,
      tender: row.tender === null ? NO_VALUE : tenderCell(row.payer, tenderLabel(row.tender)),
      amount: formatCents(row.amount_cents),
      state: reversedState(isReversedEntry(row.entry_state)),
    })),
    due: `Amount due now: ${formatCents(statement.total_patient_due_cents)}`,
    estimate: moneyLine(estimateCents, `Insurance estimate: ${formatCents(estimateCents)}. Not yet billed; not due now.`),
    insurance: moneyLine(
      insuranceCents,
      `Awaiting insurance: ${formatCents(insuranceCents)}. This amount is with your insurance and is not due now.`,
    ),
    claims: familyClaimLines(statement, timeZone),
    writeOff: moneyLine(writeOffCents, `Insurance adjustment pending: ${formatCents(writeOffCents)}. Not due now.`),
    writeOffEstimate: moneyLine(
      writeOffEstimateCents,
      `Insurance adjustment expected: ${formatCents(writeOffEstimateCents)}. Not due now.`,
    ),
    balance: `Account balance: ${formatCents(statement.total_balance_cents)}`,
    credit: moneyLine(creditCents, `Credit on account: ${formatCents(creditCents)}`),
  };
}
