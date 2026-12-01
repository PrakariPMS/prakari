import { CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE } from './model.ts';
import type { Entry, Handlers, MenuContext, Registry, RunHandler, SelectOption } from './model.ts';
import { BRIDGE_MESSAGES } from '../chart/quickLine.ts';

export const chartRootTitle = 'Chart';
export const RECORD = 'record';

const CHART_RECORD = 'chart.record';
const CHART_VIEW = 'chart.view';
const SURFACE_ORDER = ['M', 'O', 'I', 'D', 'B', 'F', 'L'] as const;
const TOOTH_REQUIRED = 'Select a tooth or type its number.';
const SURFACES_REQUIRED = 'Choose the surfaces.';
const NOT_A_RECORD = 'That chart row is not a record.';

export const SURFACE_OPTIONS: readonly SelectOption[] = SURFACE_ORDER.map((id) => ({
  id,
  label: id,
  key: id.toLowerCase(),
}));

export const GRADE_OPTIONS: readonly SelectOption[] = [0, 1, 2, 3].map((grade) => ({
  id: String(grade),
  label: String(grade),
  key: String(grade),
}));

export type ChartLeaf = {
  template: string;
  surfaces: boolean;
  span: boolean;
  perio: boolean;
  grade: string | null;
};

type ChartNode = {
  key: string;
  label: string;
  glyph?: string;
  when?: string;
  aliases?: readonly string[];
  template?: string;
  surfaces?: boolean;
  span?: boolean;
  perio?: boolean;
  grade?: string;
  children?: readonly (readonly [string, ChartNode])[];
};

const tree: readonly (readonly [string, ChartNode])[] = [
  ['missing', { key: 'm', glyph: 'x', label: 'Missing', when: 'chart:odontogram', template: '{teeth} missing' }],
  [
    'missing_reason',
    {
      key: 'r', label: 'Missing reason', when: 'chart:odontogram',
      children: [
        ['extracted', { key: 'e', label: 'Extracted', template: 'm {teeth} extracted' }],
        ['congenital', { key: 'c', label: 'Congenital', template: 'm {teeth} congenital' }],
        ['exfoliated', { key: 'x', label: 'Exfoliated', template: 'm {teeth} exfoliated' }],
        ['unknown', { key: 'u', label: 'Unknown', template: 'm {teeth} unknown' }],
        ['periodontal', { key: 'p', label: 'Periodontal', template: 'm {teeth} perio' }],
        ['caries', { key: 'd', label: 'Decay', template: 'm {teeth} decay' }],
        ['trauma', { key: 't', label: 'Trauma', template: 'm {teeth} trauma' }],
      ],
    },
  ],
  [
    'condition',
    {
      key: 'c',
      label: 'Condition',
      when: 'chart:odontogram',
      children: [
        ['caries', { key: 'c', label: 'Caries', aliases: ['decay', 'cavity'], surfaces: true, template: 'c {teeth} {surfaces} caries' }],
        ['fracture', { key: 'f', label: 'Fracture', template: 'c {teeth} fracture' }],
        ['impacted', { key: 'i', label: 'Impacted', template: 'c {teeth} impacted' }],
        ['unerupted', { key: 'u', label: 'Unerupted', template: 'c {teeth} unerupted' }],
        ['lesion', { key: 'l', label: 'Periapical lesion', template: 'c {teeth} lesion' }],
      ],
    },
  ],
  [
    'existing',
    {
      key: 'e',
      label: 'Existing',
      when: 'chart:odontogram',
      children: [
        [
          'restoration',
          {
            key: 'r',
            label: 'Restoration',
            children: [
              ['amalgam', { key: 'a', label: 'Amalgam', aliases: ['filling', 'silver'], surfaces: true, template: 'e {teeth} {surfaces} amalgam' }],
              ['resin', { key: 'r', label: 'Composite', aliases: ['filling', 'resin'], surfaces: true, template: 'e {teeth} {surfaces} resin' }],
            ],
          },
        ],
        [
          'crown',
          {
            key: 'c',
            label: 'Crown',
            children: [
              ['pfm', { key: 'p', label: 'PFM', template: 'e {teeth} crown pfm' }],
              ['gold', { key: 'g', label: 'Gold', template: 'e {teeth} crown gold' }],
              ['porcelain', { key: 'o', label: 'Porcelain', template: 'e {teeth} crown porcelain' }],
            ],
          },
        ],
        ['root_canal', { key: 'n', label: 'Root canal', aliases: ['rct', 'endo'], template: 'e {teeth} rc' }],
        ['implant', { key: 'i', label: 'Implant', template: 'e {teeth} implant' }],
        ['veneer', { key: 'v', label: 'Veneer', template: 'e {teeth} veneer' }],
        ['post', { key: 'p', label: 'Post and core', template: 'e {teeth} post' }],
        ['present', { key: 't', label: 'Present', template: 'e {teeth} present' }],
        ['sealant', { key: 's', label: 'Sealant', surfaces: true, template: 'e {teeth} {surfaces} sealant' }],
      ],
    },
  ],
  [
    'plan',
    {
      key: 'p',
      label: 'Plan',
      aliases: ['tx', 'treatment', 'treatment plan'],
      when: 'chart:odontogram',
      children: [
        ['root_canal', { key: 'r', label: 'Root canal', aliases: ['rct', 'endo'], template: '{teeth} rc' }],
        ['extraction', { key: 'x', label: 'Extraction', aliases: ['ext', 'pull', 'exo'], template: '{teeth} x' }],
        [
          'crown',
          {
            key: 'c',
            label: 'Crown',
            aliases: ['cap'],
            children: [
              ['pfm', { key: 'p', label: 'PFM', template: '{teeth} crown pfm' }],
              ['gold', { key: 'g', label: 'Gold', template: '{teeth} crown gold' }],
              ['porcelain', { key: 'o', label: 'Porcelain', template: '{teeth} crown porcelain' }],
            ],
          },
        ],
        [
          'bridge',
          {
            key: 'b',
            label: 'Bridge',
            children: [
              [
                'pfm',
                {
                  key: 'p',
                  label: 'PFM',
                  children: [
                    ['high_noble', { key: 'h', label: 'High noble', span: true, template: '{teeth} b pfm high-noble' }],
                    ['noble', { key: 'n', label: 'Noble', span: true, template: '{teeth} b pfm noble' }],
                    ['base', { key: 'b', label: 'Base', span: true, template: '{teeth} b pfm base' }],
                  ],
                },
              ],
              ['gold', { key: 'g', label: 'Gold', span: true, template: '{teeth} b gold' }],
            ],
          },
        ],
        [
          'scaling',
          {
            key: 'q',
            label: 'Scaling',
            aliases: ['srp', 'perio', 'deep cleaning', 'root planing'],
            children: [
              ['ur', { key: '1', label: 'Upper right quadrant', template: 'p ur scal' }],
              ['ul', { key: '2', label: 'Upper left quadrant', template: 'p ul scal' }],
              ['ll', { key: '3', label: 'Lower left quadrant', template: 'p ll scal' }],
              ['lr', { key: '4', label: 'Lower right quadrant', template: 'p lr scal' }],
              ['upper', { key: 'u', label: 'Upper arch', template: 'p upper scal' }],
              ['lower', { key: 'l', label: 'Lower arch', template: 'p lower scal' }],
              ...[1, 2, 3, 4, 5, 6].map((number): readonly [string, ChartNode] => [
                `s${number}`, { key: 'abcdef'[number - 1], label: `Sextant S${number}`, template: `p s${number} scal` },
              ]),
            ],
          },
        ],
        ['implant', { key: 'i', label: 'Implant', template: '{teeth} implant' }],
        ['sealant', { key: 's', label: 'Sealant', template: '{teeth} sealant' }],
        ['amalgam', { key: 'a', label: 'Amalgam', aliases: ['filling', 'silver'], surfaces: true, template: '{teeth} {surfaces} a' }],
        ['resin', { key: 'o', label: 'Composite', aliases: ['filling', 'resin'], surfaces: true, template: '{teeth} {surfaces} r' }],
      ],
    },
  ],
  [
    'buccal',
    {
      key: 'b',
      label: 'DB, B, MB',
      when: 'chart:perio',
      children: [['bleeding', { key: 'l', label: 'Bleeding', aliases: ['bop', 'gum'], perio: true, template: '{teeth} b bop' }]],
    },
  ],
  [
    'lingual',
    {
      key: 'l',
      label: 'DL, L, ML',
      when: 'chart:perio',
      children: [['bleeding', { key: 'b', label: 'Bleeding', aliases: ['bop', 'gum'], perio: true, template: '{teeth} l bop' }]],
    },
  ],
  [
    'mobility',
    { key: 'o', label: 'Mobility', when: 'chart:perio', perio: true, grade: 'Mobility', template: '{teeth} mob {grade}' },
  ],
  [
    'furcation',
    { key: 'f', label: 'Furcation', when: 'chart:perio', perio: true, grade: 'Furcation', template: '{teeth} bm furc {grade}' },
  ],
];

function compile(nodes: readonly (readonly [string, ChartNode])[]): {
  registry: Record<string, Entry>;
  leaves: Record<string, ChartLeaf>;
} {
  const registry: Record<string, Entry> = {};
  const leaves: Record<string, ChartLeaf> = {};
  const visit = (id: string, node: ChartNode, inherited: string | undefined): void => {
    const when = node.when ?? inherited;
    for (const [child, spec] of node.children ?? []) visit(`${id}.${child}`, spec, when);
    const entry: Entry = {
      key: node.key,
      glyph: node.glyph ?? 'tooth',
      label: node.label,
      permission: CHART_RECORD,
    };
    if (when !== undefined) entry.when = when;
    if (node.aliases !== undefined) entry.aliases = node.aliases;
    if (node.template !== undefined) {
      entry.run = 'record_chart';
      leaves[id] = {
        template: node.template,
        surfaces: node.surfaces === true,
        span: node.span === true,
        perio: node.perio === true,
        grade: node.grade ?? null,
      };
    }
    registry[id] = entry;
  };
  for (const [id, node] of nodes) visit(`${RECORD}.${id}`, node, undefined);
  return { registry, leaves };
}

const compiled = compile(tree);

export const NOTE = `${RECORD}.note`;

const noteRegistry: Registry = {
  [NOTE]: { key: 'n', glyph: 'rows', label: 'Note', aliases: ['clinical note', 'progress note', 'soap'] },
  [`${NOTE}.write`]: { key: 'w', glyph: 'rows', label: 'Write', run: 'note_write', permission: 'note.write' },
  [`${NOTE}.sign`]: { key: 's', glyph: 'check', label: 'Sign', run: 'note_sign', permission: 'note.sign' },
  [`${NOTE}.correct`]: { key: 'c', glyph: 'rows', label: 'Correct', run: 'note_correct', permission: 'note.write' },
};

export const HISTORY = `${RECORD}.history`;

const HISTORY_ROWS: readonly (readonly [string, string, string, string])[] = [
  ['allergy', 'a', 'Allergy', 'history_allergy'],
  ['medication', 'm', 'Medication', 'history_medication'],
  ['no_known_allergies', 'n', 'No known allergies', 'history_no_known_allergies'],
  ['reviewed', 'r', 'Reviewed', 'history_reviewed'],
  ['sign', 's', 'Patient acknowledgment', 'history_acknowledge'],
  ['vitals', 'v', 'Vitals', 'history_vitals'],
  ['risk_flag', 'f', 'Risk flag', 'history_risk_flag'],
  ['premed_taken', 't', 'Premed taken', 'history_premed_taken'],
  ['ended', 'e', 'Ended', 'history_ended'],
  ['correct', 'c', 'Correct', 'history_correct'],
  ['entered_in_error', 'x', 'Entered in error', 'history_entered_in_error'],
];

const historyRegistry: Registry = {
  [HISTORY]: { key: 'h', glyph: 'rows', label: 'History', aliases: ['med hx', 'medical history', 'health history'] },
  ...Object.fromEntries(
    HISTORY_ROWS.map(([id, key, label, run]) => [
      `${HISTORY}.${id}`,
      { key, glyph: 'rows', label, run, permission: 'chart.record' },
    ]),
  ),
};

export const PLAN_ACCEPT = `${RECORD}.accept`;
export const PLAN_DECLINE = `${RECORD}.decline`;
export const PLAN_REFER = `${RECORD}.refer`;
export const PLAN_PHASE_DATE = `${RECORD}.phase_date`;
export const PLAN_ALTERNATIVES = `${RECORD}.alternatives`;

const planDecisionRegistry: Registry = {
  [PLAN_ACCEPT]: { key: 'a', glyph: 'check', label: 'Accept', run: 'plan_accept', permission: 'plan.write' },
  [PLAN_DECLINE]: { key: 'd', glyph: 'rows', label: 'Decline', run: 'plan_decline', permission: 'plan.write' },
  [PLAN_REFER]: { key: 'j', glyph: 'rows', label: 'Refer', run: 'plan_refer', permission: 'plan.write', when: 'plan:referable' },
  [PLAN_PHASE_DATE]: { key: 'w', glyph: 'calendar', label: 'Phase date', run: 'plan_phase_target', permission: 'plan.write' },
  [PLAN_ALTERNATIVES]: { key: 'y', glyph: 'rows', label: 'Alternatives', run: 'plan_alternatives', permission: 'plan.write' },
};

export const LAB = `${RECORD}.lab`;

const labRegistry: Registry = {
  [LAB]: { key: 'k', glyph: 'rows', label: 'Lab case', when: 'chart:odontogram', permission: CHART_RECORD },
  [`${LAB}.send`]: { key: 's', glyph: 'rows', label: 'Send', run: 'lab_send', permission: CHART_RECORD },
  [`${LAB}.at_lab`]: { key: 'a', glyph: 'rows', label: 'At lab', run: 'lab_at_lab', permission: CHART_RECORD },
  [`${LAB}.shipped`]: { key: 'h', glyph: 'rows', label: 'Shipped', run: 'lab_shipped', permission: CHART_RECORD },
  [`${LAB}.receive`]: { key: 'r', glyph: 'check', label: 'Received', run: 'lab_receive', permission: CHART_RECORD },
  [`${LAB}.invoice`]: { key: 'i', glyph: 'rows', label: 'Lab invoice', run: 'lab_invoice', permission: CHART_RECORD },
  [`${LAB}.seat_visit`]: { key: 'v', glyph: 'calendar', label: 'Seat visit', run: 'lab_seat_visit', permission: CHART_RECORD },
};

export const REFERRAL = `${RECORD}.referral`;
export const REFERRAL_SEND = `${REFERRAL}.send`;

const referralRegistry: Registry = {
  [REFERRAL]: { key: 'q', glyph: 'user', label: 'Specialist referral', when: 'chart:open' },
  [REFERRAL_SEND]: {
    key: 's',
    glyph: 'user',
    label: 'Send referral',
    run: 'referral_send',
    permission: 'plan.write',
    alsoNeeds: [CHART_VIEW],
    needsAtOffice: ['schedule.view'],
  },
  [`${REFERRAL}.status`]: {
    key: 'u',
    glyph: 'rows',
    label: 'Update status',
    run: 'referral_status',
    permission: CHART_RECORD,
    alsoNeeds: [CHART_VIEW],
  },
  [`${REFERRAL}.report`]: {
    key: 'c',
    glyph: 'check',
    label: 'File specialist report',
    run: 'referral_report',
    permission: CHART_RECORD,
    alsoNeeds: [CHART_VIEW],
  },
  [`${REFERRAL}.consult`]: {
    key: 'b',
    glyph: 'rows',
    label: 'Send consult report',
    run: 'referral_consult_report',
    permission: 'note.write',
    alsoNeeds: ['patient.view'],
  },
};

export const PERIO_STAGE = `${RECORD}.stage`;

const perioStageRegistry: Registry = {
  [PERIO_STAGE]: {
    key: 'g',
    glyph: 'rows',
    label: 'Stage and grade',
    aliases: ['perio', 'periodontal', 'gum'],
    run: 'perio_stage',
    disabled: 'perio:none',
    reason: 'No perio exam to stage.',
    permission: CHART_RECORD,
    alsoNeeds: ['chart.view'],
  },
};

export const PERIO_FINISH = `${RECORD}.finish`;

const perioFinishRegistry: Registry = {
  [PERIO_FINISH]: {
    key: 's',
    glyph: 'check',
    label: 'Finish exam',
    aliases: ['perio', 'probing'],
    run: 'perio_finish',
    when: 'chart:perio',
    disabled: 'perio:none_shown_unheld',
    reason: 'No perio exam to finish.',
    permission: CHART_RECORD,
    alsoNeeds: [CHART_VIEW],
  },
};

export const PERIO_CARRY = `${RECORD}.carry`;

const perioCarryRegistry: Registry = {
  [PERIO_CARRY]: {
    key: 't',
    glyph: 'rows',
    label: 'Carry forward last exam',
    run: 'perio_carry',
    when: 'perio:new',
    disabled: 'perio:no_earlier',
    reason: 'No earlier exam to carry forward.',
    permission: CHART_RECORD,
    alsoNeeds: [CHART_VIEW],
  },
};

export const PERIO_REVISE = `${RECORD}.revise`;
export const PERIO_EXAM_ERROR = `${RECORD}.exam_error`;

const perioCorrectionRegistry: Registry = {
  [PERIO_REVISE]: {
    key: 'v',
    glyph: 'rows',
    label: 'Revise perio values',
    aliases: ['probing', 'gum', 'periodontal'],
    run: 'perio_revise',
    when: 'chart:perio',
    disabled: 'perio:none_shown_unheld',
    reason: 'No perio exam to revise.',
    permission: 'chart.correct_own',
    alsoNeeds: [CHART_VIEW],
  },
  [PERIO_EXAM_ERROR]: {
    key: 'x',
    glyph: 'rows',
    label: 'Exam entered in error',
    run: 'perio_exam_error',
    when: 'chart:perio',
    disabled: 'perio:none_shown_unheld',
    reason: 'No perio exam to mark.',
    permission: 'chart.correct_own',
    alsoNeeds: [CHART_VIEW],
  },
};

export const PROBE_UNSAVED = `${RECORD}.unsaved`;
export const PROBE_SEND = `${PROBE_UNSAVED}.send`;
export const PROBE_DISCARD = `${PROBE_UNSAVED}.discard`;
export const PROBE_SIGN_IN = `${PROBE_UNSAVED}.sign_in`;

const probeUnsavedRegistry: Registry = {
  [PROBE_UNSAVED]: { key: 'u', glyph: 'rows', label: 'Unsaved readings', when: 'chart:probe_held' },
  [PROBE_SEND]: { key: 's', glyph: 'rows', label: 'Send again', run: 'probe_send', when: 'probe:retry' },
  [PROBE_DISCARD]: { key: 'd', glyph: 'rows', label: 'Discard', run: 'probe_discard', when: 'probe:discard' },
  [PROBE_SIGN_IN]: { key: 'i', glyph: 'lock', label: 'Sign in again', run: 'probe_sign_in', when: 'probe:sign_in' },
};

export const IMAGE = `${RECORD}.image`;

const imageRegistry: Registry = {
  [IMAGE]: {
    key: 'i',
    glyph: 'rows',
    label: 'Image',
    aliases: ['xray', 'x-ray', 'radiograph'],
    run: 'image_attach',
    permission: CHART_RECORD,
    alsoNeeds: ['chart.view'],
    needsAtOffice: ['schedule.view'],
  },
};

export const PRESCRIPTION = `${RECORD}.prescription`;

const prescriptionRegistry: Registry = {
  [PRESCRIPTION]: { key: 'z', glyph: 'rows', label: 'Prescription', aliases: ['rx', 'meds'] },
  [`${PRESCRIPTION}.write`]: {
    key: 'w',
    glyph: 'rows',
    label: 'Write',
    run: 'prescription_write',
    permission: 'note.sign',
    alsoNeeds: [CHART_RECORD, CHART_VIEW],
  },
  [`${PRESCRIPTION}.annotate`]: {
    key: 'a',
    glyph: 'rows',
    label: 'Annotate',
    run: 'prescription_annotate',
    permission: CHART_RECORD,
    alsoNeeds: [CHART_VIEW],
  },
};

export const FLOW_ROWS: ReadonlySet<string> = new Set([NOTE, HISTORY, PLAN_ACCEPT, PLAN_DECLINE, PLAN_REFER, PLAN_PHASE_DATE, PLAN_ALTERNATIVES, LAB, REFERRAL, PERIO_STAGE, PERIO_FINISH, PERIO_CARRY, PERIO_REVISE, PERIO_EXAM_ERROR, IMAGE, PRESCRIPTION, PROBE_UNSAVED]);

export const chartRegistry: Registry = {
  [RECORD]: { key: 'r', glyph: 'tooth', label: 'Record', when: 'chart:open' },
  ...compiled.registry,
  ...noteRegistry,
  ...historyRegistry,
  ...planDecisionRegistry,
  ...labRegistry,
  ...referralRegistry,
  ...perioStageRegistry,
  ...perioFinishRegistry,
  ...perioCarryRegistry,
  ...perioCorrectionRegistry,
  ...probeUnsavedRegistry,
  ...imageRegistry,
  ...prescriptionRegistry,
};

export const chartViewRegistry: Registry = {
  'view.primary': {
    key: 't',
    glyph: 'tooth',
    label: 'Primary teeth',
    aliases: ['baby teeth', 'deciduous', 'pediatric'],
    run: 'view_primary',
    checked: 'primary:shown',
    when: 'chart:primary',
  },
  'view.exam': {
    key: 'e',
    glyph: 'rows',
    label: 'Perio exam',
    aliases: ['probing', 'gum', 'periodontal', 'pocket depth'],
    run: 'view_exam',
    when: 'chart:perio',
  },
  'view.entry_date': {
    key: 'a',
    glyph: 'calendar',
    label: 'Entry date',
    run: 'view_entry_date',
    when: 'chart:entry_date',
  },
  'view.skip_implants': {
    key: 'i',
    glyph: 'tooth',
    label: 'Skip implants when probing',
    run: 'view_skip_implants',
    checked: 'probe:skip_implants',
    when: 'chart:perio',
  },
  'view.alternate_recession': {
    key: 'r',
    glyph: 'rows',
    label: 'Alternate depth and recession',
    run: 'view_alternate_recession',
    checked: 'probe:alternate_recession',
    when: 'chart:perio',
  },
  'view.staging_evidence': {
    key: 'g',
    glyph: 'rows',
    label: 'Staging evidence',
    aliases: ['perio', 'periodontal', 'gum'],
    run: 'view_staging_evidence',
    when: 'chart:open',
    disabled: 'perio:none',
    reason: 'No perio exam.',
    permission: CHART_VIEW,
  },
  'view.srp_recommendations': {
    key: 's',
    glyph: 'rows',
    label: 'SRP recommendations',
    aliases: ['scaling', 'perio', 'deep cleaning', 'gum', 'root planing'],
    run: 'view_srp_recommendations',
    when: 'chart:open',
    disabled: 'perio:none',
    reason: 'No perio exam.',
    permission: CHART_VIEW,
  },
  'view.compare': {
    key: 'm',
    glyph: 'rows',
    label: 'Compare with previous exam',
    run: 'view_compare',
    checked: 'perio:comparing',
    when: 'chart:perio',
    disabled: 'perio:none_shown',
    reason: 'No perio exam to compare.',
    permission: CHART_VIEW,
  },
  'view.compare_graph': {
    key: 'l',
    glyph: 'rows',
    label: 'Comparison graph',
    run: 'view_compare_graph',
    checked: 'perio:compare_graph',
    when: 'chart:perio',
    disabled: 'perio:none_shown',
    reason: 'No perio exam to compare.',
    permission: CHART_VIEW,
  },
  'view.export_perio': {
    key: 'j',
    glyph: 'rows',
    label: 'Export perio exam (JSON)',
    run: 'view_export_perio',
    when: 'chart:perio',
    disabled: 'perio:none_shown',
    reason: 'No perio exam to export.',
    permission: CHART_VIEW,
  },
  'view.print_exam': {
    key: 'x',
    glyph: 'rows',
    label: 'Print exam report',
    run: 'view_print_exam',
    when: 'chart:perio',
    disabled: 'perio:none_shown',
    reason: 'No perio exam to print.',
    permission: CHART_VIEW,
  },
  'view.exam_versions': {
    key: 'v',
    glyph: 'rows',
    label: 'Exam version history',
    run: 'view_exam_versions',
    when: 'chart:perio',
    disabled: 'perio:none_shown',
    reason: 'No perio exam to inspect.',
    permission: CHART_VIEW,
  },
  'view.tooth': {
    key: 'c',
    glyph: 'tooth',
    label: 'Tooth card',
    run: 'view_tooth',
    when: 'chart:tooth',
    permission: CHART_VIEW,
  },
};

export type ChartActions = {
  record_chart: (ctx: MenuContext) => void;
  goto_schedule: (ctx: MenuContext) => void;
  goto_recall: (ctx: MenuContext) => void;
  open_patient_chart: (ctx: MenuContext) => void;
  book_appointment: (ctx: MenuContext) => void;
  book_from_plan: (ctx: MenuContext) => void;
  show_next_visit: (ctx: MenuContext) => void;
  view_primary: (ctx: MenuContext) => void;
  view_exam: (ctx: MenuContext) => void;
  view_entry_date: (ctx: MenuContext) => void;
  view_tooth: (ctx: MenuContext) => void;
  view_staging_evidence: (ctx: MenuContext) => void;
  view_srp_recommendations: (ctx: MenuContext) => void;
  view_compare: (ctx: MenuContext) => void;
  view_compare_graph: (ctx: MenuContext) => void;
  view_export_perio: (ctx: MenuContext) => void;
  view_print_exam: (ctx: MenuContext) => void;
  view_exam_versions: (ctx: MenuContext) => void;
  view_skip_implants: (ctx: MenuContext) => void;
  view_alternate_recession: (ctx: MenuContext) => void;
  undo_last: (ctx: MenuContext) => void;
  note_write: (ctx: MenuContext) => void;
  note_sign: (ctx: MenuContext) => void;
  note_correct: (ctx: MenuContext) => void;
  history_allergy: (ctx: MenuContext) => void;
  history_medication: (ctx: MenuContext) => void;
  history_no_known_allergies: (ctx: MenuContext) => void;
  history_reviewed: (ctx: MenuContext) => void;
  history_acknowledge: (ctx: MenuContext) => void;
  history_vitals: (ctx: MenuContext) => void;
  history_risk_flag: (ctx: MenuContext) => void;
  history_premed_taken: (ctx: MenuContext) => void;
  history_ended: (ctx: MenuContext) => void;
  history_correct: (ctx: MenuContext) => void;
  history_entered_in_error: (ctx: MenuContext) => void;
  plan_accept: (ctx: MenuContext) => void;
  plan_decline: (ctx: MenuContext) => void;
  plan_refer: (ctx: MenuContext) => void;
  plan_phase_target: (ctx: MenuContext) => void;
  plan_alternatives: (ctx: MenuContext) => void;
  lab_send: (ctx: MenuContext) => void;
  lab_at_lab: (ctx: MenuContext) => void;
  lab_shipped: (ctx: MenuContext) => void;
  lab_receive: (ctx: MenuContext) => void;
  lab_invoice: (ctx: MenuContext) => void;
  lab_seat_visit: (ctx: MenuContext) => void;
  referral_send: (ctx: MenuContext) => void;
  referral_status: (ctx: MenuContext) => void;
  referral_report: (ctx: MenuContext) => void;
  referral_consult_report: (ctx: MenuContext) => void;
  perio_stage: (ctx: MenuContext) => void;
  perio_finish: (ctx: MenuContext) => void;
  perio_carry: (ctx: MenuContext) => void;
  perio_revise: (ctx: MenuContext) => void;
  perio_exam_error: (ctx: MenuContext) => void;
  image_attach: (ctx: MenuContext) => void;
  prescription_write: (ctx: MenuContext) => void;
  prescription_annotate: (ctx: MenuContext) => void;
  probe_send: (ctx: MenuContext) => void;
  probe_discard: (ctx: MenuContext) => void;
  probe_sign_in: (ctx: MenuContext) => void;
};

export function chartRun(actions: ChartActions): Record<string, RunHandler> {
  return {
    ...chartHandlers(actions.record_chart).run,
    goto_schedule: { fn: actions.goto_schedule },
    goto_recall: { fn: actions.goto_recall },
    open_patient_chart: { fn: actions.open_patient_chart },
    book_appointment: { fn: actions.book_appointment },
    book_from_plan: { fn: actions.book_from_plan },
    show_next_visit: { fn: actions.show_next_visit },
    view_primary: { fn: actions.view_primary },
    view_exam: { fn: actions.view_exam },
    view_entry_date: { fn: actions.view_entry_date },
    view_tooth: { fn: actions.view_tooth },
    view_staging_evidence: { fn: actions.view_staging_evidence },
    view_srp_recommendations: { fn: actions.view_srp_recommendations },
    view_compare: { fn: actions.view_compare },
    view_compare_graph: { fn: actions.view_compare_graph },
    view_export_perio: { fn: actions.view_export_perio },
    view_print_exam: { fn: actions.view_print_exam },
    view_exam_versions: { fn: actions.view_exam_versions },
    view_skip_implants: { fn: actions.view_skip_implants },
    view_alternate_recession: { fn: actions.view_alternate_recession },
    undo_last: { fn: actions.undo_last },
    note_write: { fn: actions.note_write },
    note_sign: { fn: actions.note_sign },
    note_correct: { fn: actions.note_correct },
    history_allergy: { fn: actions.history_allergy },
    history_medication: { fn: actions.history_medication },
    history_no_known_allergies: { fn: actions.history_no_known_allergies },
    history_reviewed: { fn: actions.history_reviewed },
    history_acknowledge: { fn: actions.history_acknowledge },
    history_vitals: { fn: actions.history_vitals },
    history_risk_flag: { fn: actions.history_risk_flag },
    history_premed_taken: { fn: actions.history_premed_taken },
    history_ended: { fn: actions.history_ended },
    history_correct: { fn: actions.history_correct },
    history_entered_in_error: { fn: actions.history_entered_in_error },
    plan_accept: { fn: actions.plan_accept },
    plan_decline: { fn: actions.plan_decline },
    plan_refer: { fn: actions.plan_refer },
    plan_phase_target: { fn: actions.plan_phase_target },
    plan_alternatives: { fn: actions.plan_alternatives },
    lab_send: { fn: actions.lab_send },
    lab_at_lab: { fn: actions.lab_at_lab },
    lab_shipped: { fn: actions.lab_shipped },
    lab_receive: { fn: actions.lab_receive },
    lab_invoice: { fn: actions.lab_invoice },
    lab_seat_visit: { fn: actions.lab_seat_visit },
    referral_send: { fn: actions.referral_send },
    referral_status: { fn: actions.referral_status },
    referral_report: { fn: actions.referral_report },
    referral_consult_report: { fn: actions.referral_consult_report },
    perio_stage: { fn: actions.perio_stage },
    perio_finish: { fn: actions.perio_finish },
    perio_carry: { fn: actions.perio_carry },
    perio_revise: { fn: actions.perio_revise },
    perio_exam_error: { fn: actions.perio_exam_error },
    image_attach: { fn: actions.image_attach },
    prescription_write: { fn: actions.prescription_write },
    prescription_annotate: { fn: actions.prescription_annotate },
    probe_send: { fn: actions.probe_send },
    probe_discard: { fn: actions.probe_discard },
    probe_sign_in: { fn: actions.probe_sign_in },
  };
}

export const chartLeaves: Readonly<Record<string, ChartLeaf>> = compiled.leaves;

function readingHeld(ctx: MenuContext): boolean {
  return (ctx.probeActions?.length ?? 0) > 0;
}

function noExamShown(ctx: MenuContext): boolean {
  return ctx.hasPerioExam !== true || (ctx.screen === 'perio' && ctx.perioNewExam === true);
}

function noExamShownUnheld(ctx: MenuContext): boolean {
  return noExamShown(ctx) && !readingHeld(ctx);
}

export function chartHandlers(record?: (ctx: MenuContext) => void): Handlers {
  return {
    run: {
      record_chart: {
        fn: (ctx) => record?.(ctx),
        posts: true,
        confirmExemption: CHART_ROWS_CONFIRM_ON_THE_QUICK_LINE,
      },
      view_staging_evidence: { fn: () => undefined },
      view_srp_recommendations: { fn: () => undefined },
      view_compare: { fn: () => undefined },
      view_compare_graph: { fn: () => undefined },
      view_export_perio: { fn: () => undefined },
      view_print_exam: { fn: () => undefined },
      view_exam_versions: { fn: () => undefined },
      view_skip_implants: { fn: () => undefined },
      view_alternate_recession: { fn: () => undefined },
      note_write: { fn: () => undefined },
      note_sign: { fn: () => undefined },
      note_correct: { fn: () => undefined },
      history_allergy: { fn: () => undefined },
      history_medication: { fn: () => undefined },
      history_no_known_allergies: { fn: () => undefined },
      history_reviewed: { fn: () => undefined },
      history_acknowledge: { fn: () => undefined },
      history_vitals: { fn: () => undefined },
      history_risk_flag: { fn: () => undefined },
      history_premed_taken: { fn: () => undefined },
      history_ended: { fn: () => undefined },
      history_correct: { fn: () => undefined },
      history_entered_in_error: { fn: () => undefined },
      plan_accept: { fn: () => undefined },
      plan_decline: { fn: () => undefined },
      plan_refer: { fn: () => undefined },
      plan_phase_target: { fn: () => undefined },
      plan_alternatives: { fn: () => undefined },
      lab_send: { fn: () => undefined },
      lab_at_lab: { fn: () => undefined },
      lab_shipped: { fn: () => undefined },
      lab_receive: { fn: () => undefined },
      lab_invoice: { fn: () => undefined },
      lab_seat_visit: { fn: () => undefined },
      referral_send: { fn: () => undefined },
      referral_status: { fn: () => undefined },
      referral_report: { fn: () => undefined },
      referral_consult_report: { fn: () => undefined },
      perio_stage: { fn: () => undefined },
      perio_finish: { fn: () => undefined },
      perio_carry: { fn: () => undefined },
      perio_revise: { fn: () => undefined },
      perio_exam_error: { fn: () => undefined },
      image_attach: { fn: () => undefined },
      prescription_write: { fn: () => undefined },
      prescription_annotate: { fn: () => undefined },
      probe_send: { fn: () => undefined },
      probe_discard: { fn: () => undefined },
      probe_sign_in: { fn: () => undefined },
    },
    when: {
      'chart:open': (ctx) => ctx.screen === 'chart' || ctx.screen === 'perio',
      'chart:odontogram': (ctx) => ctx.screen !== 'perio',
      'chart:perio': (ctx) => ctx.screen === 'perio',
      'chart:entry_date': (ctx) => ctx.screen === 'chart',
      'chart:tooth': (ctx) => ctx.screen === 'chart' && ctx.teeth?.length === 1,
      'chart:probe_held': readingHeld,
      'probe:retry': (ctx) => ctx.probeActions?.includes('retry') === true,
      'probe:discard': (ctx) => ctx.probeActions?.includes('discard') === true,
      'probe:sign_in': (ctx) => ctx.probeActions?.includes('sign_in') === true,
      'perio:none': (ctx) => ctx.hasPerioExam !== true,
      'perio:none_shown': noExamShown,
      'perio:none_shown_unheld': noExamShownUnheld,
      'perio:new': (ctx) => ctx.screen === 'perio' && ctx.perioNewExam === true,
      'perio:no_earlier': (ctx) => ctx.perioCarryable !== true,
      'chart:primary': (ctx) => (ctx.screen === 'chart' || ctx.screen === 'perio') && ctx.primaryOffered === true,
      'plan:referable': (ctx) =>
        ctx.planItemActions?.some((actions) => actions.includes('refer') || actions.includes('unrefer')) === true,
    },
    checked: {
      'primary:shown': (ctx) => ctx.primaryShown === true,
      'perio:comparing': (ctx) => ctx.perioComparing === true,
      'perio:compare_graph': (ctx) => ctx.perioCompareGraph === true,
      'probe:skip_implants': (ctx) => ctx.perioSkipImplants === true,
      'probe:alternate_recession': (ctx) => ctx.perioAlternateRecession === true,
    },
    provider: {},
  };
}

function permanentTeeth(teeth: readonly number[]): number[] {
  const unique = new Set<number>();
  for (const tooth of teeth) {
    if (Number.isInteger(tooth) && tooth >= 1 && tooth <= 32) unique.add(tooth);
  }
  return [...unique].sort((left, right) => left - right);
}

export function formatChartTeeth(teeth: readonly number[]): string {
  const unique = permanentTeeth(teeth);
  if (unique.length === 0) return '';
  if (unique.length === 1) return String(unique[0]);
  const contiguous = unique.every((tooth, index) => index === 0 || tooth === unique[index - 1] + 1);
  if (contiguous) return `${unique[0]}-${unique[unique.length - 1]}`;
  return unique.join(' ');
}

const GRADE_REQUIRED = 'Choose the grade.';

export type ChartQuickLine = { line: string } | { reason: string };

function upperArch(tooth: number): boolean {
  return tooth <= 16;
}

function spanToothText(teeth: readonly number[]): { text: string } | { reason: string } {
  if (teeth.length < 2) return { reason: BRIDGE_MESSAGES.needsSpan };
  const lo = teeth[0];
  const hi = teeth[teeth.length - 1];
  if (lo === undefined || hi === undefined) return { reason: BRIDGE_MESSAGES.needsSpan };
  if (upperArch(lo) !== upperArch(hi)) return { reason: BRIDGE_MESSAGES.oneArch };
  if (hi - lo < 2) return { reason: BRIDGE_MESSAGES.needsPontic };
  const gapped =
    teeth.length > 2 &&
    teeth.some((tooth, index) => {
      const previous = teeth[index - 1];
      return index > 0 && previous !== undefined && tooth !== previous + 1;
    });
  if (gapped) return { reason: BRIDGE_MESSAGES.takesSpan };
  return { text: `${lo}-${hi}` };
}

export function chartQuickLine(route: string, teeth: readonly number[], surfaces: string, grade = ''): ChartQuickLine {
  const leaf = chartLeaves[route];
  if (leaf === undefined) return { reason: NOT_A_RECORD };
  const listed = permanentTeeth(teeth);
  if (listed.length === 0 && leaf.template.includes('{teeth}')) return { reason: TOOTH_REQUIRED };
  let toothText = formatChartTeeth(listed);
  if (leaf.span) {
    const span = spanToothText(listed);
    if ('reason' in span) return span;
    toothText = span.text;
  }
  const surfaceText = surfaces.replace(/\s+/g, '').toLowerCase();
  if (leaf.surfaces && surfaceText === '') return { reason: SURFACES_REQUIRED };
  if (leaf.grade !== null && grade === '') return { reason: GRADE_REQUIRED };
  return {
    line: leaf.template.replaceAll('{teeth}', toothText).replaceAll('{surfaces}', surfaceText).replaceAll('{grade}', grade),
  };
}

export function chartTargets(route: string, teeth: readonly number[]): string[] {
  const leaf = chartLeaves[route];
  if (leaf === undefined) return [];
  const steps: string[] = [];
  if (leaf.surfaces) steps.push('surfaces');
  if (leaf.grade !== null) steps.push('grade');
  if (leaf.template.includes('{teeth}') && permanentTeeth(teeth).length === 0) steps.push('tooth');
  return steps;
}

export function canonicalSurfaces(picked: readonly string[]): string {
  const chosen = new Set(picked.map((item) => item.toUpperCase()));
  return SURFACE_ORDER.filter((item) => chosen.has(item)).join('');
}

export function chartMenuSteps(route: string, teeth: readonly number[]): string[] {
  const labels: string[] = [];
  const parts = route.split('.').slice(1);
  let id = RECORD;
  for (const part of parts) {
    id = `${id}.${part}`;
    const entry = chartRegistry[id];
    if (entry !== undefined) labels.push(entry.label);
  }
  for (const target of chartTargets(route, teeth)) {
    if (target === 'surfaces') labels.push('Surfaces');
    if (target === 'tooth') labels.push('Tooth');
    if (target === 'grade') labels.push(chartLeaves[route]?.grade ?? 'Grade');
  }
  return labels;
}


