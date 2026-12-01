export interface VisitProviderSegment {
  role: string;
  provider_id: string;
  provider_name: string;
}

export interface VisitForProvider {
  chart_id: string;
  provider_segments: VisitProviderSegment[];
}

export interface ChartProvider {
  id: string;
  name: string;
}

const NONE: ChartProvider = { id: '', name: '' };

export const NO_PROVIDER_MESSAGE =
  "No provider to record this under; open the chart from today's visit";

export interface SignedInProvider {
  id: string;
  name: string;
}

export type ResolvedChartProvider = {
  provider: ChartProvider | null;
  error: string;
};

export function providerOnChart(visits: VisitForProvider[], chartId: string): ChartProvider {
  const visit = visits.find((item) => item.chart_id === chartId);
  const segment =
    visit?.provider_segments.find((item) => item.role === 'dentist') ?? visit?.provider_segments[0];
  if (!segment) return NONE;
  return { id: segment.provider_id, name: segment.provider_name };
}

export function resolveChartProvider(
  visits: VisitForProvider[],
  chartId: string,
  signedIn: SignedInProvider | null,
): ResolvedChartProvider {
  const onVisit = providerOnChart(visits, chartId);
  if (onVisit.id !== '') return { provider: onVisit, error: '' };
  if (signedIn !== null && signedIn.id !== '') return { provider: signedIn, error: '' };
  return { provider: null, error: NO_PROVIDER_MESSAGE };
}
