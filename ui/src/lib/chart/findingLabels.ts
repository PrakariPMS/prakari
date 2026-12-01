import type { FindingType } from './quickLine.ts';

const LABELS: Record<FindingType, string> = {
  existing_restoration: 'restoration',
  existing_sealant: 'sealant',
  existing_crown: 'crown',
  existing_veneer: 'veneer',
  existing_root_canal: 'root canal',
  existing_post_core: 'post and core',
  existing_implant: 'implant',
  existing_bridge_retainer: 'bridge retainer',
  existing_pontic: 'pontic',
  existing_other: 'other',
  existing_denture_full: 'full denture',
  existing_denture_partial: 'partial denture',
  caries: 'caries',
  defective_restoration: 'defective restoration',
  fracture: 'fracture',
  impacted: 'impacted',
  unerupted: 'unerupted',
  periapical_lesion: 'periapical lesion',
  condition_other: 'other',
  missing: 'missing',
  present: 'present',
};

export function findingLabel(type: FindingType): string {
  return LABELS[type];
}

export function findingName(type: FindingType): string {
  const label = findingLabel(type);
  return label.charAt(0).toUpperCase() + label.slice(1);
}
