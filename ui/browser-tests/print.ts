export function underPrintRules(inspect: string): string {
  return `(() => {
  const printRules = Array.from(document.styleSheets)
    .flatMap((sheet) => { try { return Array.from(sheet.cssRules); } catch { return []; } })
    .filter((rule) => rule instanceof CSSMediaRule && rule.conditionText === 'print')
    .flatMap((rule) => Array.from(rule.cssRules).map((inner) => inner.cssText));
  const style = document.createElement('style');
  style.textContent = printRules.join('\\n');
  document.head.appendChild(style);
  try {
    return (${inspect});
  } finally {
    style.remove();
  }
})()`;
}

export const COUNT_PRINTS = 'window.print = () => { globalThis.__printed = (globalThis.__printed ?? 0) + 1; }; globalThis.__printed = 0';
