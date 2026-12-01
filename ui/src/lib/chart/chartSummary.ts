import type { ChartSummaryPayload } from '../api/types.ts';

const SIGNED_OUT = 401;

function statusOf(error: unknown): number | null {
  if (typeof error !== 'object' || error === null) return null;
  const status = (error as { status?: unknown }).status;
  return typeof status === 'number' ? status : null;
}

export async function summaryOrNull(read: () => Promise<ChartSummaryPayload>): Promise<ChartSummaryPayload | null> {
  try {
    return await read();
  } catch (error: unknown) {
    if (statusOf(error) === SIGNED_OUT) throw error;
    return null;
  }
}
