export type CardName =
  | 'patient'
  | 'ledger'
  | 'daySheet'
  | 'claims'
  | 'reviews'
  | 'reports'
  | 'estimate'
  | 'goodFaith'
  | 'waitlist'
  | 'export'
  | 'recordBundle'
  | 'intakeRequests'
  | 'apiClients'
  | 'integrations'
  | 'perioHistory'
  | 'patientMerge'
  | 'tasks';

export type KeyOwner = 'working' | CardName | 'menu' | 'keys' | 'screen';

export type KeySnapshot = {
  overlay: 'closed' | 'working' | 'menu' | 'keys';
  card: CardName | null;
};

type KeyRow = { owner: KeyOwner; when: (s: KeySnapshot) => boolean };

function cardWithOverlayClosed(owner: CardName): KeyRow {
  return { owner, when: (s) => s.card === owner && s.overlay === 'closed' };
}

export const KEY_OWNERS: readonly KeyRow[] = [
  { owner: 'working', when: (s) => s.overlay === 'working' },
  { owner: 'patient', when: (s) => s.card === 'patient' },
  cardWithOverlayClosed('ledger'),
  cardWithOverlayClosed('daySheet'),
  cardWithOverlayClosed('claims'),
  cardWithOverlayClosed('reviews'),
  cardWithOverlayClosed('reports'),
  cardWithOverlayClosed('estimate'),
  cardWithOverlayClosed('goodFaith'),
  cardWithOverlayClosed('waitlist'),
  cardWithOverlayClosed('export'),
  cardWithOverlayClosed('recordBundle'),
  cardWithOverlayClosed('intakeRequests'),
  cardWithOverlayClosed('apiClients'),
  cardWithOverlayClosed('integrations'),
  cardWithOverlayClosed('perioHistory'),
  cardWithOverlayClosed('patientMerge'),
  cardWithOverlayClosed('tasks'),
  { owner: 'menu', when: (s) => s.overlay === 'menu' },
  { owner: 'keys', when: (s) => s.overlay === 'keys' },
  { owner: 'screen', when: () => true },
];

export function keyOwner(s: KeySnapshot): KeyOwner {
  return KEY_OWNERS.find((row) => row.when(s))?.owner ?? 'screen';
}
