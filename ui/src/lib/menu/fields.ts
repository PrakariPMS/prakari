export type FieldKind = 'text' | 'select' | 'activation' | 'none';

export function fieldKind(target: EventTarget | null): FieldKind {
  if (!(target instanceof HTMLElement)) return 'none';
  if (target.isContentEditable) return 'text';
  if (target instanceof HTMLTextAreaElement) return 'text';
  if (target instanceof HTMLSelectElement) return 'select';
  if (target instanceof HTMLAnchorElement) return target.hasAttribute('href') ? 'activation' : 'none';
  if (target instanceof HTMLButtonElement) return 'activation';
  if (target instanceof HTMLInputElement) {
    const type = target.type.toLowerCase();
    if (type === 'button' || type === 'submit' || type === 'reset' || type === 'checkbox' || type === 'radio') {
      return 'activation';
    }
    return 'text';
  }
  return 'none';
}

const RADIO_KEYS = ['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'];

function pressesOnEnter(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.closest('summary') !== null) return true;
  if (target instanceof HTMLInputElement) return ['button', 'submit', 'reset'].includes(target.type.toLowerCase());
  return fieldKind(target) === 'activation';
}

function isRadio(target: EventTarget | null): boolean {
  return target instanceof HTMLInputElement && target.type.toLowerCase() === 'radio';
}

export type NativeKey = Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey'>;

export function hasNativeAction(target: EventTarget | null, event: NativeKey): boolean {
  if (event.key === 'Tab') return true;
  if (event.ctrlKey || event.metaKey || event.altKey) return false;
  if (target instanceof HTMLSelectElement) return true;
  if (isRadio(target)) return RADIO_KEYS.includes(event.key);
  return event.key === 'Enter' && pressesOnEnter(target);
}

function listOpen(select: HTMLSelectElement): boolean {
  try {
    return select.matches(':open');
  } catch {
    return false;
  }
}

export function blocksLeader(target: EventTarget | null): boolean {
  const kind = fieldKind(target);
  if (kind === 'text') return true;
  return kind === 'select' && target instanceof HTMLSelectElement && listOpen(target);
}

export type ScreenKey = Pick<KeyboardEvent, 'defaultPrevented' | 'isComposing' | 'altKey' | 'metaKey' | 'ctrlKey'>;

export function screenKeyClaimed(event: ScreenKey, menuOpen: boolean): boolean {
  if (event.defaultPrevented || menuOpen) return true;
  return event.isComposing || event.altKey || event.metaKey || event.ctrlKey;
}
