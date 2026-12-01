import type { CodeInfo, CodeLookup, CodeShape, ProcedureKey, TreatmentArea } from './quickLine.ts';

export type ProphyDentition = 'child' | 'adult';

export interface CatalogCode {
  id: string;
  code: string;
  label: string;
  treatmentArea: string | null;
  surfaceCount: number | null;
  chartEffect: string | null;
}

const CHILD_PROPHY_MAX_AGE = 14;

type DateParts = { year: number; month: number; day: number };

function dateParts(text: string): DateParts | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (match === null) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (!Number.isInteger(year) || month < 1 || month > 12 || day < 1 || day > 31) return null;
  return { year, month, day };
}

export function prophyDentition(
  showPrimaryTeeth: boolean,
  birthDate: string | null,
  today: string,
): ProphyDentition {
  if (showPrimaryTeeth) return 'child';
  if (birthDate === null) return 'adult';
  const birth = dateParts(birthDate);
  const now = dateParts(today);
  if (birth === null || now === null) return 'adult';
  let age = now.year - birth.year;
  if (now.month < birth.month || (now.month === birth.month && now.day < birth.day)) age -= 1;
  return age < CHILD_PROPHY_MAX_AGE ? 'child' : 'adult';
}

const EFFECT_FOR_KEY: Record<ProcedureKey, string | null> = {
  resin: 'restoration',
  amalgam: 'restoration',
  crown: 'crown',
  root_canal: 'root_canal',
  extraction: 'extraction',
  sealant: 'sealant',
  implant: 'implant',
  bridge_retainer: 'bridge_retainer',
  bridge_pontic: 'pontic',
  scaling: null,
  prophy: null,
  perio_maintenance: null,
};

const AREAS = new Set<string>([
  'none',
  'mouth',
  'arch',
  'quadrant',
  'sextant',
  'tooth',
  'tooth_range',
  'surface',
]);

function treatmentArea(value: string | null): TreatmentArea | null {
  if (value !== null && AREAS.has(value)) return value as TreatmentArea;
  return null;
}

function info(code: CatalogCode): CodeInfo {
  return {
    id: code.id,
    label: code.label,
    treatmentArea: treatmentArea(code.treatmentArea),
    surfaceCount: code.surfaceCount,
  };
}

function names(code: CatalogCode, key: ProcedureKey): boolean {
  const text = `${code.code} ${code.label}`.toLowerCase();
  if (key === 'resin') return text.includes('resin') || text.includes('composite');
  if (key === 'amalgam') return text.includes('amalgam');
  if (key === 'scaling') return text.includes('scaling') || text.includes('srp');
  if (key === 'prophy') return text.includes('prophy') || text.includes('d1110') || text.includes('d1120');
  if (key === 'perio_maintenance') return text.includes('d4910') || text.includes('periodontal maintenance');
  return false;
}

function isChildProphy(code: CatalogCode): boolean {
  const text = `${code.code} ${code.label}`.toLowerCase();
  return text.includes('child') || text.includes('d1120');
}

function isAdultProphy(code: CatalogCode): boolean {
  const text = `${code.code} ${code.label}`.toLowerCase();
  return text.includes('adult') || text.includes('d1110');
}

function prophyPool(codes: readonly CatalogCode[], dentition: ProphyDentition): CatalogCode[] {
  const pool = codes.filter((code) => names(code, 'prophy'));
  if (dentition === 'child') {
    const child = pool.filter(isChildProphy);
    return child.length > 0 ? child : pool;
  }
  const adult = pool.filter(isAdultProphy);
  if (adult.length > 0) return adult;
  const nonChild = pool.filter((code) => !isChildProphy(code));
  return nonChild.length > 0 ? nonChild : pool;
}

function pick(pool: CatalogCode[], shape: CodeShape): CodeInfo | null {
  if (pool.length === 0) return null;
  const exact = pool.filter((code) => code.surfaceCount === shape.surfaceCount);
  return info((exact.length > 0 ? exact : pool)[0]);
}

export function codeLookup(codes: readonly CatalogCode[], dentition: ProphyDentition = 'adult'): CodeLookup {
  return {
    forKey(key, shape) {
      if (key === 'prophy') return pick(prophyPool(codes, dentition), shape);
      const effect = EFFECT_FOR_KEY[key];
      if (effect === null) return pick(codes.filter((code) => names(code, key)), shape);
      const matched = codes.filter((code) => code.chartEffect === effect);
      if (key === 'resin' || key === 'amalgam') {
        const named = matched.filter((code) => names(code, key));
        return pick(named.length > 0 ? named : matched, shape);
      }
      return pick(matched, shape);
    },
    byNumber(word) {
      const found = codes.find((code) => code.code.toLowerCase() === word.toLowerCase());
      return found ? info(found) : null;
    },
  };
}
