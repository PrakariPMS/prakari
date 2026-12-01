import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  CARD_TRANSITIONS,
  allowedActions,
  closedCard,
  transition,
  type Card,
  type CardEvent,
  type CardEventType,
  type CardPhase,
} from './cardRequest.ts';

type View = { name: string };

const PHASES: CardPhase[] = ['closed', 'opening', 'reloading', 'open', 'posting', 'stale', 'rereading'];
const EVENT_TYPES: CardEventType[] = ['open', 'close', 'post', 'loaded', 'failed', 'settled', 'unread'];

const first: View = { name: 'first' };
const second: View = { name: 'second' };

const OUTCOMES: Record<CardPhase, Record<CardEventType, CardPhase | 'refused'>> = {
  closed: { open: 'opening', close: 'refused', post: 'refused', loaded: 'refused', failed: 'refused', settled: 'refused', unread: 'refused' },
  opening: { open: 'opening', close: 'closed', post: 'refused', loaded: 'open', failed: 'closed', settled: 'refused', unread: 'refused' },
  reloading: { open: 'reloading', close: 'closed', post: 'refused', loaded: 'open', failed: 'open', settled: 'refused', unread: 'refused' },
  open: { open: 'reloading', close: 'closed', post: 'posting', loaded: 'refused', failed: 'refused', settled: 'refused', unread: 'refused' },
  posting: { open: 'reloading', close: 'closed', post: 'refused', loaded: 'refused', failed: 'open', settled: 'open', unread: 'stale' },
  stale: { open: 'rereading', close: 'closed', post: 'refused', loaded: 'refused', failed: 'refused', settled: 'refused', unread: 'refused' },
  rereading: { open: 'rereading', close: 'closed', post: 'refused', loaded: 'open', failed: 'stale', settled: 'refused', unread: 'refused' },
};

function cardIn(phase: CardPhase, token = 3): Card<View> {
  return { phase, view: phase === 'closed' || phase === 'opening' ? null : first, token };
}

function eventOf(type: CardEventType, token: number, view: View | null = second): CardEvent<View> {
  if (type === 'loaded') return { type, token, view: view ?? second };
  if (type === 'failed' || type === 'unread') return { type, token };
  if (type === 'settled') return { type, token, view };
  return { type };
}

function drive(start: Card<View>, events: CardEvent<View>[]): Card<View> {
  let card = start;
  for (const event of events) {
    const step = transition(card, event);
    assert.notEqual(step, null, JSON.stringify(event));
    card = step?.card ?? card;
  }
  return card;
}

describe('card request transitions', () => {
  it('every phase and event pair has exactly the outcome in the literal table', () => {
    for (const phase of PHASES) {
      for (const type of EVENT_TYPES) {
        const card = cardIn(phase);
        const step = transition(card, eventOf(type, card.token));
        const outcome = step === null ? 'refused' : step.card.phase;
        assert.equal(outcome, OUTCOMES[phase][type], `${phase} ${type}`);
        assert.equal(step?.stale ?? false, false, `${phase} ${type}`);
      }
    }
  });

  it('the exported table holds exactly the accepted pairs', () => {
    for (const phase of PHASES) {
      const accepted = EVENT_TYPES.filter((type) => OUTCOMES[phase][type] !== 'refused');
      assert.deepEqual(Object.keys(CARD_TRANSITIONS[phase]).sort(), [...accepted].sort(), phase);
    }
  });

  it('a refused pair gives null and no card to adopt', () => {
    assert.equal(transition(closedCard<View>(), { type: 'post' }), null);
    assert.equal(transition(cardIn('opening'), { type: 'post' }), null);
    assert.equal(transition(cardIn('posting'), { type: 'post' }), null);
    assert.equal(transition(cardIn('stale'), { type: 'post' }), null);
    assert.equal(transition(cardIn('rereading'), { type: 'post' }), null);
  });

  it('a card starts closed with no view at token zero', () => {
    assert.deepEqual(closedCard<View>(), { phase: 'closed', view: null, token: 0 });
  });
});

describe('card request tokens', () => {
  it('open and close each bump the token by one', () => {
    for (const phase of PHASES) {
      const card = cardIn(phase);
      assert.equal(transition(card, { type: 'open' })?.card.token, 4, `${phase} open`);
    }
    for (const phase of ['opening', 'reloading', 'open', 'posting', 'stale', 'rereading'] as const) {
      assert.equal(transition(cardIn(phase), { type: 'close' })?.card.token, 4, `${phase} close`);
    }
  });

  it('post, loaded, failed, settled and unread keep the token', () => {
    assert.equal(transition(cardIn('open'), { type: 'post' })?.card.token, 3);
    assert.equal(transition(cardIn('opening'), eventOf('loaded', 3))?.card.token, 3);
    assert.equal(transition(cardIn('reloading'), eventOf('loaded', 3))?.card.token, 3);
    assert.equal(transition(cardIn('reloading'), eventOf('failed', 3))?.card.token, 3);
    assert.equal(transition(cardIn('opening'), eventOf('failed', 3))?.card.token, 3);
    assert.equal(transition(cardIn('posting'), eventOf('settled', 3))?.card.token, 3);
    assert.equal(transition(cardIn('posting'), eventOf('failed', 3))?.card.token, 3);
    assert.equal(transition(cardIn('posting'), eventOf('unread', 3))?.card.token, 3);
    assert.equal(transition(cardIn('rereading'), eventOf('loaded', 3))?.card.token, 3);
    assert.equal(transition(cardIn('rereading'), eventOf('failed', 3))?.card.token, 3);
  });

  it('an answer with an old token is stale and returns the very same card in every phase', () => {
    for (const phase of PHASES) {
      for (const type of ['loaded', 'failed', 'settled', 'unread'] as const) {
        const card = cardIn(phase);
        const step = transition(card, eventOf(type, 2));
        assert.equal(step?.stale, true, `${phase} ${type}`);
        assert.equal(step?.card, card, `${phase} ${type}`);
      }
    }
  });

  it('an answer with a token ahead of the card is stale too', () => {
    const card = cardIn('opening');
    const step = transition(card, eventOf('loaded', 4));
    assert.equal(step?.stale, true);
    assert.equal(step?.card, card);
  });
});

describe('card request views', () => {
  it('loaded puts the answered view on the card', () => {
    const step = transition(cardIn('opening'), eventOf('loaded', 3, second));
    assert.deepEqual(step?.card, { phase: 'open', view: second, token: 3 });
  });

  it('settled with a view replaces the shown view', () => {
    const step = transition(cardIn('posting'), eventOf('settled', 3, second));
    assert.deepEqual(step?.card, { phase: 'open', view: second, token: 3 });
  });

  it('settled with no view keeps the previous view', () => {
    const step = transition(cardIn('posting'), eventOf('settled', 3, null));
    assert.deepEqual(step?.card, { phase: 'open', view: first, token: 3 });
  });

  it('a failed post keeps the previous view and returns to open', () => {
    const step = transition(cardIn('posting'), eventOf('failed', 3));
    assert.deepEqual(step?.card, { phase: 'open', view: first, token: 3 });
  });

  it('a failed open closes the card and drops the view', () => {
    const step = transition(cardIn('opening'), eventOf('failed', 3));
    assert.deepEqual(step?.card, { phase: 'closed', view: null, token: 3 });
  });

  it('opening an open or posting card reloads it and keeps the view on show until the answer arrives', () => {
    for (const phase of ['open', 'posting', 'reloading'] as const) {
      const step = transition(cardIn(phase), { type: 'open' });
      assert.deepEqual(step?.card, { phase: 'reloading', view: first, token: 4 }, phase);
    }
  });

  it('a reload answer replaces the view and returns to open', () => {
    const step = transition(cardIn('reloading'), eventOf('loaded', 3, second));
    assert.deepEqual(step?.card, { phase: 'open', view: second, token: 3 });
  });

  it('a failed reload keeps the old view and returns to open', () => {
    const step = transition(cardIn('reloading'), eventOf('failed', 3));
    assert.deepEqual(step?.card, { phase: 'open', view: first, token: 3 });
  });

  it('opening a closed card has no view yet and a first open is not a reload', () => {
    const step = transition(closedCard<View>(), { type: 'open' });
    assert.deepEqual(step?.card, { phase: 'opening', view: null, token: 1 });
  });

  it('closing from every phase that allows it leaves no view', () => {
    for (const phase of ['opening', 'reloading', 'open', 'posting', 'stale', 'rereading'] as const) {
      assert.equal(transition(cardIn(phase), { type: 'close' })?.card.view, null, phase);
    }
  });

  it('no sequence of events breaks the view invariants of any phase', () => {
    const events: CardEvent<View>[] = [{ type: 'open' }, { type: 'close' }, { type: 'post' }];
    const answers = [0, 1, 2, 3, 4, 5].flatMap((token) => [
      eventOf('loaded', token),
      eventOf('failed', token),
      eventOf('settled', token),
      eventOf('unread', token),
    ]);
    let frontier: Card<View>[] = [closedCard<View>()];
    for (let depth = 0; depth < 4; depth += 1) {
      const next: Card<View>[] = [];
      for (const card of frontier) {
        for (const event of [...events, ...answers]) {
          const step = transition(card, event);
          if (step === null) continue;
          const { phase, view } = step.card;
          if (phase === 'closed' || phase === 'opening') assert.equal(view, null, phase);
          else assert.notEqual(view, null, phase);
          next.push(step.card);
        }
      }
      frontier = next;
    }
  });
});

describe('card request allowed actions', () => {
  it('each phase offers exactly the user actions in the literal list', () => {
    assert.deepEqual(allowedActions(cardIn('closed')), []);
    assert.deepEqual(allowedActions(cardIn('opening')), ['close']);
    assert.deepEqual(allowedActions(cardIn('reloading')), ['close']);
    assert.deepEqual(allowedActions(cardIn('open')), ['post', 'close']);
    assert.deepEqual(allowedActions(cardIn('posting')), ['close']);
    assert.deepEqual(allowedActions(cardIn('stale')), ['close']);
    assert.deepEqual(allowedActions(cardIn('rereading')), ['close']);
  });

  it('a phase offers post and close exactly where the table accepts them', () => {
    for (const phase of PHASES) {
      const card = cardIn(phase);
      const accepted = (['post', 'close'] as const).filter((type) => transition(card, { type }) !== null);
      assert.deepEqual(allowedActions(card), accepted, phase);
    }
  });
});

describe('card request defects removed', () => {
  it('a card closed and reopened while a post is outstanding accepts a new post at once', () => {
    const posting = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1), { type: 'post' }]);
    assert.equal(posting.phase, 'posting');
    const reopened = drive(posting, [{ type: 'close' }, { type: 'open' }, eventOf('loaded', 3, second)]);
    assert.equal(reopened.phase, 'open');
    assert.equal(transition(reopened, { type: 'post' })?.card.phase, 'posting');
  });

  it('an answer for a card that was closed and reopened is stale and changes nothing', () => {
    const posting = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1), { type: 'post' }]);
    const reopened = drive(posting, [{ type: 'close' }, { type: 'open' }, eventOf('loaded', 3, second)]);
    for (const late of [eventOf('settled', 1, first), eventOf('failed', 1)]) {
      const step = transition(reopened, late);
      assert.equal(step?.stale, true);
      assert.equal(step?.card, reopened);
    }
  });

  it('an answer that arrives after the card was closed is stale and the card stays closed', () => {
    const posting = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1), { type: 'post' }]);
    const closed = drive(posting, [{ type: 'close' }]);
    const step = transition(closed, eventOf('settled', 1, second));
    assert.equal(step?.stale, true);
    assert.deepEqual(step?.card, { phase: 'closed', view: null, token: 2 });
  });

  it('a second open while the first is still loading makes the first answer stale', () => {
    const second_open = drive(closedCard<View>(), [{ type: 'open' }, { type: 'open' }]);
    assert.equal(transition(second_open, eventOf('loaded', 1, first))?.stale, true);
    assert.equal(transition(second_open, eventOf('loaded', 2, second))?.card.view, second);
  });

  it('a failed re-read of an open card leaves the old view on show and the card open', () => {
    const open = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1, first)]);
    const reloading = drive(open, [{ type: 'open' }]);
    assert.equal(reloading.view, first);
    const failed = transition(reloading, eventOf('failed', 2));
    assert.deepEqual(failed, { card: { phase: 'open', view: first, token: 2 }, stale: false });
  });

  it('a re-read of a card with a post outstanding makes the post answer stale and keeps the view', () => {
    const posting = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1, first), { type: 'post' }]);
    const reloading = drive(posting, [{ type: 'open' }]);
    const step = transition(reloading, eventOf('settled', 1, second));
    assert.equal(step?.stale, true);
    assert.equal(step?.card.view, first);
  });

  it('a post that leaves the card unread enters stale, refuses post and failed, and stays stale if a re-read fails', () => {
    const posting = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1, first), { type: 'post' }]);
    const stale = drive(posting, [eventOf('unread', 1)]);
    assert.deepEqual(stale, { phase: 'stale', view: first, token: 1 });
    assert.equal(transition(stale, { type: 'post' }), null);
    assert.equal(transition(stale, eventOf('failed', 1)), null);
    const rereading = drive(stale, [{ type: 'open' }]);
    assert.deepEqual(rereading, { phase: 'rereading', view: first, token: 2 });
    assert.equal(transition(rereading, { type: 'post' }), null);
    const stillStale = drive(rereading, [eventOf('failed', 2)]);
    assert.deepEqual(stillStale, { phase: 'stale', view: first, token: 2 });
    const fresh = drive(stillStale, [{ type: 'open' }, eventOf('loaded', 3, second)]);
    assert.deepEqual(fresh, { phase: 'open', view: second, token: 3 });
    assert.equal(transition(fresh, { type: 'post' })?.card.phase, 'posting');
  });

  it('a late unread for a closed or reopened card is stale and changes nothing', () => {
    const posting = drive(closedCard<View>(), [{ type: 'open' }, eventOf('loaded', 1, first), { type: 'post' }]);
    const reopened = drive(posting, [{ type: 'close' }, { type: 'open' }, eventOf('loaded', 3, second)]);
    const step = transition(reopened, eventOf('unread', 1));
    assert.equal(step?.stale, true);
    assert.equal(step?.card, reopened);
  });
});
