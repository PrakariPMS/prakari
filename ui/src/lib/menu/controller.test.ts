import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { attachMenu, createMenuController, menu, MenuCancel } from './controller.ts';
import type { MenuController } from './controller.ts';
import { deniedMessage, menuScreen, openRoot } from './model.ts';
import type { Handlers, MenuContext, Overlay, Registry } from './model.ts';
import { scheduleRegistry, scheduleRootTitle } from './registry.ts';

const ctx: MenuContext = { permissions: [] };

function handlers(): Handlers {
  return { run: {}, when: {}, checked: {}, provider: {} };
}

function harness(initial: Overlay = { type: 'closed' }): { controller: MenuController; read: () => Overlay } {
  let overlay = initial;
  const controller = createMenuController({
    read: () => overlay,
    write: (next) => {
      overlay = next;
    },
  });
  return { controller, read: () => overlay };
}

describe('menu prompts', { concurrency: false }, () => {
  it('resolves select on enter and rejects it on escape', async () => {
    const { controller, read } = harness();
    const chosen = controller.select([{ id: 'patel', label: 'Dr. Patel' }]);
    const accepted = controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(accepted?.settle?.type, 'resolve');
    assert.equal(await chosen, 'patel');
    assert.equal(read().type, 'closed');

    const cancelled = controller.select([{ id: 'patel', label: 'Dr. Patel' }]);
    const rejection = assert.rejects(
      cancelled,
      (error: unknown) => {
        assert.ok(error instanceof MenuCancel);
        assert.equal(error.name, 'MenuCancel');
        assert.equal(error.message, 'Menu cancelled');
        return true;
      },
    );
    const escaped = controller.press('Escape', scheduleRegistry, ctx, handlers());
    assert.equal(escaped?.settle?.type, 'cancel');
    await rejection;
    assert.equal(read().type, 'closed');
  });

  it('resolves a typed money step as cents text only after the amount parses', async () => {
    const { controller, read } = harness();
    const amount = controller.typed('Amount', { kind: 'money' });
    for (const key of '1.234') controller.press(key, scheduleRegistry, ctx, handlers());
    const refused = controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(refused?.settle, undefined);
    assert.equal(read().type, 'menu');
    controller.press('Backspace', scheduleRegistry, ctx, handlers());
    const accepted = controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(accepted?.settle?.type, 'resolve');
    assert.equal(await amount, '123');
    assert.equal(read().type, 'closed');
  });

  it('optional phone steps echo skip and resolve empty Enter as null', async () => {
    for (const text of ['', '   ']) {
      const { controller, read } = harness();
      const pending = controller.typed('Phone', { kind: 'phone', optional: true });
      for (const key of text) controller.press(key, scheduleRegistry, ctx, handlers());
      const overlay = read();
      if (overlay.type !== 'menu') throw new Error('expected a menu');
      assert.deepEqual(menuScreen(scheduleRegistry, overlay, ctx, handlers(), scheduleRootTitle).echo, { text: 'Press Enter to skip.', refused: false });
      assert.deepEqual(controller.press('Enter', scheduleRegistry, ctx, handlers())?.settle, { type: 'resolve', value: '' });
      assert.equal(await pending, null);
      assert.equal(read().type, 'closed');
    }
  });

  it('an optional money step with a blank hint echoes that hint and resolves empty Enter as null', async () => {
    const { controller, read } = harness();
    const pending = controller.typed('Allowed', { kind: 'money', optional: true, blankHint: 'Press Enter for $1180.00.' });
    const overlay = read();
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    assert.deepEqual(menuScreen(scheduleRegistry, overlay, ctx, handlers(), scheduleRootTitle).echo, { text: 'Press Enter for $1180.00.', refused: false });
    controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(await pending, null);
  });

  it('optional phone steps resolve canonical digits', async () => {
    const { controller } = harness();
    const pending = controller.typed('Phone', { kind: 'phone', optional: true });
    for (const key of '555-014-2000') controller.press(key, scheduleRegistry, ctx, handlers());
    controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(await pending, '5550142000');
  });

  it('required phone steps refuse empty Enter without settling or closing', async () => {
    const { controller, read } = harness();
    const pending = controller.typed('Phone', { kind: 'phone' });
    let settled = false;
    pending.then(() => { settled = true; }, () => { settled = true; });
    assert.equal(controller.press('Enter', scheduleRegistry, ctx, handlers())?.settle, undefined);
    await Promise.resolve();
    assert.equal(settled, false);
    const overlay = read();
    assert.equal(overlay.type, 'menu');
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    assert.deepEqual(menuScreen(scheduleRegistry, overlay, ctx, handlers(), scheduleRootTitle).echo, { text: 'Type a 10-digit phone like 555-014-2000 or (555) 014-2000.', refused: true });
    const rejection = assert.rejects(pending, MenuCancel);
    controller.press('Escape', scheduleRegistry, ctx, handlers());
    await rejection;
  });

  it('name steps resolve JSON text of the name object', async () => {
    const { controller } = harness();
    const pending = controller.typed('Name', { kind: 'name' });
    for (const key of 'Chen, Maya') controller.press(key, scheduleRegistry, ctx, handlers());
    controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(await pending, '{"first_name":"Maya","last_name":"Chen"}');
  });

  it('cancels a typed step on escape', async () => {
    const { controller } = harness();
    const asked = controller.typed('Date', { kind: 'date', today: '2026-11-10' });
    const rejection = assert.rejects(asked, (error: unknown) => error instanceof MenuCancel);
    controller.press('Escape', scheduleRegistry, ctx, handlers());
    await rejection;
  });

  it('starts an input with the initial text and resolves it unchanged on enter', async () => {
    const { controller, read } = harness();
    const asked = controller.input('Subjective', { initial: 'Pain on 14' });
    const overlay = read();
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    assert.equal(overlay.stack.at(-1)?.filter, 'Pain on 14');
    controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(await asked, 'Pain on 14');
  });

  it('lets the initial text be edited before it resolves', async () => {
    const { controller } = harness();
    const asked = controller.input('Subjective', { initial: 'Pain on 14' });
    controller.press('Backspace', scheduleRegistry, ctx, handlers());
    controller.press('5', scheduleRegistry, ctx, handlers());
    controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(await asked, 'Pain on 15');
  });

  it('resolves input on enter and cancels on escape after clearing text', async () => {
    const { controller, read } = harness();
    const typed = controller.input('Tooth');
    assert.equal(controller.press('g', scheduleRegistry, ctx, handlers())?.run, null);
    assert.equal(controller.press('1', scheduleRegistry, ctx, handlers())?.run, null);
    const overlay = read();
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    assert.equal(overlay.stack.at(-1)?.step, 'input');
    assert.equal(overlay.stack.at(-1)?.filter, 'g1');
    const accepted = controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(accepted?.run, null);
    assert.equal(accepted?.settle?.type, 'resolve');
    assert.equal(await typed, 'g1');
    assert.equal(read().type, 'closed');

    const blank = controller.input('Reason');
    assert.equal(controller.press('Enter', scheduleRegistry, ctx, handlers())?.settle?.type, 'resolve');
    assert.equal(await blank, '');

    const edited = controller.input('Tooth');
    let settled = false;
    edited.then(
      () => {
        settled = true;
      },
      () => {
        settled = true;
      },
    );
    controller.press('1', scheduleRegistry, ctx, handlers());
    const cleared = controller.press('Escape', scheduleRegistry, ctx, handlers());
    assert.equal(cleared?.settle, undefined);
    assert.equal(settled, false);
    const open = read();
    if (open.type !== 'menu') throw new Error('expected a menu');
    assert.equal(open.stack.at(-1)?.filter, '');
    const rejection = assert.rejects(edited, MenuCancel);
    controller.press('Escape', scheduleRegistry, ctx, handlers());
    await rejection;
    assert.equal(settled, true);
  });

  it('resolves a multiple select in option order', async () => {
    const { controller } = harness();
    const options = [
      { id: 'a', label: 'Alpha' },
      { id: 'r', label: 'Right' },
    ];
    const pending = controller.select(options, { multiple: true, prompt: 'Provider' });
    controller.press('ArrowDown', scheduleRegistry, ctx, handlers());
    controller.press(' ', scheduleRegistry, ctx, handlers());
    controller.press('ArrowUp', scheduleRegistry, ctx, handlers());
    controller.press(' ', scheduleRegistry, ctx, handlers());
    const accepted = controller.press('Enter', scheduleRegistry, ctx, handlers());
    assert.equal(accepted?.settle?.type, 'resolve');
    assert.deepEqual(await pending, ['a', 'r']);
  });

  it('resolves the highlighted row when a multiple select has nothing picked', async () => {
    const { controller } = harness();
    const pending = controller.select(
      [
        { id: 'a', label: 'Alpha' },
        { id: 'r', label: 'Right' },
      ],
      { multiple: true },
    );
    controller.press('ArrowDown', scheduleRegistry, ctx, handlers());
    assert.equal(controller.press('Enter', scheduleRegistry, ctx, handlers())?.settle?.type, 'resolve');
    assert.deepEqual(await pending, ['r']);
  });

  it('treats a keyed select letter as a choice and an unkeyed letter as input', async () => {
    const { controller, read } = harness();
    const keyed = controller.select([
      { id: 'patel', label: 'Dr. Patel', key: 'p' },
      { id: 'nguyen', label: 'Dr. Nguyen', key: 'n' },
    ]);
    const picked = controller.press('n', scheduleRegistry, ctx, handlers());
    assert.equal(picked?.settle?.type, 'resolve');
    assert.equal(await keyed, 'nguyen');

    const plain = controller.select([{ id: 'patel', label: 'Dr. Patel' }]);
    const typed = controller.press('p', scheduleRegistry, ctx, handlers());
    assert.equal(typed?.settle, undefined);
    const overlay = read();
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    assert.equal(overlay.stack.at(-1)?.filter, 'p');
    const rejection = assert.rejects(plain, MenuCancel);
    controller.press('Escape', scheduleRegistry, ctx, handlers());
    controller.press('Escape', scheduleRegistry, ctx, handlers());
    await rejection;
  });

  it('shows the prompt under the schedule root and returns to the open menu on escape', async () => {
    const closed = harness();
    const reason = closed.controller.input('Reason');
    const asking = closed.read();
    if (asking.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(scheduleRegistry, asking, ctx, handlers(), scheduleRootTitle);
    assert.equal(screen.mode, 'input');
    assert.equal(screen.title, 'Reason');
    assert.deepEqual(
      screen.crumbs.map((crumb) => crumb.label),
      [scheduleRootTitle, 'Reason'],
    );
    const closedRejection = assert.rejects(reason, MenuCancel);
    closed.controller.press('Escape', scheduleRegistry, ctx, handlers());
    await closedRejection;
    assert.equal(closed.read().type, 'closed');

    const open = harness({ type: 'menu', stack: [{ menuId: '', filter: '', index: 0 }], confirmId: null, denied: null });
    const provider = open.controller.select([{ id: 'patel', label: 'Dr. Patel' }], { prompt: 'Provider' });
    const prompted = open.read();
    if (prompted.type !== 'menu') throw new Error('expected a menu');
    const promptedScreen = menuScreen(scheduleRegistry, prompted, ctx, handlers(), scheduleRootTitle);
    assert.equal(promptedScreen.mode, 'select');
    assert.equal(promptedScreen.title, 'Provider');
    assert.deepEqual(
      promptedScreen.crumbs.map((crumb) => crumb.label),
      [scheduleRootTitle, 'Provider'],
    );
    const rejection = assert.rejects(provider, MenuCancel);
    open.controller.press('Escape', scheduleRegistry, ctx, handlers());
    await rejection;
    const restored = open.read();
    assert.equal(restored.type, 'menu');
    if (restored.type === 'menu') {
      assert.equal(restored.stack.length, 1);
      assert.equal(restored.stack[0]?.step, undefined);
    }
  });

  it('rejects menu.select and menu.input when no controller is attached', async () => {
    attachMenu(null);
    await assert.rejects(menu.select([{ id: 'patel', label: 'Dr. Patel' }]), MenuCancel);
    await assert.rejects(menu.input('Tooth'), MenuCancel);
  });

  it('shows the holder message and does not run a denied row', () => {
    let runs = 0;
    const registered: Handlers = {
      run: {
        open_chart: {
          fn: () => {
            runs += 1;
          },
        },
      },
      when: {},
      checked: {},
      provider: {},
    };
    const registry: Registry = {
      adjust: { key: 'a', glyph: 'lock', label: 'Adjust', permission: 'money.adjust', run: 'open_chart' },
    };
    const deniedCtx: MenuContext = {
      permissions: [],
      holders: { 'money.adjust': ['Billing', 'Front Desk', 'Office Manager'] },
    };
    const { controller, read } = harness(openRoot());
    const action = controller.press('a', registry, deniedCtx, registered);
    assert.equal(action?.run, null);
    assert.equal(runs, 0);
    const overlay = read();
    if (overlay.type !== 'menu') throw new Error('expected a menu');
    const screen = menuScreen(registry, overlay, deniedCtx, registered, 'Schedule');
    assert.equal(
      screen.denied,
      deniedMessage('money.adjust', ['Billing', 'Front Desk', 'Office Manager']),
    );
  });

  it('uses the attached controller for menu.input', async () => {
    const { controller } = harness();
    attachMenu(controller);
    try {
      const pending = menu.input('Tooth');
      controller.press('1', scheduleRegistry, ctx, handlers());
      controller.press('4', scheduleRegistry, ctx, handlers());
      controller.press('Enter', scheduleRegistry, ctx, handlers());
      assert.equal(await pending, '14');
    } finally {
      attachMenu(null);
    }
  });
});
