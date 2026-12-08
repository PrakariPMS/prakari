import type {
  DocumentKindPayload,
  MissingReasonPayload,
} from './api/types.ts';

const PERMISSION_LABELS: Readonly<Record<string, string>> = {
  'patient.view': 'patient viewing access',
  'patient.edit': 'patient editing access',
  'patient.merge': 'patient merge access',
  'schedule.view': 'schedule access',
  'schedule.book': 'appointment booking access',
  'schedule.flow': 'visit check-in access',
  'schedule.hours_own': 'provider hours access',
  'chart.view_summary': 'chart summary access',
  'chart.view': 'chart access',
  'chart.record': 'clinical charting access',
  'chart.complete': 'procedure completion access',
  'chart.correct_own': 'own chart correction access',
  'chart.correct_any': 'chart correction access',
  'plan.write': 'treatment planning access',
  'note.view': 'clinical notes access',
  'note.write': 'note writing access',
  'note.sign': 'note signing access',
  'money.view_ledger': 'ledger viewing access',
  'money.charge': 'charge posting access',
  'money.receive': 'payment collection access',
  'money.deposit': 'deposit recording access',
  'money.adjust': 'billing adjustment access',
  'money.reverse_own': 'own ledger reversal access',
  'money.reverse_any': 'ledger reversal access',
  'money.close_period': 'period close access',
  'money.refund': 'refund access',
  'claim.view': 'claims viewing access',
  'claim.prepare': 'claim preparation access',
  'claim.adjudicate': 'claim adjudication access',
  'claim.post_payment': 'insurance payment access',
  'report.own_production': 'own production report access',
  'report.production': 'production report access',
  'report.financial': 'financial report access',
  'setup.office': 'office setup access',
  'setup.catalog': 'practice catalog setup access',
  'setup.fees': 'fee schedule setup access',
  'users.manage': 'user management access',
  'security.admin': 'security administration access',
  'security.audit_view': 'audit log access',
  'phi.view_identifiers': 'patient identifier access',
  'phi.export': 'record export access',
  'import.run': 'data import access',
  'breakglass.use': 'break-glass access',
  'breakglass.review': 'break-glass review access',
};

export function permissionLabel(slug: string): string {
  return PERMISSION_LABELS[slug] ?? slug.replace(/[._]/g, ' ');
}

export function needsPermission(slug: string): string {
  return `Needs ${permissionLabel(slug)}`;
}

const DOCUMENT_KIND_LABELS: Readonly<Record<DocumentKindPayload, string>> = {
  radiograph: 'Radiograph',
  photo: 'Photo',
  scan: 'Scan',
  form: 'Form',
  perio_chart: 'Periodontal chart',
  narrative: 'Narrative',
  insurance_card: 'Insurance card',
  cbct: 'CBCT volume',
  other: 'Document',
};

export function documentKindLabel(kind: string): string {
  if (kind in DOCUMENT_KIND_LABELS) {
    return DOCUMENT_KIND_LABELS[kind as DocumentKindPayload];
  }
  return kind.replace(/_/g, ' ');
}

const MISSING_REASON_LABELS: Readonly<Record<MissingReasonPayload, string>> = {
  extracted: 'extracted',
  congenital: 'congenital',
  exfoliated: 'exfoliated',
  periodontal: 'periodontal',
  caries: 'decay',
  trauma: 'trauma',
  unknown: 'unknown',
  other: 'other',
};

export function missingReasonLabel(reason: string): string {
  if (reason in MISSING_REASON_LABELS) {
    return MISSING_REASON_LABELS[reason as MissingReasonPayload];
  }
  return reason.replace(/_/g, ' ');
}

const CHART_ENTRY_STATUS_LABELS: Readonly<Record<string, string>> = {
  recorded: 'Recorded',
  active: 'Active',
  completed: 'Completed',
  planned: 'Planned',
  accepted: 'Accepted',
  declined: 'Declined',
  resolved: 'Resolved',
  entered_in_error: 'Entered in error',
  superseded: 'Superseded',
  cancelled: 'Cancelled',
  inactive: 'Inactive',
};

export function chartEntryStatusLabel(status: string): string {
  return CHART_ENTRY_STATUS_LABELS[status] ?? sentenceWords(status);
}

const REGION_KIND_LABELS: Readonly<Record<string, string>> = {
  whole_mouth: 'Whole mouth',
  upper_arch: 'Upper arch',
  lower_arch: 'Lower arch',
  quadrant: 'Quadrant',
  sextant: 'Sextant',
  arch: 'Arch',
};

const REGION_VALUE_LABELS: Readonly<Record<string, string>> = {
  upper: 'Upper arch',
  lower: 'Lower arch',
  upper_right: 'Upper right',
  upper_left: 'Upper left',
  lower_left: 'Lower left',
  lower_right: 'Lower right',
  UR: 'Upper right',
  UL: 'Upper left',
  LL: 'Lower left',
  LR: 'Lower right',
  whole_mouth: 'Whole mouth',
};

export function regionTargetLabel(regionKind: string | null, region: string | null): string {
  if (region !== null && region !== '') {
    const mappedRegion = REGION_VALUE_LABELS[region] ?? sentenceWords(region);
    if (regionKind === 'quadrant' || regionKind === 'sextant') {
      return `${mappedRegion} ${regionKind}`;
    }
    return mappedRegion;
  }
  if (regionKind !== null && regionKind !== '') {
    return REGION_KIND_LABELS[regionKind] ?? sentenceWords(regionKind);
  }
  return '—';
}

const PERIO_FIELD_LABELS: Readonly<Record<string, string>> = {
  depth_mm: 'Pocket depth',
  recession_mm: 'Gingival margin',
  mgj_mm: 'MGJ',
  bleeding: 'Bleeding',
  suppuration: 'Suppuration',
  furcation: 'Furcation',
  mobility: 'Mobility',
  mucogingival_defect: 'MG defect',
  facial_max_recession_mm: 'Facial max recession',
  lingual_max_recession_mm: 'Lingual max recession',
};

export function perioFieldLabel(field: string): string {
  return PERIO_FIELD_LABELS[field] ?? sentenceWords(field);
}

const PERIO_SCOPE_LABELS: Readonly<Record<string, string>> = {
  surface_level_observation: 'surface observation',
  surface_level: 'surface observation',
  surface: 'surface observation',
  tooth: 'tooth observation',
};

export function perioScopeLabel(scope: string): string {
  return PERIO_SCOPE_LABELS[scope] ?? scope.replace(/_/g, ' ');
}

const PERIO_COVERAGE_LABELS: Readonly<Record<string, string>> = {
  complete: 'Complete exam',
  full: 'Full exam',
  partial: 'Partial exam',
  none: 'No sites assessed',
};

export function perioCoverageLabel(coverage: string): string {
  return PERIO_COVERAGE_LABELS[coverage] ?? sentenceWords(coverage);
}

const CLAIM_STATUS_LABELS: Readonly<Record<string, string>> = {
  created: 'Draft',
  submitted: 'Submitted',
  acknowledged: 'Acknowledged',
  adjudicated: 'Adjudicated',
  closed: 'Closed',
  rejected: 'Rejected',
  denied: 'Denied',
  discarded: 'Discarded',
  replaced: 'Replaced',
};

export function claimStatusLabel(status: string): string {
  return CLAIM_STATUS_LABELS[status] ?? sentenceWords(status);
}

const RESOURCE_KIND_LABELS: Readonly<Record<string, string>> = {
  operatory: 'chair',
  dentist: 'dentist',
  hygienist: 'hygienist',
  provider: 'provider',
};

export function resourceKindLabel(kind: string): string {
  return RESOURCE_KIND_LABELS[kind] ?? kind.replace(/_/g, ' ');
}

const AUDIT_TABLE_LABELS: Readonly<Record<string, string>> = {
  patient: 'Patient',
  person: 'Person',
  appointment: 'Appointment',
  chart: 'Chart',
  chart_event: 'Chart entry',
  clinical_note: 'Clinical note',
  clinical_finding: 'Clinical finding',
  completed_procedure: 'Completed procedure',
  treatment_plan: 'Treatment plan',
  treatment_plan_item: 'Plan item',
  perio_exam: 'Perio exam',
  medical_history_entry: 'Medical history',
  document: 'Document',
  claim: 'Claim',
  journal_entry: 'Ledger entry',
  receipt: 'Receipt',
  coverage: 'Insurance coverage',
  consent_form: 'Consent form',
  referral: 'Referral',
  lab_case: 'Lab case',
  prescription: 'Prescription',
};

export function auditTableLabel(table: string): string {
  return AUDIT_TABLE_LABELS[table] ?? sentenceWords(table);
}

const INTEGRATION_KIND_LABELS: Readonly<Record<string, string>> = {
  clearinghouse: 'Clearinghouse',
  imaging: 'Imaging',
  messaging: 'Messaging',
  accounting: 'Accounting',
  calendar: 'Calendar',
  eligibility: 'Eligibility',
  payments: 'Payments',
  ehr: 'EHR',
  webhook: 'Webhook',
};

export function integrationKindLabel(kind: string): string {
  return INTEGRATION_KIND_LABELS[kind] ?? sentenceWords(kind);
}

const SUBSCRIBER_RELATIONSHIP_LABELS: Readonly<Record<string, string>> = {
  self: 'Self',
  spouse: 'Spouse',
  child: 'Child',
  other: 'Other',
};

export function subscriberRelationshipLabel(relationship: string): string {
  return SUBSCRIBER_RELATIONSHIP_LABELS[relationship] ?? sentenceWords(relationship);
}

const UNSCHEDULED_STATUS_LABELS: Readonly<Record<string, string>> = {
  cancelled: 'Cancelled',
  'no-show': 'No-show',
};

export function unscheduledStatusLabel(status: string): string {
  return UNSCHEDULED_STATUS_LABELS[status] ?? sentenceWords(status);
}

export function sentenceWords(raw: string): string {
  const spaced = raw.replace(/[_-]+/g, ' ').trim();
  if (spaced === '') return raw;
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}
