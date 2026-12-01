import type { ChartEntryPayload } from '../api/types.ts';
import type { EntryRef } from './quickLine.ts';

const PROCEDURE_KIND: Record<string, string> = {
  restoration: 'existing_restoration',
  pontic: 'existing_pontic',
  veneer: 'existing_veneer',
  post_core: 'existing_post_core',
  bridge_retainer: 'existing_bridge_retainer',
};

export function conceptKind(apiKind: string): string {
  return PROCEDURE_KIND[apiKind] ?? apiKind;
}

export function entryRef(entry: ChartEntryPayload): EntryRef {
  return {
    stream: entry.stream === 'procedure' ? { procedure: entry.id } : { finding: entry.id },
    commandId: entry.undo_command_id ?? '',
    tooth: entry.tooth,
    surfaces: entry.surfaces,
    kind: entry.stream === 'procedure' ? conceptKind(entry.kind) : entry.kind,
    material: entry.material,
    label: entry.label,
    isLastByUser: entry.undoable_by_reader,
  };
}
