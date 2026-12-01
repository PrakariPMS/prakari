export type DeleteKeyTarget = {
  tagName: string;
  inputType: string | null;
  contentEditable: boolean;
};

const NON_TEXT_INPUT_TYPES = new Set(['button', 'submit', 'reset', 'checkbox', 'radio']);

function typingTarget(target: DeleteKeyTarget): boolean {
  if (target.contentEditable) return true;
  const tag = target.tagName.toLowerCase();
  if (tag === 'textarea' || tag === 'select') return true;
  if (tag !== 'input') return false;
  const type = (target.inputType ?? 'text').toLowerCase();
  return !NON_TEXT_INPUT_TYPES.has(type);
}

export function deletesSelectedEntry(key: string, target: DeleteKeyTarget): boolean {
  if (typingTarget(target)) return false;
  return key === 'Delete' || key === 'Backspace';
}
