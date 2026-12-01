export type RailCardId = 'history' | 'plan' | 'perio' | 'glance' | 'prescriptions';

export type ChartRoleProfile = 'dentist' | 'hygienist' | 'coordinator' | 'front_desk';

export function chartRoleProfile(held: readonly string[]): ChartRoleProfile {
  const has = (permission: string) => held.includes(permission);
  if (!has('chart.record')) {
    return has('plan.write') ? 'coordinator' : 'front_desk';
  }
  if (!has('plan.write') && !has('chart.correct_any') && has('note.sign')) {
    return 'hygienist';
  }
  return 'dentist';
}

const RAIL_ORDER_BY_PROFILE: Readonly<Record<ChartRoleProfile, readonly RailCardId[]>> = {
  dentist: ['history', 'plan', 'perio', 'glance', 'prescriptions'],
  hygienist: ['history', 'perio', 'plan', 'glance', 'prescriptions'],
  coordinator: ['plan', 'glance', 'history', 'perio', 'prescriptions'],
  front_desk: ['glance', 'plan', 'history', 'perio', 'prescriptions'],
};

export function railOrderFor(held: readonly string[]): readonly RailCardId[] {
  return RAIL_ORDER_BY_PROFILE[chartRoleProfile(held)];
}
