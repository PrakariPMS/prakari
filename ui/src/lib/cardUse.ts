import { allowedActions, transition, type Card, type CardEvent } from './cardRequest.ts';
import { CARD_ORDER, type CardName } from './cards.ts';

export function advance<V>(card: Card<V>, event: CardEvent<V>): Card<V> {
  return transition(card, event)?.card ?? card;
}

export function beginPost<V>(card: Card<V>): Card<V> | null {
  return transition(card, { type: 'post' })?.card ?? null;
}

export function release<V>(card: Card<V>, token: number): Card<V> {
  return advance(card, { type: 'failed', token });
}

export function isLive(card: Card<unknown>, token: number): boolean {
  return card.token === token;
}

export function isPosting(card: Card<unknown>): boolean {
  return card.phase === 'posting';
}

export function canPost(card: Card<unknown>): boolean {
  return allowedActions(card).includes('post');
}

export type OpenCards = Record<CardName, boolean>;

export function openCardOf(open: OpenCards): CardName | null {
  return CARD_ORDER.find((name) => open[name]) ?? null;
}
