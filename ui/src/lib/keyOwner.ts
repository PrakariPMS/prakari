import { CARD_DESCRIPTORS, type CardName } from './cards.ts';

export type { CardName };

export type KeyOwner = 'working' | CardName | 'menu' | 'keys' | 'screen';

export type KeySnapshot = {
  overlay: 'closed' | 'working' | 'menu' | 'keys';
  card: CardName | null;
};

type KeyRow = { owner: KeyOwner; when: (s: KeySnapshot) => boolean };

function cardRow(name: CardName, ownsKeysOverOverlay: boolean): KeyRow {
  return ownsKeysOverOverlay
    ? { owner: name, when: (s) => s.card === name }
    : { owner: name, when: (s) => s.card === name && s.overlay === 'closed' };
}

export const KEY_OWNERS: readonly KeyRow[] = [
  { owner: 'working', when: (s) => s.overlay === 'working' },
  ...CARD_DESCRIPTORS.map((descriptor) => cardRow(descriptor.name, descriptor.ownsKeysOverOverlay)),
  { owner: 'menu', when: (s) => s.overlay === 'menu' },
  { owner: 'keys', when: (s) => s.overlay === 'keys' },
  { owner: 'screen', when: () => true },
];

export function keyOwner(s: KeySnapshot): KeyOwner {
  return KEY_OWNERS.find((row) => row.when(s))?.owner ?? 'screen';
}
