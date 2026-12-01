export type CardPhase = 'closed' | 'opening' | 'reloading' | 'open' | 'posting' | 'stale' | 'rereading';

export type Card<V> = {
  phase: CardPhase;
  view: V | null;
  token: number;
};

export type CardEvent<V> =
  | { type: 'open' }
  | { type: 'close' }
  | { type: 'post' }
  | { type: 'loaded'; token: number; view: V }
  | { type: 'failed'; token: number }
  | { type: 'settled'; token: number; view: V | null }
  | { type: 'unread'; token: number };

export type CardEventType = CardEvent<never>['type'];

export type CardStep<V> = {
  card: Card<V>;
  stale: boolean;
};

export type CardAction = 'post' | 'close';

export const CARD_TRANSITIONS: Record<CardPhase, Partial<Record<CardEventType, CardPhase>>> = {
  closed: { open: 'opening' },
  opening: { open: 'opening', close: 'closed', loaded: 'open', failed: 'closed' },
  reloading: { open: 'reloading', close: 'closed', loaded: 'open', failed: 'open' },
  open: { open: 'reloading', close: 'closed', post: 'posting' },
  posting: { open: 'reloading', close: 'closed', settled: 'open', failed: 'open', unread: 'stale' },
  stale: { open: 'rereading', close: 'closed' },
  rereading: { open: 'rereading', close: 'closed', loaded: 'open', failed: 'stale' },
};

const ACTION_ORDER: CardAction[] = ['post', 'close'];

export function closedCard<V>(): Card<V> {
  return { phase: 'closed', view: null, token: 0 };
}

function viewAfter<V>(card: Card<V>, event: CardEvent<V>, phase: CardPhase): V | null {
  if (phase === 'closed') return null;
  if (event.type === 'loaded') return event.view;
  if (event.type === 'settled') return event.view ?? card.view;
  return card.view;
}

function tokenAfter(card: Card<unknown>, event: CardEvent<unknown>): number {
  return event.type === 'open' || event.type === 'close' ? card.token + 1 : card.token;
}

export function transition<V>(card: Card<V>, event: CardEvent<V>): CardStep<V> | null {
  if ('token' in event && event.token !== card.token) return { card, stale: true };
  const phase = CARD_TRANSITIONS[card.phase][event.type];
  if (phase === undefined) return null;
  return { card: { phase, view: viewAfter(card, event, phase), token: tokenAfter(card, event) }, stale: false };
}

export function allowedActions(card: Card<unknown>): CardAction[] {
  return ACTION_ORDER.filter((action) => CARD_TRANSITIONS[card.phase][action] !== undefined);
}
