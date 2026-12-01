import {
  pressMenu,
  pushInput,
  pushSelect,
  pushTyped,
} from './model.ts';
import type { TypedKind, TypedSpec } from './parsers.ts';
import type { Handlers, KeyBinding, MenuAction, MenuContext, Overlay, Registry, SelectOption } from './model.ts';

export class MenuCancel extends Error {
  constructor() {
    super('Menu cancelled');
    this.name = 'MenuCancel';
  }
}

export type MenuBind = {
  read(): Overlay;
  write(overlay: Overlay): void;
};

export type SelectOpts = {
  multiple?: boolean;
  prompt?: string;
  initial?: string;
  confirms?: boolean;
  note?: string;
};

export type MenuController = {
  select(options: readonly SelectOption[], opts?: SelectOpts): Promise<string | readonly string[]>;
  input(
    prompt: string,
    opts?: { initial?: string; confirms?: boolean; paste?: boolean; note?: string },
  ): Promise<string>;
  typed(prompt: string, spec: TypedSpec & { optional: true }): Promise<string | null>;
  typed(prompt: string, spec: TypedKind & { optional?: never; confirms?: true }): Promise<string>;
  typed(prompt: string, spec: TypedSpec): Promise<string | null>;
  press(key: string, registry: Registry, ctx: MenuContext, handlers: Handlers): MenuAction | null;
  observe(action: MenuAction | null): void;
};

type Waiter = {
  resolve: (value: string | readonly string[]) => void;
  reject: (reason: unknown) => void;
};

export function createMenuController(bind: MenuBind): MenuController {
  let waiter: Waiter | null = null;

  function replaceWaiter(resolve: Waiter['resolve'], reject: Waiter['reject']): void {
    if (waiter !== null) waiter.reject(new MenuCancel());
    waiter = { resolve, reject };
  }

  function observe(action: MenuAction | null): void {
    if (action?.settle?.type === 'resolve') {
      const current = waiter;
      waiter = null;
      current?.resolve(action.settle.value);
      return;
    }
    if (action?.settle?.type === 'cancel') {
      const current = waiter;
      waiter = null;
      current?.reject(new MenuCancel());
    }
  }

  function select(
    options: readonly SelectOption[],
    opts?: SelectOpts,
  ): Promise<string | readonly string[]> {
    const multiple = opts?.multiple === true;
    return new Promise((resolve, reject) => {
      replaceWaiter((value) => {
        if (multiple) {
          resolve(typeof value === 'string' ? [value] : value);
          return;
        }
        if (typeof value !== 'string') {
          reject(new MenuCancel());
          return;
        }
        resolve(value);
      }, reject);
      bind.write(
        pushSelect(
          bind.read(),
          options,
          multiple,
          opts?.prompt ?? 'Select',
          opts?.initial,
          opts?.confirms === true,
          opts?.note,
        ),
      );
    });
  }

  function input(
    prompt: string,
    opts?: { initial?: string; confirms?: boolean; paste?: boolean; note?: string },
  ): Promise<string> {
    return new Promise((resolve, reject) => {
      replaceWaiter((value) => {
        if (typeof value !== 'string') {
          reject(new MenuCancel());
          return;
        }
        resolve(value);
      }, reject);
      bind.write(
        pushInput(
          bind.read(),
          prompt,
          opts?.initial,
          opts?.confirms === true,
          opts?.paste === true,
          opts?.note,
        ),
      );
    });
  }

  function typed(prompt: string, spec: TypedSpec & { optional: true }): Promise<string | null>;
  function typed(prompt: string, spec: TypedKind & { optional?: never; confirms?: true }): Promise<string>;
  function typed(prompt: string, spec: TypedSpec): Promise<string | null>;
  function typed(prompt: string, spec: TypedSpec): Promise<string | null> {
    return new Promise((resolve, reject) => {
      replaceWaiter((value) => {
        if (typeof value !== 'string') {
          reject(new MenuCancel());
          return;
        }
        resolve(value === '' ? null : value);
      }, reject);
      bind.write(pushTyped(bind.read(), prompt, spec));
    });
  }

  function press(key: string, registry: Registry, ctx: MenuContext, handlers: Handlers): MenuAction | null {
    const current = bind.read();
    if (current.type !== 'menu') return null;
    const action = pressMenu(current, key, registry, ctx, handlers);
    if (action === null) return null;
    bind.write(action.overlay);
    observe(action);
    return action;
  }

  return { select, input, typed, press, observe };
}

export type MenuSurface = Pick<MenuController, 'select' | 'input' | 'typed'> & {
  toggle(menuId?: string): void;
  close(): void;
  summon(route: string, entry?: string): void;
  offered(route: string): boolean;
  offeredRows(): KeyBinding[];
  isOpen(): boolean;
  wait<T>(read: Promise<T>): Promise<T>;
};

let attached: MenuSurface | null = null;

export function attachMenu(surface: MenuSurface | null): void {
  attached = surface;
}

function typed(prompt: string, spec: TypedSpec & { optional: true }): Promise<string | null>;
function typed(prompt: string, spec: TypedKind & { optional?: never; confirms?: true }): Promise<string>;
function typed(prompt: string, spec: TypedSpec): Promise<string | null>;
function typed(prompt: string, spec: TypedSpec): Promise<string | null> {
  if (attached === null) return Promise.reject(new MenuCancel());
  return attached.typed(prompt, spec);
}

export const menu = {
  select(
    options: readonly SelectOption[],
    opts?: SelectOpts,
  ): Promise<string | readonly string[]> {
    if (attached === null) return Promise.reject(new MenuCancel());
    return attached.select(options, opts);
  },
  input(
    prompt: string,
    opts?: { initial?: string; confirms?: boolean; paste?: boolean; note?: string },
  ): Promise<string> {
    if (attached === null) return Promise.reject(new MenuCancel());
    return attached.input(prompt, opts);
  },
  typed,
  toggle(menuId?: string): void {
    attached?.toggle(menuId);
  },
  close(): void {
    attached?.close();
  },
  summon(route: string, entry?: string): void {
    attached?.summon(route, entry);
  },
  offered(route: string): boolean {
    return attached?.offered(route) ?? false;
  },
  offeredRows(): KeyBinding[] {
    return attached?.offeredRows() ?? [];
  },
  isOpen(): boolean {
    return attached?.isOpen() ?? false;
  },
  wait<T>(read: Promise<T>): Promise<T> {
    return attached === null ? read : attached.wait(read);
  },
};
