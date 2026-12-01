export class StubElement {
  isContentEditable = false;
  open = false;
  attributes = new Set<string>();
  inSummary = false;

  hasAttribute(name: string): boolean {
    return this.attributes.has(name);
  }

  closest(selector: string): StubElement | null {
    if (selector !== 'summary') throw new Error(`unsupported selector ${selector}`);
    return this.inSummary ? this : null;
  }

  matches(selector: string): boolean {
    if (selector !== ':open') throw new Error(`unsupported selector ${selector}`);
    return this.open;
  }
}

export class StubInput extends StubElement {
  type = 'text';
}

export class StubTextArea extends StubElement {}

export class StubSelect extends StubElement {}

export class StubButton extends StubElement {}

export class StubAnchor extends StubElement {}

export function installDomStubs(): void {
  Object.assign(globalThis, {
    HTMLElement: StubElement,
    HTMLInputElement: StubInput,
    HTMLTextAreaElement: StubTextArea,
    HTMLSelectElement: StubSelect,
    HTMLButtonElement: StubButton,
    HTMLAnchorElement: StubAnchor,
  });
}
