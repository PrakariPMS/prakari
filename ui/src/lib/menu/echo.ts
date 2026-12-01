import type { MenuScreen, Registry } from './model.ts';

export function menuEcho(screen: MenuScreen | null, registry: Registry): string {
  if (screen === null) return '';
  const crumbs = screen.crumbs.slice(1);
  const path = crumbs.map((crumb) => crumb.id === 'find' ? '/' : crumb.label).join(' › ');
  const keys = crumbs.map((crumb) => registry[crumb.id]?.key ?? '').filter((key) => key !== '').join(' ');
  const prefix = crumbs.some((crumb) => crumb.id === 'find') || keys === '' ? '' : keys + ' · ';
  return prefix + [path, screen.filter, screen.echo === undefined ? '' : '→ ' + screen.echo.text].filter((part) => part !== '').join(' ');
}
