import type {
  AssignStaffTaskRequest,
  CancelStaffTaskRequest,
  CompleteStaffTaskRequest,
  CreateStaffTaskRequest,
  PeopleMatchPayload,
  ReopenStaffTaskRequest,
  SnoozeStaffTaskRequest,
  StaffPayload,
  StaffTaskDetailPayload,
  StaffTaskPayload,
  TaskPriorityPayload,
} from '../api/types.ts';
import type { MenuSurface } from './controller.ts';
import type { CurrentPatient, SelectOption } from './model.ts';

export class TaskFlowStopped extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'TaskFlowStopped';
  }
}

const SCOPE_CURRENT = 'current';
const SCOPE_FIND = 'find';
const SCOPE_OFFICE = 'office';
const ASSIGN_ME = 'me';
const ASSIGN_UNASSIGNED = 'unassigned';
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

export type NewTaskFlow = {
  officeId: string;
  currentUserId: string;
  currentUserName: string;
  currentPatient: CurrentPatient | null;
  menu: Pick<MenuSurface, 'select' | 'input' | 'wait'>;
  staff: () => Promise<readonly StaffPayload[]>;
  findPeople: (query: string, limit: number) => Promise<readonly PeopleMatchPayload[]>;
  create: (body: CreateStaffTaskRequest) => Promise<StaffTaskDetailPayload>;
  newKey: () => string;
};

export type ReassignTaskFlow = {
  task: StaffTaskPayload;
  menu: Pick<MenuSurface, 'select' | 'wait'>;
  staff: () => Promise<readonly StaffPayload[]>;
  assign: (taskId: string, body: AssignStaffTaskRequest) => Promise<StaffTaskDetailPayload>;
  newKey: () => string;
};

export type SnoozeTaskFlow = {
  task: StaffTaskPayload;
  defaultDate: string;
  menu: Pick<MenuSurface, 'input' | 'wait'>;
  snooze: (taskId: string, body: SnoozeStaffTaskRequest) => Promise<StaffTaskDetailPayload>;
  newKey: () => string;
};

export type CompleteTaskFlow = {
  task: StaffTaskPayload;
  menu: Pick<MenuSurface, 'input' | 'wait'>;
  complete: (taskId: string, body: CompleteStaffTaskRequest) => Promise<StaffTaskDetailPayload>;
  newKey: () => string;
};

export type ReopenTaskFlow = {
  task: StaffTaskPayload;
  menu: Pick<MenuSurface, 'input' | 'wait'>;
  reopen: (taskId: string, body: ReopenStaffTaskRequest) => Promise<StaffTaskDetailPayload>;
  newKey: () => string;
};

export type CancelTaskFlow = {
  task: StaffTaskPayload;
  menu: Pick<MenuSurface, 'input' | 'wait'>;
  cancel: (taskId: string, body: CancelStaffTaskRequest) => Promise<StaffTaskDetailPayload>;
  newKey: () => string;
};

async function chooseOne(
  menu: Pick<MenuSurface, 'select'>,
  prompt: string,
  options: readonly SelectOption[],
): Promise<string> {
  const picked = await menu.select(options, { prompt });
  if (typeof picked !== 'string') throw new TaskFlowStopped('Choose one option.');
  return picked;
}

function parseOptionalDate(raw: string, label: string): string | null {
  const trimmed = raw.trim();
  if (trimmed === '') return null;
  if (!ISO_DATE.test(trimmed)) {
    throw new TaskFlowStopped(`Enter ${label} as YYYY-MM-DD.`);
  }
  return trimmed;
}

function buildStaffOptions(staff: readonly StaffPayload[], meId?: string, meName?: string): SelectOption[] {
  const options: SelectOption[] = [];
  if (meId && meName) {
    options.push({ id: ASSIGN_ME, key: 'm', glyph: 'user', label: `${meName} (me)` });
  }
  options.push({ id: ASSIGN_UNASSIGNED, key: 'u', glyph: 'x', label: 'Unassigned' });
  let digit = 1;
  for (const person of staff) {
    if (meId && person.id === meId) continue;
    const key = digit <= 9 ? String(digit) : undefined;
    digit += 1;
    options.push({ id: person.id, key, glyph: 'user', label: person.name });
  }
  return options;
}

export async function runNewTask(flow: NewTaskFlow): Promise<StaffTaskDetailPayload> {
  let patientId: string | null = null;
  const scopeOptions: SelectOption[] = [];
  if (flow.currentPatient !== null) {
    scopeOptions.push({
      id: SCOPE_CURRENT,
      key: 'c',
      glyph: 'user',
      label: `Current patient (${flow.currentPatient.name})`,
    });
  }
  scopeOptions.push({ id: SCOPE_FIND, key: 'p', glyph: 'search', label: 'Pick a patient…' });
  scopeOptions.push({ id: SCOPE_OFFICE, key: 'o', glyph: 'rows', label: 'Office task (no patient)' });

  const scope = await chooseOne(flow.menu, 'New task · Link to', scopeOptions);
  if (scope === SCOPE_CURRENT && flow.currentPatient !== null) {
    patientId = flow.currentPatient.patientId;
  } else if (scope === SCOPE_FIND) {
    const query = await flow.menu.input('New task · Patient name or chart #');
    const trimmedQuery = query.trim();
    if (trimmedQuery === '') throw new TaskFlowStopped('Enter a patient name to search.');
    const hits = await flow.menu.wait(flow.findPeople(trimmedQuery, 9));
    if (hits.length === 0) throw new TaskFlowStopped('No matching patient found.');
    const picked = await chooseOne(
      flow.menu,
      'New task · Pick patient',
      hits.map((hit, index) => ({
        id: hit.patient_id,
        key: index < 9 ? String(index + 1) : undefined,
        glyph: 'user',
        label: hit.display_name,
        description: hit.chart_number ?? undefined,
      })),
    );
    patientId = picked;
  }

  const rawTitle = await flow.menu.input('New task · Title');
  const title = rawTitle.trim();
  if (title === '') throw new TaskFlowStopped('Enter a task title.');

  const priority = (await chooseOne(flow.menu, 'New task · Priority', [
    { id: 'urgent', key: 'u', glyph: 'flag', label: 'Urgent' },
    { id: 'important', key: 'i', glyph: 'check', label: 'Important' },
    { id: 'fyi', key: 'f', glyph: 'rows', label: 'FYI' },
  ])) as TaskPriorityPayload;

  const staffList = await flow.menu.wait(flow.staff());
  const assignee = await chooseOne(
    flow.menu,
    'New task · Assign to',
    buildStaffOptions(staffList, flow.currentUserId, flow.currentUserName),
  );
  const assignedUserId =
    assignee === ASSIGN_ME
      ? flow.currentUserId
      : assignee === ASSIGN_UNASSIGNED
        ? null
        : assignee;

  const rawDue = await flow.menu.input('New task · Due date (YYYY-MM-DD, Enter to skip)');
  const dueOn = parseOptionalDate(rawDue, 'due date');

  const rawNotes = await flow.menu.input('New task · Notes (Enter to skip)');
  const notes = rawNotes.trim() === '' ? null : rawNotes.trim();

  return flow.menu.wait(
    flow.create({
      idempotency_key: flow.newKey(),
      office_id: flow.officeId,
      patient_id: patientId,
      entity_kind: patientId !== null ? 'patient' : 'none',
      entity_id: patientId,
      title,
      notes,
      priority,
      assigned_user_id: assignedUserId,
      assigned_role_id: null,
      due_on: dueOn,
    }),
  );
}

export async function runReassignTask(flow: ReassignTaskFlow): Promise<StaffTaskDetailPayload> {
  const staffList = await flow.menu.wait(flow.staff());
  const picked = await chooseOne(
    flow.menu,
    `Reassign · ${flow.task.title}`,
    buildStaffOptions(staffList),
  );
  const assignedUserId = picked === ASSIGN_UNASSIGNED ? null : picked;
  return flow.menu.wait(
    flow.assign(flow.task.id, {
      idempotency_key: flow.newKey(),
      assigned_user_id: assignedUserId,
      assigned_role_id: null,
    }),
  );
}

export async function runSnoozeTask(flow: SnoozeTaskFlow): Promise<StaffTaskDetailPayload> {
  const rawDate = await flow.menu.input(
    `Snooze until (YYYY-MM-DD, Enter for ${flow.defaultDate})`,
  );
  const snoozedUntil =
    rawDate.trim() === '' ? flow.defaultDate : parseOptionalDate(rawDate, 'snooze date');
  if (snoozedUntil === null) throw new TaskFlowStopped('Enter a snooze date as YYYY-MM-DD.');
  const rawNote = await flow.menu.input('Snooze note (Enter to skip)');
  const note = rawNote.trim() === '' ? null : rawNote.trim();
  return flow.menu.wait(
    flow.snooze(flow.task.id, {
      idempotency_key: flow.newKey(),
      snoozed_until: snoozedUntil,
      note,
    }),
  );
}

export async function runCompleteTask(flow: CompleteTaskFlow): Promise<StaffTaskDetailPayload> {
  const rawNote = await flow.menu.input('Completion note (Enter to skip)');
  const completionNote = rawNote.trim() === '' ? null : rawNote.trim();
  return flow.menu.wait(
    flow.complete(flow.task.id, {
      idempotency_key: flow.newKey(),
      completion_note: completionNote,
    }),
  );
}

export async function runReopenTask(flow: ReopenTaskFlow): Promise<StaffTaskDetailPayload> {
  const rawNote = await flow.menu.input('Reopen note (Enter to skip)');
  const note = rawNote.trim() === '' ? null : rawNote.trim();
  return flow.menu.wait(
    flow.reopen(flow.task.id, {
      idempotency_key: flow.newKey(),
      note,
    }),
  );
}

export async function runCancelTask(flow: CancelTaskFlow): Promise<StaffTaskDetailPayload> {
  const rawReason = await flow.menu.input('Reason for cancelling task');
  const reason = rawReason.trim();
  if (reason === '') throw new TaskFlowStopped('Enter a reason for cancelling this task.');
  return flow.menu.wait(
    flow.cancel(flow.task.id, {
      idempotency_key: flow.newKey(),
      reason,
    }),
  );
}
