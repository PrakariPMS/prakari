import type {
  CommunicationPreferencePayload,
  CoveragePayload,
  MarketingConsentPayload,
  FormTypePayload,
  IncomingReferralPayload,
  OutreachStopPayload,
  PatientFormsPayload,
  PatientReferralPayload,
  RecallPlanPayload,
  RegistrationPayload,
  ResponsiblePartyPayload,
  VerificationOutcomePayload,
  VerificationPayload,
  VerificationSourcePayload,
} from '../api/types.ts';
import { languageName } from '../chart/banner.ts';
import { recallIntervalWords, recallKindLabel } from '../recall.ts';
import { deliveryRuleLabel } from './communication.ts';
import { localDateOf } from './notes.ts';
import { FORM_TYPE_LABEL, HIPAA_REFUSAL_REASON_LABEL } from './forms.ts';
import { formatCents } from './ledger.ts';
import { REASON_LABEL } from './outreach.ts';
import { phoneLabel } from './register.ts';

export const GUARDIAN_LABEL = 'Guardian — signs consent, gets reminders';
export const SELF_LABEL = 'Self';
export const RESPONSIBLE_LABEL = 'Responsible party';
export const NOT_SET = '—';
export const NOT_VERIFIED = 'Not verified';

const OUTCOME_LABEL: Readonly<Record<VerificationOutcomePayload, string>> = {
  benefits_confirmed: 'Benefits confirmed',
  benefits_not_confirmed: 'Benefits not confirmed',
  terminated: 'Terminated',
};

const SOURCE_LABEL: Readonly<Record<VerificationSourcePayload, string>> = {
  phone: 'Phone',
  portal: 'Portal',
};

export function responsibleRole(party: ResponsiblePartyPayload): string {
  if (party.is_guardian) return GUARDIAN_LABEL;
  if (party.is_self) return SELF_LABEL;
  return RESPONSIBLE_LABEL;
}

export function contactLabel(mobile: string | null): string {
  return mobile === null ? NOT_SET : phoneLabel(mobile);
}

export function valueOrDash(value: string | null): string {
  return value === null || value === '' ? NOT_SET : value;
}

function titleCase(word: string): string {
  return word.charAt(0).toUpperCase() + word.slice(1);
}

export type CoverageStatusLabel = 'Active' | 'Upcoming' | 'Ended';

export type CoverageRow = {
  id: string;
  plan: string;
  order: string;
  subscriber: string;
  relationship: string;
  member: string;
  group: string;
  from: string;
  to: string;
  status: CoverageStatusLabel;
  hasCard: boolean;
  verified: string;
};

export type VerificationHistoryRow = {
  id: string;
  coverageId: string;
  plan: string;
  outcome: string;
  verifiedOn: string;
  terminatedOn: string;
  source: string;
  reference: string;
};

export function verificationStatus(verifications: readonly VerificationPayload[]): string {
  if (verifications.length === 0) return NOT_VERIFIED;
  const latest = verifications[0];
  if (latest.outcome === 'benefits_confirmed') return `Verified ${latest.verified_on}`;
  if (latest.outcome === 'benefits_not_confirmed') return `Benefits not confirmed (${latest.verified_on})`;
  return `Terminated ${latest.terminated_on ?? latest.verified_on}`;
}

function coveragePlanText(row: CoveragePayload): string {
  const parts = [row.carrier_name, row.plan_name];
  if (row.plan_kind === 'dhmo') {
    if (!row.plan_name.toUpperCase().includes('DHMO')) parts.push('DHMO');
    if (row.monthly_capitation_cents !== null) {
      parts.push(`capitation ${formatCents(row.monthly_capitation_cents)}/mo`);
    }
  }
  return parts.join(' · ');
}

export function coverageStatus(
  row: Pick<CoveragePayload, 'effective_from' | 'effective_to'>,
  today: string,
): CoverageStatusLabel {
  if (row.effective_to !== null && today >= row.effective_to) return 'Ended';
  if (row.effective_from > today) return 'Upcoming';
  return 'Active';
}

export function coverageRows(
  coverage: readonly CoveragePayload[],
  name: (full: string) => string,
  today: string,
): CoverageRow[] {
  return coverage.map((row) => ({
    id: row.coverage_id,
    plan: coveragePlanText(row),
    order: titleCase(row.ordinal),
    subscriber: name(row.subscriber_name),
    relationship: titleCase(row.subscriber_relationship),
    member: valueOrDash(row.member_id),
    group: valueOrDash(row.group_number),
    from: row.effective_from,
    to: valueOrDash(row.effective_to),
    status: coverageStatus(row, today),
    hasCard: row.card_documents.length > 0,
    verified: verificationStatus(row.verifications),
  }));
}

export function verificationHistoryRows(coverage: readonly CoveragePayload[]): VerificationHistoryRow[] {
  const entries = coverage.flatMap((entry) => {
    const plan = entry.carrier_name + ' · ' + entry.plan_name;
    return entry.verifications.map((verification) => ({
      recordedAt: verification.recorded_at,
      row: {
        id: verification.verification_id,
        coverageId: entry.coverage_id,
        plan,
        outcome: OUTCOME_LABEL[verification.outcome],
        verifiedOn: verification.verified_on,
        terminatedOn: valueOrDash(verification.terminated_on),
        source: SOURCE_LABEL[verification.source],
        reference: valueOrDash(verification.reference),
      },
    }));
  });
  entries.sort((left, right) => right.recordedAt.localeCompare(left.recordedAt));
  return entries.map((entry) => entry.row);
}

export type PersonRows = {
  goesBy: string;
  sex: string;
  language: string;
  provider: string;
  recall: string;
  referral: string;
  outreach: string;
  communication: string;
  marketing: string;
};

function recallPlanLabel(plan: RecallPlanPayload): string {
  const parts = [recallKindLabel(plan.kind), recallIntervalWords(plan.interval_months)];
  if (plan.from !== null) parts.push(`from ${plan.from}`);
  return parts.join(' \u00B7 ');
}

export function referralLabel(referral: PatientReferralPayload | null): string {
  if (referral === null) return NOT_SET;
  return referral.note === null ? referral.source : `${referral.source} \u00B7 also: ${referral.note}`;
}

export function outreachLabel(stop: OutreachStopPayload | null): string {
  if (stop === null) return NOT_SET;
  return ['Stopped', REASON_LABEL[stop.reason], stop.stopped_on].join(' \u00B7 ');
}

export function communicationPreferenceLabel(pref: CommunicationPreferencePayload | null): string {
  if (pref === null) return NOT_SET;
  return `${deliveryRuleLabel(pref.preferred_channel, pref.allow_voicemail)} (captured ${pref.captured_on})`;
}

export function marketingConsentLabel(consent: MarketingConsentPayload | null, timeZone: string): string {
  if (consent === null) return 'Allowed';
  const day = localDateOf(timeZone, consent.occurred_at);
  return consent.opted_out ? `Opted out (${day})` : `Allowed (${day})`;
}

export function personRows(
  card: Pick<
    RegistrationPayload,
    | 'preferred_name'
    | 'sex'
    | 'language'
    | 'interpreter_needed'
    | 'provider_of_record'
    | 'recall_plan'
    | 'referral'
    | 'outreach_stop'
    | 'communication_preference'
    | 'marketing_consent'
  >,
  timeZone: string,
): PersonRows {
  const language = card.language === null ? NOT_SET : languageName(card.language);
  return {
    goesBy: valueOrDash(card.preferred_name),
    sex: card.sex === null ? NOT_SET : titleCase(card.sex),
    language: card.language !== null && card.interpreter_needed ? `${language} \u00B7 interpreter needed` : language,
    provider: valueOrDash(card.provider_of_record?.name ?? null),
    recall: recallPlanLabel(card.recall_plan),
    referral: referralLabel(card.referral),
    outreach: outreachLabel(card.outreach_stop),
    communication: communicationPreferenceLabel(card.communication_preference),
    marketing: marketingConsentLabel(card.marketing_consent, timeZone),
  };
}

export type PatientFormRow = {
  formType: FormTypePayload;
  label: string;
  statusText: string;
  missing: boolean;
};

export function formRows(
  forms: PatientFormsPayload,
  name: (full: string) => string,
): PatientFormRow[] {
  return forms.forms.map((entry) => {
    const label = FORM_TYPE_LABEL[entry.form_type];
    if (entry.status === 'on_file') {
      return {
        formType: entry.form_type,
        label,
        statusText: `On file since ${entry.signed_on}, signed by ${name(entry.signer_name)}`,
        missing: false,
      };
    }
    if (entry.status === 'declined') {
      const reason = HIPAA_REFUSAL_REASON_LABEL[entry.refusal_reason];
      const detail =
        entry.refusal_note === null ? reason : `${reason} \u00B7 ${entry.refusal_note}`;
      return {
        formType: entry.form_type,
        label,
        statusText: `Declined on ${entry.signed_on} \u00B7 ${detail}`,
        missing: false,
      };
    }
    return {
      formType: entry.form_type,
      label,
      statusText: 'Missing',
      missing: true,
    };
  });
}

export type IncomingReferralRow = {
  id: string;
  provider: string;
  reason: string;
  receivedOn: string;
  consultStatus: string;
};

export function incomingReferralRows(rows: readonly IncomingReferralPayload[]): IncomingReferralRow[] {
  return rows.map((row) => {
    const providerParts = [row.referring_provider_name, row.referring_provider_specialty];
    if (row.referring_provider_practice_name !== null) providerParts.push(row.referring_provider_practice_name);
    const consultStatus =
      row.consult_report_sent_on !== null
        ? row.consult_report_summary !== null
          ? `Consult report sent ${row.consult_report_sent_on} \u00B7 ${row.consult_report_summary}`
          : `Consult report sent ${row.consult_report_sent_on}`
        : 'Consult report pending';
    return {
      id: row.id,
      provider: providerParts.join(' \u00B7 '),
      reason: valueOrDash(row.reason),
      receivedOn: row.received_on,
      consultStatus,
    };
  });
}
