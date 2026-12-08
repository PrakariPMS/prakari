export type ProductionProgress = {
  scheduled: number;
  goal: number;
  percent: number;
  fillPercent: number;
};

export function productionProgress(scheduledCents: number, goalCents: number): ProductionProgress {
  if (goalCents <= 0 || scheduledCents <= 0) {
    return { scheduled: scheduledCents, goal: goalCents, percent: 0, fillPercent: 0 };
  }
  const exact = (scheduledCents / goalCents) * 100;
  return {
    scheduled: scheduledCents,
    goal: goalCents,
    percent: Math.round(exact),
    fillPercent: Math.min(100, Math.max(0, exact)),
  };
}
