import type { ScreenKey } from './menu/fields.ts';

export type PlatformSource = {
  platform?: string;
  userAgentData?: { platform?: string };
};

export type UndoKeyEvent = ScreenKey & Pick<KeyboardEvent, 'key' | 'shiftKey'> & Partial<Pick<KeyboardEvent, 'code'>>;

const APPLE_PLATFORM = /mac|iphone|ipad|ipod/i;

export function isApplePlatform(source: PlatformSource): boolean {
  return APPLE_PLATFORM.test(source.userAgentData?.platform ?? source.platform ?? '');
}

export function undoKeyLabel(apple: boolean): string {
  return apple ? '⌘Z' : 'Ctrl+Z';
}

export function undoKeyPressed(event: UndoKeyEvent, apple: boolean): boolean {
  const nonLatinLetter = /^\p{L}$/u.test(event.key) && !/^\p{Script=Latin}$/u.test(event.key);
  const matchesZ = event.key.toLowerCase() === 'z' || (event.code === 'KeyZ' && nonLatinLetter);
  if (!matchesZ || event.shiftKey || event.altKey || event.isComposing) return false;
  return apple ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

export function onApplePlatform(): boolean {
  return isApplePlatform(navigator);
}

export function undoRequested(
  event: UndoKeyEvent,
  menuOpen: boolean,
  inTextField: boolean,
  apple: boolean = onApplePlatform(),
): boolean {
  if (event.defaultPrevented || menuOpen || inTextField) return false;
  return undoKeyPressed(event, apple);
}

export function undoAriaShortcut(apple: boolean): string {
  return apple ? 'Meta+Z' : 'Control+Z';
}

export function menuKeyLabel(): string {
  return '^Space';
}

export function menuAriaShortcut(): string {
  return 'Control+Space';
}
