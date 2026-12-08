import type {
  ClaimEventPayload,
  DenyClaimRequest,
  EobPostedPayload,
  ImportRemittanceRequest,
  ImportedRemittancesPayload,
  PostEobRequest,
  PredeterminationRecordedPayload,
  RecordPredeterminationRequest,
  RemittanceProposalPayload,
} from '../api/types.ts';
import { shortDate } from '../time.ts';
import { ClaimsRefused, eobPosted, postConfirmingDisplacement } from './claims.ts';
import { MenuCancel } from './controller.ts';
import type { MenuSurface } from './controller.ts';
import { formatCents } from './ledger.ts';
import type { SelectOption } from './model.ts';
import { ask, confirmWith } from './register.ts';

export const PASTE_REQUIRED = 'Paste the remittance text.';
export const PROMPT_PASTE = 'Paste the 835 remittance text';
export const PROMPT_LIST = 'Post from this remittance';
export const NO_PATIENT = 'No patient matches this line of the remittance.';

const POST = 'post';
const SEPARATOR = ' · ';
const PROMPT_CODE = 'Code';
const PROMPT_TEXT = 'Reason as the payer wrote it';
const PROMPT_APPEAL = 'Appeal deadline';
const PROMPT_EXPIRES = 'Expires on';

type Outcome = RemittanceProposalPayload['outcome'];
type OutcomeOf<Kind extends Outcome['kind']> = Extract<Outcome, { kind: Kind }>;

export type RemittanceFlow = {
  menu: Pick<MenuSurface, 'select' | 'input' | 'typed'>;
  today: string;
  read: (body: ImportRemittanceRequest) => Promise<ImportedRemittancesPayload>;
  postEob: (claimId: string, body: PostEobRequest) => Promise<EobPostedPayload>;
  deny: (claimId: string, body: DenyClaimRequest) => Promise<ClaimEventPayload>;
  recordPredetermination: (patientId: string, body: RecordPredeterminationRequest) => Promise<PredeterminationRecordedPayload>;
  posted: (message: string) => void;
};

function summed<Line>(lines: readonly Line[], pick: (line: Line) => number): number {
  return lines.reduce((sum, line) => sum + pick(line), 0);
}

function eobFigures(outcome: OutcomeOf<'eob'>): { paid: string; writeOff: string; patient: string } {
  return {
    paid: formatCents(summed(outcome.lines, (line) => line.paid_cents)),
    writeOff: formatCents(summed(outcome.lines, (line) => line.write_off_cents)),
    patient: formatCents(summed(outcome.lines, (line) => line.patient_cents)),
  };
}

export function eobSentence(outcome: OutcomeOf<'eob'>): string {
  const { paid, writeOff, patient } = eobFigures(outcome);
  return `Post ${outcome.carrier} EOB: paid ${paid}, write-off ${writeOff}, patient ${patient}?`;
}

export function predeterminationSentence(outcome: OutcomeOf<'predetermination'>): string {
  return `Record predetermination ${outcome.number}: approved ${formatCents(outcome.approved_cents)}?`;
}

export function proposalOption(proposal: RemittanceProposalPayload): SelectOption {
  const outcome = proposal.outcome;
  const id = proposal.idempotency_key;
  switch (outcome.kind) {
    case 'eob': {
      const { paid, writeOff, patient } = eobFigures(outcome);
      const figures = [`Paid ${paid}`, `Write-off ${writeOff}`, `Patient ${patient}`];
      return { id, glyph: 'check', label: [proposal.patient_name, `${outcome.carrier} EOB`, ...figures].join(SEPARATOR) };
    }
    case 'denial':
      return { id, glyph: 'check', label: [proposal.patient_name, `${outcome.carrier} denial`, outcome.code].join(SEPARATOR) };
    case 'predetermination':
      return {
        id,
        glyph: 'check',
        label: [proposal.patient_name, `Predetermination ${outcome.number}`, `Approved ${formatCents(outcome.approved_cents)}`].join(SEPARATOR),
      };
    case 'by_hand':
      return { id, glyph: 'lock', label: [proposal.patient_name, 'By hand'].join(SEPARATOR), disabled: outcome.reason };
  }
}

async function requireText(flow: RemittanceFlow, prompt: string, initial: string): Promise<string> {
  const text = (await flow.menu.input(prompt, { initial })).trim();
  if (text === '') throw new ClaimsRefused(`${prompt} is required.`);
  return text;
}

async function postEobProposal(flow: RemittanceFlow, proposal: RemittanceProposalPayload, outcome: OutcomeOf<'eob'>): Promise<string> {
  const sentence = eobSentence(outcome);
  await confirmWith(flow, { id: POST, label: 'Post EOB', glyph: 'check' }, sentence);
  const posted = await postConfirmingDisplacement(
    {
      menu: flow.menu,
      patientName: proposal.patient_name,
      post: (body) => flow.postEob(outcome.claim_id, body),
      newKey: () => proposal.idempotency_key,
    },
    { office_id: outcome.office_id, method: outcome.method, lines: outcome.lines.map((line) => ({
      procedure_id: line.procedure_id,
      allowed_cents: line.allowed_cents,
      write_off_cents: line.write_off_cents,
      paid_cents: line.paid_cents,
      patient_cents: line.patient_cents,
      open_cents: line.open_cents,
      reason_codes: line.reason_codes,
    })) },
  );
  return eobPosted(posted, proposal.patient_name);
}

async function postDenialProposal(flow: RemittanceFlow, proposal: RemittanceProposalPayload, outcome: OutcomeOf<'denial'>): Promise<string> {
  const code = await requireText(flow, PROMPT_CODE, outcome.code);
  const text = await requireText(flow, PROMPT_TEXT, outcome.text);
  const appealDueOn = await flow.menu.typed(PROMPT_APPEAL, { kind: 'date', today: flow.today });
  const sentence = `Payer denied${SEPARATOR}${code}${SEPARATOR}${text}${SEPARATOR}appeal by ${shortDate(appealDueOn)}`;
  await confirmWith(flow, { id: POST, label: 'Deny claim', glyph: 'check' }, sentence);
  await flow.deny(outcome.claim_id, { idempotency_key: proposal.idempotency_key, code, text, appeal_due_on: appealDueOn });
  return `Claim denied for ${proposal.patient_name}.`;
}

async function postPredeterminationProposal(
  flow: RemittanceFlow,
  proposal: RemittanceProposalPayload,
  outcome: OutcomeOf<'predetermination'>,
  patientId: string,
): Promise<string> {
  const expiresOn = await flow.menu.typed(PROMPT_EXPIRES, { kind: 'date', today: flow.today });
  const sentence = predeterminationSentence(outcome);
  await confirmWith(flow, { id: POST, label: 'Record predetermination', glyph: 'check' }, sentence);
  await flow.recordPredetermination(patientId, {
    idempotency_key: proposal.idempotency_key,
    coverage_id: outcome.coverage_id,
    plan_item_ids: outcome.plan_item_ids,
    number: outcome.number,
    approved_cents: outcome.approved_cents,
    expires_on: expiresOn,
    request_id: outcome.request_id,
  });
  return `Recorded predetermination ${outcome.number} for ${proposal.patient_name}.`;
}

async function postProposal(flow: RemittanceFlow, proposal: RemittanceProposalPayload): Promise<string> {
  const outcome = proposal.outcome;
  switch (outcome.kind) {
    case 'eob':
      return postEobProposal(flow, proposal, outcome);
    case 'denial':
      return postDenialProposal(flow, proposal, outcome);
    case 'predetermination':
      if (proposal.patient_id === null) throw new ClaimsRefused(NO_PATIENT);
      return postPredeterminationProposal(flow, proposal, outcome, proposal.patient_id);
    case 'by_hand':
      throw new MenuCancel();
  }
}

export async function runImportRemittance(flow: RemittanceFlow): Promise<void> {
  await Promise.resolve();
  const text = (await flow.menu.input(PROMPT_PASTE, { paste: true })).trim();
  if (text === '') throw new ClaimsRefused(PASTE_REQUIRED);
  const imported = await flow.read({ text });
  const proposals = imported.remittances.flatMap((remittance) => remittance.proposals);
  while (proposals.length > 0) {
    const picked = await ask(flow, proposals.map(proposalOption), PROMPT_LIST);
    const proposal = proposals.find((entry) => entry.idempotency_key === picked);
    if (proposal === undefined) throw new MenuCancel();
    flow.posted(await postProposal(flow, proposal));
    proposals.splice(proposals.indexOf(proposal), 1);
  }
}
