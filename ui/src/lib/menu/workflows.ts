export type WorkflowTriggerSpec =
  | { kind: 'domain_event'; event_types: string[] }
  | {
      kind: 'schedule';
      cohort:
        | 'unscheduled_accepted_plan'
        | 'aged_open_claim'
        | 'due_recall'
        | 'overdue_lab_case'
        | 'unconfirmed_visit';
      min_days_elapsed: number;
    };

export type CriteriaOperator =
  | 'eq'
  | 'neq'
  | 'gt'
  | 'gte'
  | 'lt'
  | 'lte'
  | 'in'
  | 'contains'
  | 'is_missing'
  | 'is_present';

export type LeafPredicateSpec = {
  field: string;
  op: CriteriaOperator;
  value?: unknown;
};

export type CriteriaNodeSpec =
  | { all: CriteriaNodeSpec[] }
  | { any: CriteriaNodeSpec[] }
  | { none: CriteriaNodeSpec[] }
  | LeafPredicateSpec;

export type WorkflowActionSpec =
  | {
      kind: 'in_app_alert';
      severity: 'fyi' | 'important' | 'urgent';
      title: string;
      body: string;
      delay_minutes?: number | null;
    }
  | {
      kind: 'create_staff_task';
      title: string;
      notes?: string | null;
      priority: 'fyi' | 'important' | 'urgent';
      due_in_days?: number | null;
      delay_minutes?: number | null;
    }
  | {
      kind: 'queue_patient_message';
      channel: 'sms' | 'email' | 'phone';
      purpose: 'appointment_reminders' | 'recall' | 'marketing';
      template_key: string;
      body: string;
      delay_minutes?: number | null;
    }
  | {
      kind: 'generate_document';
      document_kind: string;
      template_key: string;
      title: string;
      delay_minutes?: number | null;
    }
  | {
      kind: 'propose_record_write';
      proposed_action: string;
      summary: string;
      payload: Record<string, unknown>;
      delay_minutes?: number | null;
    };

export type WorkflowRuleSpec = {
  trigger: WorkflowTriggerSpec;
  criteria: CriteriaNodeSpec;
  actions: WorkflowActionSpec[];
};

export type PredicateTracePayload = {
  field: string;
  op: CriteriaOperator;
  expected?: unknown;
  observed: unknown;
  matched: boolean;
};

export type EvaluationTracePayload = {
  matched: boolean;
  predicates: PredicateTracePayload[];
  notes: string[];
};

export type WorkflowPreviewSamplePayload = {
  entity_kind: string;
  entity_id: string;
  office_id: string | null;
  patient_id: string | null;
  matched: boolean;
  trace: EvaluationTracePayload;
  planned_actions: Record<string, unknown>[];
};

export type WorkflowPreviewPayload = {
  evaluated_count: number;
  matched_count: number;
  samples: WorkflowPreviewSamplePayload[];
};

export type RulePackJson = {
  schema_version: string;
  pack_name: string;
  description?: string | null;
  exported_at: string;
  rules: Array<{
    slug: string;
    name: string;
    description?: string | null;
    debounce_seconds: number;
    max_recursion_depth: number;
    spec: WorkflowRuleSpec;
  }>;
  saved_worklists: Array<{
    name: string;
    report_name: string;
    filter_json: unknown;
  }>;
  templates: Array<{
    key: string;
    kind: string;
    title: string;
    body: string;
  }>;
  dependencies: {
    recall_types: string[];
    procedure_codes: string[];
  };
};

export type WorkflowRecipe = {
  id: string;
  slug: string;
  name: string;
  description: string;
  category: string;
  spec: WorkflowRuleSpec;
};

export const WORKFLOW_FIELD_OPTIONS: readonly { value: string; label: string }[] = [
  { value: 'has_premed_flag', label: 'Has premedication flag' },
  { value: 'has_unacknowledged_alert', label: 'Has unacknowledged alert' },
  { value: 'has_future_appointment', label: 'Has future appointment' },
  { value: 'has_outreach_stop', label: 'Has outreach stop' },
  { value: 'marketing_opted_out', label: 'Marketing opted out' },
  { value: 'days_since_accepted', label: 'Days since plan accepted' },
  { value: 'claim_age_days', label: 'Claim age (days)' },
  { value: 'open_balance_cents', label: 'Open balance (cents)' },
  { value: 'recall_overdue_days', label: 'Recall overdue (days)' },
  { value: 'lab_overdue_days', label: 'Lab case overdue (days)' },
  { value: 'procedure_code', label: 'Procedure code' },
  { value: 'priority', label: 'Task priority' },
  { value: 'event_type', label: 'Event type' },
  { value: 'reason_code', label: 'Reason code' },
  { value: 'stage', label: 'Lab case stage' },
  { value: 'billed_cents', label: 'Billed cents' },
];

export const WORKFLOW_EVENT_OPTIONS: readonly { value: string; label: string }[] = [
  { value: 'appointment.arrived', label: 'Appointment arrived (check-in)' },
  { value: 'appointment.booked', label: 'Appointment booked' },
  { value: 'appointment.confirmed', label: 'Appointment confirmed' },
  { value: 'appointment.cancelled', label: 'Appointment cancelled' },
  { value: 'appointment.no_show', label: 'Appointment no-show' },
  { value: 'procedure.completed', label: 'Procedure completed' },
  { value: 'plan.accepted', label: 'Treatment plan accepted' },
  { value: 'claim.submitted', label: 'Claim submitted' },
  { value: 'claim.denied', label: 'Claim denied' },
  { value: 'claim.adjudicated', label: 'Claim adjudicated' },
  { value: 'lab_case.overdue', label: 'Lab case overdue' },
  { value: 'web_submission.staged', label: 'Web submission staged' },
  { value: 'task.created', label: 'Staff task created' },
  { value: 'task.completed', label: 'Staff task completed' },
];

export const DENTAL_WORKFLOW_RECIPES: readonly WorkflowRecipe[] = [
  {
    id: 'recipe-checkin-premed',
    slug: 'checkin-premedication-alert',
    name: 'Check-in Premedication Alert',
    description:
      'Immediately displays an urgent clinical banner at check-in when an arriving patient has an active premedication risk flag.',
    category: 'Clinical Safety',
    spec: {
      trigger: { kind: 'domain_event', event_types: ['appointment.arrived'] },
      criteria: {
        all: [{ field: 'has_premed_flag', op: 'eq', value: true }],
      },
      actions: [
        {
          kind: 'in_app_alert',
          severity: 'urgent',
          title: 'Premedication Required Before Seating',
          body: 'Confirm prophylactic antibiotic premedication was taken prior to seating.',
          delay_minutes: null,
        },
      ],
    },
  },
  {
    id: 'recipe-unscheduled-crown',
    slug: 'accepted-unscheduled-crown-followup',
    name: 'Accepted Unscheduled Crown Follow-Up',
    description:
      'Creates a treatment coordinator follow-up task when accepted restorative treatment has remained unscheduled for 7+ days.',
    category: 'Treatment Follow-Up',
    spec: {
      trigger: {
        kind: 'schedule',
        cohort: 'unscheduled_accepted_plan',
        min_days_elapsed: 7,
      },
      criteria: {
        all: [
          { field: 'has_future_appointment', op: 'eq', value: false },
          { field: 'has_outreach_stop', op: 'eq', value: false },
        ],
      },
      actions: [
        {
          kind: 'create_staff_task',
          title: 'Follow up on unscheduled accepted treatment',
          notes: 'Call patient to book accepted restorative procedure.',
          priority: 'important',
          due_in_days: 2,
          delay_minutes: null,
        },
      ],
    },
  },
  {
    id: 'recipe-cancelled-short-notice',
    slug: 'cancelled-visit-short-notice-fill',
    name: 'Cancelled Visit Short-Notice Fill Task',
    description:
      'Creates an urgent front-desk task to fill the newly opened chair slot from the ASAP waitlist when an appointment cancels.',
    category: 'Schedule Optimization',
    spec: {
      trigger: { kind: 'domain_event', event_types: ['appointment.cancelled'] },
      criteria: {
        all: [],
      },
      actions: [
        {
          kind: 'create_staff_task',
          title: 'Fill cancelled slot from ASAP waitlist',
          notes: 'Review waitlist candidates for the newly open chair slot.',
          priority: 'urgent',
          due_in_days: 0,
          delay_minutes: null,
        },
      ],
    },
  },
  {
    id: 'recipe-aged-claim',
    slug: 'aged-claim-followup',
    name: 'Aged Claim Follow-Up',
    description:
      'Flags open insurance claims older than 30 days for billing specialist follow-up.',
    category: 'Billing & Claims',
    spec: {
      trigger: {
        kind: 'schedule',
        cohort: 'aged_open_claim',
        min_days_elapsed: 30,
      },
      criteria: {
        all: [{ field: 'claim_age_days', op: 'gte', value: 30 }],
      },
      actions: [
        {
          kind: 'create_staff_task',
          title: 'Follow up on aged open insurance claim',
          notes: 'Check payer portal status and verify attachments.',
          priority: 'important',
          due_in_days: 3,
          delay_minutes: null,
        },
      ],
    },
  },
  {
    id: 'recipe-referral-thank-you',
    slug: 'new-patient-referral-thank-you',
    name: 'New Patient Referral Thank-You',
    description:
      'Generates a referral thank-you letter template when a patient arrives and has no outreach stop.',
    category: 'Patient Experience',
    spec: {
      trigger: { kind: 'domain_event', event_types: ['appointment.arrived'] },
      criteria: {
        none: [{ field: 'has_outreach_stop', op: 'eq', value: true }],
      },
      actions: [
        {
          kind: 'generate_document',
          document_kind: 'letter',
          template_key: 'referral_thank_you',
          title: 'Referral Thank-You Letter',
          delay_minutes: null,
        },
      ],
    },
  },
];

export const WORKFLOW_RULE_STATUS_LABELS: Readonly<Record<string, string>> = {
  draft: 'Draft',
  pending_approval: 'Pending approval',
  active: 'Active',
  paused: 'Paused',
  archived: 'Archived',
};

export const WORKFLOW_RUN_STATUS_LABELS: Readonly<Record<string, string>> = {
  pending: 'Pending',
  running: 'Running',
  waiting_delay: 'Waiting delay',
  awaiting_approval: 'Awaiting approval',
  completed: 'Completed',
  skipped: 'Skipped',
  failed: 'Failed',
  cancelled: 'Cancelled',
};
