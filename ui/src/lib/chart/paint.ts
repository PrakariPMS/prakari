export type Shade = 'dark' | 'light' | 'base';

export type Dash = '4 2' | '1 2' | 'none';

const DARK = new Set(['amalgam', 'gold']);

const LIGHT = new Set([
  'composite',
  'porcelain_ceramic',
  'porcelain_fused_to_metal',
  'glass_ionomer',
]);

export function shadeFor(material: string | null | undefined): Shade {
  if (material !== null && material !== undefined && DARK.has(material)) return 'dark';
  if (material !== null && material !== undefined && LIGHT.has(material)) return 'light';
  return 'base';
}

export function dashFor(legend: string): Dash {
  if (legend === 'planned') return '4 2';
  if (legend === 'condition') return '1 2';
  return 'none';
}
