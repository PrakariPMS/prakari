# ADR 0006: Bundle Inter for UI typography and use monospace selectively

- Status: Accepted
- Date: 2026-11-08
- Decider: project owner
- Related: [ADR 0001](0001-frontend-architecture.md)

## Context

Prakari's appointment book, clinical records, ledgers, and forms must remain readable during sustained use on office workstations. ADR 0001 uses Electron and the same web UI for browser clients on the office LAN. Typography must work without internet access and provide consistent typefaces and text metrics across supported platforms. Rasterization can still differ by operating system and display.

The UI currently uses Inter for general text and JetBrains Mono for selected times, codes, and identifiers. Both are requested from Google Fonts in `ui/index.html`; the CSS has system fallbacks. The base text size is 13px, with some schedule and detail text at 10.5–11.5px.

The [WhatFontIs web-safe fonts article](https://www.whatfontis.com/blog/web-safe-fonts-list-css-font-stacks-website/) prompted this review. Its advice about fallback stacks is useful, but preinstalled fonts are not universally available and do not guarantee identical layout or accessibility. Font size, weight, spacing, contrast, character differentiation, and zoom behavior matter alongside the typeface.

## Decision

1. **Keep Inter as the primary application typeface.** Use it for navigation, controls, patient names, clinical text, and tables. It already fits the UI; replacing it with Arial, Tahoma, or Verdana offers no demonstrated usability improvement. Serif and display fonts may be chosen separately for document templates when appropriate.
2. **Ship font assets with the application.** Bundle Inter and JetBrains Mono with their required license notices and serve them from the same origin as the UI. Desktop and LAN browser clients must obtain the fonts without contacting Google Fonts or another external font service. Include only the weights, styles, and language coverage we need.
3. **Retain fallback stacks.** Keep the shared `--font-ui` and `--font-mono` tokens, ending in `sans-serif` and `monospace` respectively. System fallbacks preserve readability when a bundled font fails or lacks a glyph; their different metrics must be accommodated by the layout.
4. **Use JetBrains Mono selectively.** Reserve it for codes, identifiers, or other values where character differentiation or equal character widths help scanning. Use Inter with `font-variant-numeric: tabular-nums` for times and amounts when equal digit widths are sufficient. Numeric alignment alone does not require monospace text.
5. **Prioritize comfortable reading over fitting more text.** Trial a 14px equivalent base for general text and controls, with larger patient names and critical details. Audit the existing 10.5–11.5px text. Smaller secondary labels require validation with representative content and users at typical workstation distances. These sizes are design starting points, not accessibility thresholds. Express the type scale in relative units and preserve zoom support.
6. **Validate typography in representative workflows.** Review the appointment book, clinical details, forms, and financial tables with long names, codes containing easily confused characters, and realistic amounts. Check supported platforms, 200% zoom, a fresh launch without internet access, and forced font failure. Essential information and controls must remain readable and usable without unintended clipping or overlap.

## Alternatives considered

- **Use native system UI fonts as the primary stack.** Avoids shipping font assets and feels native, but changes the typeface and text metrics between platforms. Bundled Inter better supports consistent schedule and table layouts.
- **Standardize on traditional web-safe fonts.** Arial and Helvetica are useful fallbacks; Verdana offers generous spacing but takes more room in dense views. Their availability varies, and none removes the need for readability and layout testing.
- **Continue loading fonts from Google Fonts.** Convenient during development, but leaves the preferred typography dependent on internet access and an external service.
- **Use monospace for all structured data.** Provides equal character widths but consumes space unnecessarily for ordinary text. Tabular numerals address digit alignment without changing the whole typeface.

## Consequences

- Font files and license notices become maintained build assets, with a small increase in application size.
- Font loading becomes independent of internet availability; fallback behavior still needs testing.
- Larger text may require more space or revised information hierarchy in dense screens. Final sizes follow usability review.
- Implementation remains pending: replace the Google Fonts links, bundle the assets, separate numeric alignment from `.mono`, and review the text scale. This ADR records the decision; it does not establish that those changes or checks have been completed.
