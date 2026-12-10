export const CARD_DESCRIPTORS = [
  { name: 'patient', title: 'Patient card', ownsKeysOverOverlay: true },
  { name: 'ledger', title: 'Ledger', ownsKeysOverOverlay: false },
  { name: 'daySheet', title: 'Day sheet', ownsKeysOverOverlay: false },
  { name: 'claims', title: 'Claims', ownsKeysOverOverlay: false },
  { name: 'reviews', title: 'Break-glass reviews', ownsKeysOverOverlay: false },
  { name: 'reports', title: 'Reports', ownsKeysOverOverlay: false },
  { name: 'estimate', title: 'Treatment estimate', ownsKeysOverOverlay: false },
  { name: 'goodFaith', title: 'Good faith estimate', ownsKeysOverOverlay: false },
  { name: 'waitlist', title: 'Waitlist', ownsKeysOverOverlay: false },
  { name: 'export', title: 'Practice export', ownsKeysOverOverlay: false },
  { name: 'recordBundle', title: 'Record bundle', ownsKeysOverOverlay: false },
  { name: 'intakeRequests', title: 'Intake requests', ownsKeysOverOverlay: false },
  { name: 'apiClients', title: 'API clients', ownsKeysOverOverlay: false },
  { name: 'integrations', title: 'Integrations', ownsKeysOverOverlay: false },
  { name: 'perioHistory', title: 'Perio history', ownsKeysOverOverlay: false },
  { name: 'patientMerge', title: 'Merge patient', ownsKeysOverOverlay: false },
  { name: 'tasks', title: 'Staff tasks', ownsKeysOverOverlay: false },
  { name: 'dailyExceptions', title: 'Daily exceptions', ownsKeysOverOverlay: false },
  { name: 'workflows', title: 'Workflows', ownsKeysOverOverlay: false },
  { name: 'huddle', title: 'Morning huddle', ownsKeysOverOverlay: false },
  { name: 'scorecard', title: 'Practice scorecard', ownsKeysOverOverlay: false },
] as const;

export type CardDescriptor = (typeof CARD_DESCRIPTORS)[number];
export type CardName = CardDescriptor['name'];

export const CARD_ORDER: readonly CardName[] = CARD_DESCRIPTORS.map((descriptor) => descriptor.name);

export const CARD_TITLES: Readonly<Record<CardName, string>> = Object.fromEntries(
  CARD_DESCRIPTORS.map((descriptor) => [descriptor.name, descriptor.title]),
) as Readonly<Record<CardName, string>>;

export function closeOtherCardsFrom(closers: Readonly<Record<CardName, () => void>>, keep: CardName): void {
  for (const name of CARD_ORDER) {
    if (name !== keep) closers[name]();
  }
}
