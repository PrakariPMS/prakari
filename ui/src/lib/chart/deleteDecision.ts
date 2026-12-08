export const ENTERED_IN_ERROR = 'entered_in_error';

export function allowsEnteredInError(actions: readonly string[]): boolean {
  return actions.includes(ENTERED_IN_ERROR);
}

export type DeleteEntry = {
  undoable_by_reader: boolean;
  undo_command_id: string | null;
  allowed_actions: readonly string[];
  enter_in_error_refusal: string | null;
  status: string;
};

export type DeleteDecision =
  | { action: 'undo'; commandId: string }
  | { action: 'enter_in_error' }
  | { action: 'none'; reason: string };

function refusalOf(entry: DeleteEntry): string {
  return entry.enter_in_error_refusal ?? 'This entry cannot be removed.';
}

export function deleteDecision(entry: DeleteEntry): DeleteDecision {
  if (entry.undoable_by_reader) {
    if (entry.undo_command_id !== null) {
      return { action: 'undo', commandId: entry.undo_command_id };
    }
    return { action: 'none', reason: refusalOf(entry) };
  }
  if (allowsEnteredInError(entry.allowed_actions)) return { action: 'enter_in_error' };
  return { action: 'none', reason: refusalOf(entry) };
}
