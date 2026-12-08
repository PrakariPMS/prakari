import type { CoreCommandPayload, SummaryPlanItemPayload, SummaryPlanPhasePayload } from '../api/types.ts';
import { dollars } from '../chart/banner.ts';
import { entryDateOf } from '../chart/entryDate.ts';
import { itemName, itemPrice, itemText, phaseHeading } from '../chart/planCard.ts';
import { shortDate } from '../time.ts';
import { MenuCancel } from './controller.ts';
import type { SelectOption } from './model.ts';
import { ask, confirm, NoteRefused, type NoteFlow } from './notes.ts';

export class PlanRefused extends NoteRefused {
  constructor(message: string) {
    super(message);
    this.name = 'PlanRefused';
  }
}

export type PlanFlow = {
  menu: NoteFlow['menu'];
  readItems(deciding?: readonly string[]): Promise<readonly SummaryPlanItemPayload[]>;
  readPhases(): Promise<readonly SummaryPlanPhasePayload[]>;
  post(commands: CoreCommandPayload[], notice: string): Promise<void>;
  patientName: string;
};

export const PROMPT_PICK_TO_ACCEPT = 'Item to accept';
export const PROMPT_PICK_TO_DECLINE = 'Item to decline';
export const PROMPT_ACCEPT = 'Accept';
export const PROMPT_DECLINE = 'Decline';
export const PROMPT_DECLINE_REASON = 'Reason';
export const PROMPT_FOLLOW_UP = 'Follow up';
export const NOTHING_TO_ACCEPT = 'No plan item can be accepted.';
export const NOTHING_TO_DECLINE = 'No plan item can be declined.';
export const NOTHING_TO_REFER = 'No plan item can be referred.';
export const PROMPT_PICK_TO_REFER = 'Item to refer';
export const PROMPT_REFER = 'Refer';
export const FOLLOW_UP_REFUSAL = 'Enter the follow-up date as YYYY-MM-DD.';
export const NOTHING_TO_DATE = 'This chart has no plan phase to set a target date for.';
export const PROMPT_PICK_PHASE = 'Phase for target date';
export const PROMPT_PHASE_TARGET = 'Target date (Enter to clear)';
export const PROMPT_PHASE_DATE = 'Phase date';
export const TARGET_DATE_REFUSAL = 'Enter the target date as YYYY-MM-DD.';
export const NOTHING_TO_OFFER = 'Fewer than two proposed plan items can be offered as alternatives.';
export const PROMPT_PICK_OPTIONS = 'Items to offer as alternatives';
export const PROMPT_OFFER = 'Alternatives';
export const OPTIONS_REFUSAL = 'Choose at least two items to offer as alternatives.';

const ALL = 'all';
const PHASE_PREFIX = 'phase:';
const OPTION_KEYS = 9;
const DECLINED_DECISION = 'declined';

type PhaseGroup = {
  phase: number;
  items: SummaryPlanItemPayload[];
};

type Picked =
  | { kind: 'item'; items: [SummaryPlanItemPayload] }
  | { kind: 'phase'; phase: number; items: SummaryPlanItemPayload[] }
  | { kind: 'all'; items: SummaryPlanItemPayload[] };

type PricedPick = { picked: Picked; othersCents: number; declined: SummaryPlanItemPayload[] };

function offered(items: readonly SummaryPlanItemPayload[], action: 'accept' | 'decline'): SummaryPlanItemPayload[] {
  return items.filter((item) => item.allowed_actions.includes(action));
}

function phaseGroups(items: readonly SummaryPlanItemPayload[]): PhaseGroup[] {
  const byPhase = new Map<number, SummaryPlanItemPayload[]>();
  for (const item of items) {
    const group = byPhase.get(item.phase);
    if (group === undefined) byPhase.set(item.phase, [item]);
    else group.push(item);
  }
  return [...byPhase.entries()]
    .sort(([left], [right]) => left - right)
    .map(([phase, group]) => ({ phase, items: group }));
}

function feeTotal(items: readonly SummaryPlanItemPayload[]): number {
  return items.reduce((sum, item) => sum + (item.fee_cents ?? 0), 0);
}

function itemCount(count: number): string {
  return `${count} ${count === 1 ? 'item' : 'items'}`;
}

function options(items: readonly SummaryPlanItemPayload[], withBatches: boolean): SelectOption[] {
  const rows: SelectOption[] = items.map((item, index) => ({
    id: item.plan_item_id,
    label: itemText(item),
    key: index < OPTION_KEYS ? String(index + 1) : undefined,
    glyph: 'rows',
  }));
  if (!withBatches) return rows;
  const counted = items.filter((item) => item.counted);
  const groups = phaseGroups(counted);
  if (groups.length >= 2 || groups.some((group) => group.items.length >= 2)) {
    for (const group of groups) {
      rows.push({
        id: `${PHASE_PREFIX}${group.phase}`,
        label: `Phase ${group.phase} · ${itemCount(group.items.length)} · ${dollars(feeTotal(group.items))}`,
        glyph: 'rows',
      });
    }
  }
  if (counted.length > 1) rows.push({ id: ALL, label: `All ${counted.length} items`, key: 'a', glyph: 'check' });
  return rows;
}

function resolvePick(items: readonly SummaryPlanItemPayload[], chosen: string): Picked | null {
  const counted = items.filter((item) => item.counted);
  if (chosen === ALL) return counted.length === 0 ? null : { kind: 'all', items: counted };
  if (chosen.startsWith(PHASE_PREFIX)) {
    const phase = Number(chosen.slice(PHASE_PREFIX.length));
    const group = counted.filter((item) => item.phase === phase);
    return group.length === 0 ? null : { kind: 'phase', phase, items: group };
  }
  const found = items.find((item) => item.plan_item_id === chosen);
  return found === undefined ? null : { kind: 'item', items: [found] };
}

function withItems(picked: Picked, items: SummaryPlanItemPayload[]): Picked | null {
  const [first] = items;
  if (first === undefined) return null;
  return picked.kind === 'item' ? { kind: 'item', items: [first] } : { ...picked, items };
}

function isOpen(item: SummaryPlanItemPayload): boolean {
  return item.completed_on === null && item.decision?.decision !== DECLINED_DECISION && !item.allowed_actions.includes('unrefer');
}

function othersChange(
  before: readonly SummaryPlanItemPayload[],
  after: readonly SummaryPlanItemPayload[],
  decided: readonly SummaryPlanItemPayload[],
): number {
  const decidedIds = new Set(decided.map((item) => item.plan_item_id));
  let change = 0;
  for (const now of after.filter((item) => !decidedIds.has(item.plan_item_id) && isOpen(item))) {
    const was = before.find((item) => item.plan_item_id === now.plan_item_id);
    if (was === undefined) continue;
    if (was.estimate_basis === null || now.estimate_basis === null) return 0;
    change += (now.estimate?.patient_cents ?? 0) - (was.estimate?.patient_cents ?? 0);
  }
  return change;
}

async function pricedPick(
  flow: PlanFlow,
  before: readonly SummaryPlanItemPayload[],
  offeredItems: readonly SummaryPlanItemPayload[],
  chosen: string,
): Promise<PricedPick> {
  const picked = resolvePick(offeredItems, chosen);
  if (picked === null) throw new MenuCancel();
  const fresh = await flow.menu.wait(flow.readItems(picked.items.map((item) => item.plan_item_id)));
  const repriced = withItems(
    picked,
    picked.items.flatMap((item) => fresh.filter((candidate) => candidate.plan_item_id === item.plan_item_id)),
  );
  if (repriced === null) throw new MenuCancel();
  return {
    picked: repriced,
    othersCents: othersChange(before, fresh, repriced.items),
    declined: otherOptions(before, repriced.items),
  };
}

function groupOf(item: SummaryPlanItemPayload): string {
  return item.alternative_to ?? item.plan_item_id;
}

function otherOptions(
  items: readonly SummaryPlanItemPayload[],
  picked: readonly SummaryPlanItemPayload[],
): SummaryPlanItemPayload[] {
  const chosen = new Set(picked.map((item) => item.plan_item_id));
  const groups = new Set(picked.map(groupOf));
  return items.filter((item) => !chosen.has(item.plan_item_id) && groups.has(groupOf(item)) && isOpen(item));
}

function nameList(items: readonly SummaryPlanItemPayload[]): string {
  const names = items.map(itemName);
  const last = names.pop();
  return names.length === 0 ? (last ?? '') : `${names.join(', ')} and ${last}`;
}

function declinesClause(verb: 'Accept' | 'Decline', declined: readonly SummaryPlanItemPayload[]): string {
  return verb === 'Accept' && declined.length > 0 ? ` Declines ${nameList(declined)}.` : '';
}

function priced(item: SummaryPlanItemPayload): string {
  const parts = itemPrice(item).parts;
  return parts.length === 0 ? '' : ` (${parts.join(', ')})`;
}

function portionClause(items: readonly SummaryPlanItemPayload[]): string {
  const estimated = items.flatMap((item) => (item.estimate === null ? [] : [item.estimate.patient_cents]));
  return estimated.length === 0 ? '' : `, patient ${dollars(estimated.reduce((sum, cents) => sum + cents, 0))}`;
}

function total(items: readonly SummaryPlanItemPayload[]): string {
  return ` (${dollars(feeTotal(items))}${portionClause(items)})`;
}

function phaseSummary(items: readonly SummaryPlanItemPayload[]): string {
  return ` (${itemCount(items.length)}, ${dollars(feeTotal(items))}${portionClause(items)})`;
}

function othersClause(cents: number): string {
  if (cents === 0) return '';
  return ` Other items ${cents > 0 ? 'rise' : 'fall'} by ${dollars(Math.abs(cents))}.`;
}

function confirmSentence(
  verb: 'Accept' | 'Decline',
  { picked, othersCents, declined }: PricedPick,
  patientName: string,
): string {
  const others = `${othersClause(othersCents)}${declinesClause(verb, declined)}`;
  if (picked.kind === 'item') return `${verb} ${itemName(picked.items[0])}${priced(picked.items[0])} for ${patientName}?${others}`;
  if (picked.kind === 'phase') return `${verb} Phase ${picked.phase}${phaseSummary(picked.items)} for ${patientName}?${others}`;
  return `${verb} ${picked.items.length} items${total(picked.items)} for ${patientName}?${others}`;
}

function noticeText(verb: 'Accepted' | 'Declined', picked: Picked, patientName: string): string {
  if (picked.kind === 'item') return `${verb} ${itemName(picked.items[0])} for ${patientName}`;
  if (picked.kind === 'phase') return `${verb} Phase ${picked.phase} (${itemCount(picked.items.length)}) for ${patientName}`;
  return `${verb} ${picked.items.length} items for ${patientName}`;
}

function shownFigures(item: SummaryPlanItemPayload): { expected_fee_cents?: number; expected_patient_cents?: number } {
  return {
    ...(item.fee_cents === null ? {} : { expected_fee_cents: item.fee_cents }),
    ...(item.estimate === null ? {} : { expected_patient_cents: item.estimate.patient_cents }),
  };
}

export async function runAcceptItems(flow: PlanFlow): Promise<void> {
  const before = await flow.menu.wait(flow.readItems());
  const items = offered(before, 'accept');
  if (items.length === 0) throw new PlanRefused(NOTHING_TO_ACCEPT);
  const chosen = await ask(flow, options(items, true), PROMPT_PICK_TO_ACCEPT);
  const pricedChoice = await pricedPick(flow, before, items, chosen);
  const { picked } = pricedChoice;
  await confirm(flow, PROMPT_ACCEPT, confirmSentence('Accept', pricedChoice, flow.patientName));
  await flow.post(
    picked.items.map((item) => ({ command: 'accept_plan_item', plan_item_id: item.plan_item_id, ...shownFigures(item) })),
    noticeText('Accepted', picked, flow.patientName),
  );
}

export async function runDeclineItem(flow: PlanFlow): Promise<void> {
  const before = await flow.menu.wait(flow.readItems());
  const items = offered(before, 'decline');
  if (items.length === 0) throw new PlanRefused(NOTHING_TO_DECLINE);
  const chosen = await ask(flow, options(items, true), PROMPT_PICK_TO_DECLINE);
  const pricedChoice = await pricedPick(flow, before, items, chosen);
  const { picked } = pricedChoice;
  const reason = (await flow.menu.input(PROMPT_DECLINE_REASON)).trim();
  const followText = (await flow.menu.input(PROMPT_FOLLOW_UP)).trim();
  const followUp = followText === '' ? null : entryDateOf(followText);
  if (followText !== '' && followUp === null) throw new PlanRefused(FOLLOW_UP_REFUSAL);
  await confirm(flow, PROMPT_DECLINE, confirmSentence('Decline', pricedChoice, flow.patientName));
  const commands: CoreCommandPayload[] = picked.items.map((item) => {
    const command: CoreCommandPayload = { command: 'decline_plan_item', plan_item_id: item.plan_item_id, ...shownFigures(item) };
    if (reason !== '') command.reason = reason;
    if (followUp !== null) command.follow_up_on = followUp;
    return command;
  });
  await flow.post(commands, noticeText('Declined', picked, flow.patientName));
}

function referredValue(item: SummaryPlanItemPayload): boolean | undefined {
  if (item.allowed_actions.includes('unrefer')) return false;
  if (item.allowed_actions.includes('refer')) return true;
  return undefined;
}

export async function runReferItem(flow: PlanFlow): Promise<void> {
  const items = (await flow.menu.wait(flow.readItems())).filter((item) => referredValue(item) !== undefined);
  if (items.length === 0) throw new PlanRefused(NOTHING_TO_REFER);
  const chosen = await ask(flow, options(items, false), PROMPT_PICK_TO_REFER);
  const item = items.find((candidate) => candidate.plan_item_id === chosen);
  if (item === undefined) throw new MenuCancel();
  const marking = referredValue(item) === true;
  const sentence = marking
    ? `Mark ${itemName(item)}${priced(item)} referred for ${flow.patientName}?`
    : `Clear the referred mark on ${itemName(item)}${priced(item)} for ${flow.patientName}?`;
  await confirm(flow, PROMPT_REFER, sentence);
  const notice = marking
    ? `Marked ${itemName(item)} referred for ${flow.patientName}`
    : `Cleared the referred mark on ${itemName(item)} for ${flow.patientName}`;
  await flow.post([{ command: 'set_plan_item_referred', plan_item_id: item.plan_item_id, referred: marking }], notice);
}

export async function runPhaseTarget(flow: PlanFlow): Promise<void> {
  const phases = await flow.menu.wait(flow.readPhases());
  if (phases.length === 0) throw new PlanRefused(NOTHING_TO_DATE);
  const rows: SelectOption[] = phases.map((phase) => ({
    id: String(phase.phase),
    label: phaseHeading(phase),
    key: phase.phase <= OPTION_KEYS ? String(phase.phase) : undefined,
    glyph: 'calendar',
  }));
  const chosen = await ask(flow, rows, PROMPT_PICK_PHASE);
  const phase = phases.find((candidate) => String(candidate.phase) === chosen);
  if (phase === undefined) throw new MenuCancel();
  const text = (await flow.menu.input(PROMPT_PHASE_TARGET)).trim();
  const target = text === '' ? null : entryDateOf(text);
  if (text !== '' && target === null) throw new PlanRefused(TARGET_DATE_REFUSAL);
  const named = `the phase ${phase.phase} target`;
  if (target === null) {
    await confirm(flow, PROMPT_PHASE_DATE, `Clear ${named} for ${flow.patientName}?`);
    await flow.post([{ command: 'set_plan_phase_target', phase: phase.phase }], `Cleared ${named} for ${flow.patientName}`);
    return;
  }
  await confirm(flow, PROMPT_PHASE_DATE, `Set ${named} to ${shortDate(target)} for ${flow.patientName}?`);
  await flow.post(
    [{ command: 'set_plan_phase_target', phase: phase.phase, target_on: target }],
    `Set ${named} to ${shortDate(target)} for ${flow.patientName}`,
  );
}

function offerable(items: readonly SummaryPlanItemPayload[]): SummaryPlanItemPayload[] {
  const leads = new Set(items.flatMap((item) => (item.alternative_to === null ? [] : [item.alternative_to])));
  return items.filter(
    (item) => isOpen(item) && item.decision === null && item.alternative_to === null && !leads.has(item.plan_item_id),
  );
}

export async function runOfferAlternatives(flow: PlanFlow): Promise<void> {
  const items = offerable(await flow.menu.wait(flow.readItems()));
  if (items.length < 2) throw new PlanRefused(NOTHING_TO_OFFER);
  const picked = await flow.menu.select(options(items, false), { multiple: true, prompt: PROMPT_PICK_OPTIONS });
  const chosen = new Set(typeof picked === 'string' ? [picked] : picked);
  const offered = items.filter((item) => chosen.has(item.plan_item_id));
  if (offered.length < 2) throw new PlanRefused(OPTIONS_REFUSAL);
  const notes: string[] = [];
  for (const item of offered) {
    notes.push((await flow.menu.input(`Expected longevity of ${itemName(item)} (Enter to skip)`)).trim());
  }
  const named = nameList(offered);
  await confirm(flow, PROMPT_OFFER, `Offer ${named} as alternatives for ${flow.patientName}?`);
  await flow.post(
    [
      {
        command: 'link_plan_alternatives',
        item_ids: offered.map((item) => item.plan_item_id),
        longevity_notes: notes.map((note) => (note === '' ? null : note)),
      },
    ],
    `Offered ${named} as alternatives for ${flow.patientName}`,
  );
}
