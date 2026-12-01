---
name: Prakari
description: Practice management for dental offices, built for all-day use at the front desk and chairside.
colors:
  console-cobalt: "#2f5bd3"
  cobalt-wash: "color-mix(in srgb, #2f5bd3 12%, #ffffff)"
  cobalt-deep: "color-mix(in srgb, #2f5bd3 70%, #000000)"
  cobalt-line: "color-mix(in srgb, #2f5bd3 45%, #ffffff)"
  now-red: "#e5161d"
  alert-brick: "#b42318"
  alert-wash: "#fef3f2"
  alert-line: "#fecdca"
  caution-ink: "#8a5a00"
  caution-wash: "#fdf1d8"
  role-hygienist: "#17877b"
  role-dentist: "#3730a3"
  ground: "#f6f7f9"
  surface: "#ffffff"
  hairline: "#e4e7ec"
  ink: "#12151c"
  secondary-ink: "#4b5263"
  muted-ink: "#5b6170"
  hover-wash: "#f1f3f7"
  chip-fill: "#f1f2f5"
  chip-line: "#e0e3ea"
  done-fill: "#eef0f3"
  chart-stage: "#eceef2"
  tooth-ivory: "#f3eee3"
  root-dentin: "#e7d7b9"
  tooth-line: "#8a8577"
  fill-existing: "#9aa1b0"
  fill-completed: "#6b8ae0"
typography:
  figure:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "22px"
    fontWeight: 600
    lineHeight: "28px"
    fontFeature: "'tnum'"
  headline:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "18px"
    fontWeight: 700
    lineHeight: "24px"
    letterSpacing: "-0.015em"
  title:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "16px"
    fontWeight: 650
    letterSpacing: "-0.01em"
  figure-small:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "20px"
    fontWeight: 600
    lineHeight: "28px"
    fontFeature: "'tnum'"
  body:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.4
  body-small:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: "16px"
  label:
    fontFamily: "Inter, system-ui, -apple-system, 'Segoe UI', sans-serif"
    fontSize: "11px"
    fontWeight: 600
    letterSpacing: "0.04em"
  mono:
    fontFamily: "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, monospace"
    fontSize: "12px"
    fontWeight: 400
    fontFeature: "'tnum'"
rounded:
  key: "4px"
  card: "8px"
  panel: "12px"
  pill: "999px"
spacing:
  space-1: "4px"
  space-2: "8px"
  space-3: "12px"
  space-4: "16px"
  space-5: "24px"
  space-6: "32px"
components:
  button:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.card}"
    padding: "0 10px"
    height: "32px"
  button-hover:
    backgroundColor: "{colors.hover-wash}"
  button-primary:
    backgroundColor: "{colors.console-cobalt}"
    textColor: "{colors.surface}"
    rounded: "{rounded.card}"
    padding: "0 10px"
    height: "32px"
  button-primary-hover:
    backgroundColor: "{colors.cobalt-deep}"
  button-on:
    backgroundColor: "{colors.cobalt-wash}"
    textColor: "{colors.cobalt-deep}"
    rounded: "{rounded.card}"
    height: "32px"
  panel-card:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.panel}"
    padding: "12px 14px"
  pill:
    backgroundColor: "{colors.chip-fill}"
    textColor: "{colors.secondary-ink}"
    rounded: "{rounded.pill}"
    padding: "0 10px"
    height: "24px"
  pill-warning:
    backgroundColor: "{colors.caution-wash}"
    textColor: "{colors.caution-ink}"
    rounded: "{rounded.pill}"
    height: "24px"
  pill-alert:
    backgroundColor: "{colors.alert-wash}"
    textColor: "{colors.alert-brick}"
    rounded: "{rounded.pill}"
    height: "24px"
  menu-row-highlighted:
    backgroundColor: "{colors.cobalt-wash}"
    textColor: "{colors.ink}"
    rounded: "{rounded.card}"
    height: "40px"
  key-cap:
    backgroundColor: "{colors.ground}"
    textColor: "{colors.ink}"
    typography: "{typography.mono}"
    rounded: "{rounded.key}"
    padding: "1px 5px"
  avatar:
    backgroundColor: "{colors.cobalt-wash}"
    textColor: "{colors.role-dentist}"
    rounded: "{rounded.pill}"
    size: "32px"
  panel-footer:
    backgroundColor: "#fbfbfc"
    padding: "12px 16px"
  glance-figure:
    textColor: "{colors.ink}"
    typography: "{typography.figure-small}"
    padding: "10px 14px"
  toast:
    backgroundColor: "{colors.ink}"
    textColor: "{colors.surface}"
    rounded: "{rounded.card}"
    padding: "10px 14px"
---

# Design System: Prakari

From `ui/`, `npm run snapshot -- --out-dir <dir>` writes one PNG of each screen at 1280 and 1600 wide, and the chart screens again under the dark colour scheme.
Look at a UI change in both themes before review.

## Overview

**Creative North Star: "The Quiet Console"**

Prakari is a control surface for people who run a dental office from it all day. The console stays calm so the few things that must be noticed are: the red line marking now, an allergy or premed pill, the cobalt outline of what is selected. Everything else is a white panel on a pale gray ground, separated by tone and a hairline, set in Inter at reading size.

The intended mood is warm, practical and legible. Warmth comes from plain-spoken labels, generous line height, soft corners and the ivory and dentin of the tooth chart, not from tinted neutrals: the shipped neutrals are cool grays. Practical means every control says what it does and every keyboard path has a visible mouse path. Legible means sustained reading wins over fitting more on screen (ADR 0006).

Depth is layered: the ground, the surface panels on it, and an occasional overlay. Tone does the separating, and shadows stay ambient. Controls feel tactile and confident: bordered buttons with a visible hover, a filled cobalt button for the one primary action, a tinted "on" state for toggles, and an unmistakable 2px cobalt ring for focus and selection.

**Key Characteristics:**
- Pale cool-gray ground, white panels, 1px hairlines.
- One accent, Console Cobalt, carrying selection, focus, toggled state and the primary action.
- Meaning colors are separate from the accent: Now Red for the clock, Alert Brick for clinical and financial alerts, caution amber for warnings, teal and indigo for hygienist and dentist roles.
- Inter for everything readable; JetBrains Mono only where characters must be told apart (times, codes, chart numbers, key caps).
- Soft-edged shapes: 8px controls and cards, 12px panels, fully round pills.

## Colors

A cool neutral field with one cobalt accent and a small set of reserved meaning colors; the tooth chart brings its own ivory material palette.

### Primary
- **Console Cobalt** (`console-cobalt`): the single accent. The filled primary button (Find opening, Sign in), the 2px focus ring and selected-card outline, the active date and the current menu crumb. Its tints do the quieter work: **Cobalt Wash** fills a highlighted menu row or a toggled-on button, **Cobalt Line** outlines toggled-on controls and the current visit, **Cobalt Deep** is text on Cobalt Wash and the primary button's hover.

### Secondary
- **Now Red** (`now-red`): the current-time line and its time badge on the appointment book. Nothing else.
- **Alert Brick** (`alert-brick` on `alert-wash`, outlined `alert-line`): allergies, premedication, anticoagulants and other alerts in the chart banner, and refusals. An alert pill carries a filled dot; an alert whose answer is unknown uses a dashed outline.
- **Caution Amber** (`caution-ink` on `caution-wash`): warnings (Waiting time, Planned status) and the hatch colour of planned work on the chart.

### Tertiary
- **Hygienist Teal** (`role-hygienist`) and **Dentist Indigo** (`role-dentist`): the clinician-time strips on appointment cards and the legend above the book. They identify who, not status.
- **Appointment type tints**: five fixed fill/ink/border triples by type, kept in code (`ui/src/lib/layout.ts` `LEGEND`): Hygiene / recall teal, Restorative blue, Crown / endo violet, New patient / exam amber, Emergency rose. An unknown type colour gets an ink-mixed border.

### Neutral
- **Ground** (`ground`): the page behind every panel.
- **Surface** (`surface`): panels, cards, menus, inputs, the command bar.
- **Hairline** (`hairline`): every panel border, divider and default button outline.
- **Ink** (`ink`): primary text; also the toast background.
- **Secondary Ink** (`secondary-ink`): pill text, menu glyphs, crumbs.
- **Muted Ink** (`muted-ink`): panel titles, hints, checked-out and no-show cards, empty-state lines.
- **Hover Wash**, **Chip Fill** / **Chip Line**, **Done Fill**: hover rows, neutral pills, checked-out appointments.

### Chart material
- **Chart Stage** behind the odontogram, **Tooth Ivory** crowns, **Root Dentin** roots, **Tooth Line** outlines. **Existing** work fills slate (`fill-existing`), **completed** work fills soft cobalt (`fill-completed`), **planned** work is amber hatch, **conditions** are an amber-brown dot pattern, missing teeth are near-black.

### Named Rules
**The One Accent Rule.** Cobalt means "selected, focused, on, or the primary action." It never marks status, role or alert.

**The Reserved Red Rule.** Now Red is the clock only. Alerts use Alert Brick, which is darker and always sits on its wash with a dot or outline, so a red element is never ambiguous.

## Typography

**Body Font:** Inter (with system-ui, -apple-system, Segoe UI, sans-serif)
**Label/Mono Font:** JetBrains Mono (with ui-monospace, SFMono-Regular, Menlo, monospace)

**Character:** Inter carries names, clinical text, controls and tables at an even, unshowy weight; JetBrains Mono appears only where a 1 must not look like an l, or digits must line up in a column.

### Hierarchy
- **Figure** (600, 22px, tabular): the summary numbers in perio and report cards (depth, BOP, CAL, sites).
- **Figure small** (600, 20px, tabular): the At a Glance figures on the chart rail (approved refresh).
- **Headline** (700, 18px, 24px line, -0.015em): the patient name in the chart banner.
- **Title** (650, 16px, -0.01em): menu and dialog headings. The brand mark in the top bar is 700 at 17px, -0.02em.
- **Body** (400, 13px, 1.4): the base for every screen, buttons included; detail values step up to 600.
- **Body small** (400, 12px, 16px line): secondary lines, hints, crumbs, appointment-card provider lines.
- **Label** (600, 11px, 0.04em, uppercase, Muted Ink): panel titles such as TODAY, RECALL, MEDICAL.
- **Mono** (400, 11 to 13px, tabular): appointment times, chart number C-1001, CDT codes, tooth-row annotations, key caps.

### Named Rules
**The Mono Earns It Rule.** Use JetBrains Mono only for identifiers, codes and times where character differentiation matters. Amounts and plain numbers use Inter with tabular numerals.

**The Reading Floor Rule.** Body text is 13px today with a 14px trial pending (ADR 0006). Nothing new goes below 11px; the existing 10 to 11.5px schedule and chart text is under audit, not a precedent.

## Layout

Desktop-first workstation layout. The appointment book screen has a single top bar (brand, office select, date navigation, view toggles, actions), then three columns: a 264px left rail of summary panels, the operatory grid, and a 320px detail panel, so four operatories are fully visible at 1280px with no horizontal scroll. The chart screen puts the odontogram stage on the left and a column of summary cards on the right (`--rail-w` 320px, 280px below 1440px) that scrolls on its own, with a tooth panel below the stage.

Permission design rules live in `docs/design/permissions.md`.

The command bar is one row pinned edge to edge along the bottom of every screen (45px, a top hairline, no shadow); toasts sit 8px above it. The command menu opens centred near the top (max 520px) over a dimmed scrim.

Spacing is a 4px-based scale (4, 8, 12, 16, 24, 32). Panels use 12px vertical and 14px horizontal padding; gaps between panels are 16px. The clinician-time key lives in the grid's top-left corner, not in a strip of its own; every row of chrome above the grid costs schedule hours. Breakpoints in use: 1439px (narrower rail, shortened toolbar date), 1199px, and 900px (single-column fallback).

### Named Rules
**The Hours Rule.** Every row of chrome above the appointment grid costs schedule hours. Shorten labels, turn toggles into named icon buttons, and put keys in space the grid already wastes before letting a toolbar wrap or adding a strip. At 1600×900 the grid shows at least five hours.

## Elevation & Depth

Depth is tonal first: Ground, then Surface panels, then overlays. Panels at rest carry a 1px hairline and a barely visible ambient shadow; the shadow is never the thing that separates them. Lift is reserved for things that are moving or temporarily above the page: a hovered or dragged appointment card, the command menu, popovers. In the chart's dark theme the resting shadow is removed entirely. Text colour follows the theme scope: `.chart-theme` sets `color: var(--ink)` itself, so every overlay card, menu, toast and command bar inside it reads in the dark ink instead of inheriting the light ink from `body`, which sits outside the scope.

### Shadow Vocabulary
- **Resting** (`box-shadow: 0 1px 2px rgba(16, 24, 40, 0.06)`): panels, cards at rest.
- **Card hover** (`box-shadow: 0 6px 16px rgba(16, 24, 40, 0.14), 0 1px 2px rgba(16, 24, 40, 0.08)`): an appointment card under the pointer.
- **Overlay** (`box-shadow: 0 16px 40px rgba(16, 24, 40, 0.16)`): the command menu, context menus and popovers.
- **Focus halo** (`box-shadow: 0 0 0 2px <cobalt wash>`): around a focused text field, with the border turning cobalt.

### Named Rules
**The Tone-Before-Shadow Rule.** If two areas need separating, change the surface tone or add a hairline. Add shadow only when the element is lifted by state.

**The Hatch Means Something Rule.** Diagonal hatch marks a deliberate exception: a blockout, a no-show, planned work on the chart. Closed hours are a flat tone (Chip Fill), never hatched.

## Shapes

Soft-edged and consistent. Controls, appointment cards, inputs, menu rows and toasts use an 8px corner. Panels and the command menu use 12px. The command bar has square corners. Status pills and crumbs are fully round. Key caps are 4px. The appointment card's clinician strip is a 4px bar with 2px rounding. The only sharp-edged forms are the grid itself and the chart's drawn teeth.

## Components

### Buttons
Tactile and confident: always bordered, always a visible hover.
- **Shape:** 8px corner, 32px tall in toolbars (36px on the sign-in form), 10px side padding, 13px weight 500.
- **Default:** Surface fill, Hairline border, Ink text. Hover fills Hover Wash.
- **Primary:** Console Cobalt fill and border, white text. Hover darkens to Cobalt Deep. One per screen region; the demo sign-in card and the list on the page shown without `schedule.view` list equal choices and have no primary or highlighted row.
- **On (toggle):** Cobalt Wash fill, Cobalt Line border, Cobalt Deep text, used for segmented choices like Day / Week and Operatory / Provider.
- **Focus:** 2px Console Cobalt outline, 2px offset.
- **Disabled:** Muted Ink text (or 60% opacity on the primary), default cursor.
- **Role rows (demo sign-in):** a column of default buttons (Surface fill, Hairline border, 8px corner, Hover Wash on hover, Muted Ink when disabled), at least 44px tall with a 2px gap. Each row pairs a mono key cap (rows 1 to 9 only), the role name in 13px weight 600 Ink, and a 12px Secondary Ink purpose line beneath.

### Chips
- **Pill:** 24px tall, fully round, Chip Fill with Chip Line border, Secondary Ink 12px weight 600. Used for patient facts in the chart header (ASA II, BP, balance, insurance, recall).
- **Warning:** Caution Wash fill, Caution Amber text and a 35% amber border.
- **Alert:** Alert Wash fill, Alert Brick text, 1.5px Alert Line border and a leading 6px filled dot. Unknown answers use a dashed border.

### Basis mark

A derived money figure says what it rests on. **Estimate** (`est.`), **From EOB** (`EOB`) and **Unknown** (`unknown`) follow the figure as a 12px Secondary Ink word; `unknown` is Muted Ink with a dashed underline and no figure. The mark's `title` and accessible name carry the server's reason. A figure with no mark is a recorded or posted fact. The mark is a word, never a colour: cobalt, amber and brick keep their meanings. The server sends the mark with the figure; the UI never derives one.

### Cards / Containers
- **Panel card:** Surface, 1px Hairline, 12px corner, resting shadow, 12px 14px padding, an uppercase Label title above 8px of space.
- **Sign-in card:** centred on Ground, Surface, 1px Hairline, 12px corner, resting shadow, 24px padding, 16px vertical gap, and a 20px (`-0.02em` tracking) heading (`max-width` 360px for the database login form with one primary Sign in button; 480px in demo mode with the column of role rows and no primary).
- **Appointment card:** positioned inside the operatory column, filled with the appointment type tint and its border, 8px corner, a clinician strip on the left edge, a 600-weight name, mono time and a provider line. Hover lifts; selected gets a 2px Console Cobalt outline and rises 1px; the current visit gets an inset Cobalt Line ring; checked out turns Done Fill with Muted Ink; no-show is struck through on a hatch.

### Inputs / Fields
- **Style:** 36px tall, 1px Hairline, 8px corner, transparent fill, inherited 13px Inter.
- **Focus:** border turns Console Cobalt with a 2px Cobalt Wash halo.

### Navigation
- **Top bar:** one row at 1280px and wider. Brand mark, office select, date stepper (‹ Today ›), the date in 600 weight (`Monday, November 16, 2026`, shortened to `Mon, Nov 16, 2026` below 1440px), segmented toggles; then, pushed right, Find patient, the one primary (Find opening), icon toggles for density and privacy (accessible name, tooltip, Cobalt Wash when on), Menu, and the account. Without `schedule.view` the bar hides the date stepper, Today, the date label, Day/Week, Operatory/Provider, Find opening and density, keeps the brand, office select, Menu and account, shows Find patient and Privacy only when offered with `patient.view`, and carries no primary button. A view that changes behaviour says so inside its own toggle (`Provider · read only`). Find patient, Find opening and Menu show key caps. Sign out sits in a menu on the account circle (32px, accent wash). The circle shows the signed-in user's initials from the session user name (`Front Desk` is FD, `Dr. Naomi Abernathy` is DA). Its accessible name stays Account. An empty user name shows no letters. The session carries no role, so the circle is not tinted hygienist or dentist.
- **Grid corner:** the clinician-time key (`▮ Hyg ▮ Dent`, 11px, 4px role swatches) sits in the top-left corner above the time column. There is no legend strip.
- **Operatory header (built):** a cobalt-wash number disc, the chair name and hours booked, then the initials of today's clinicians as small overlapping circles tinted by role.
- **Mini month (built):** first card of the day book rail. 26px day cells, Console Cobalt fill on the selected day, muted closed days, faint days outside the month. The 3px amber attention dot is not drawn; nothing computes which days need attention.
- **Command menu:** centred card with a title, round crumbs (the current one in Cobalt Wash), a filter field, and 40px rows. The highlighted row fills Cobalt Wash and its glyph turns cobalt; every row shows its key cap. A row that cannot act, for lack of a permission or because the record's state forbids it, is never highlighted: label in Muted Ink at weight 400, its reason as the hint, key cap in Muted Ink. Both kinds look the same.

### Command Bar (signature)
One row pinned edge to edge along the bottom of every screen: the current patient (name plus mono chart number) on the left, the quick line or the menu echo in the middle, the entry date on the right. Quick-line messages open above the row only while there is one, up to 30% of the window height. A quiet "working" note fades in at the right end after 150ms if a command is still running.

### Key Cap (signature)
Small mono caps (Ground fill, Hairline border, 4px corner, 12px JetBrains Mono) beside every menu row and button that has a shortcut: Esc, P, ⌘K. They make the keyboard path visible next to the mouse path.

### Toast
Ink background, 13px text in the on-ink token (white in light, Ground in the dark chart theme), 8px corner, centred, 8px above the command bar. It confirms what just happened and may carry an Undo. A failure the user sees is a sentence; a code never is. A stale surface carries an alert notice until it is read again.

### Visit Detail Panel (built)
The day book's right panel when a visit is selected, read top to bottom in the order the front desk needs it.
- **Head:** patient name (Headline), an identity line (age from `birth_date` against the book date, `DOB` and that date, the mono chart number, the plan name), the balance line and the lab line when the day book card carries them, alert pills (the card's `alerts`, or one `Medical alert` pill when `alerts` is empty and `medical_alert` is true), and a `Chart Enter` button. A null birth date, plan or balance is omitted. The lab field rides on `schedule.view`, which the day book read itself requires, so it is never null for lack of that permission for a reader who can see the book. A cancelled visit's card carries `lab: null`, as the chart summary hides a cancelled visit's delivery when appointment status is `cancelled`.
- **Visit:** a key–value list (Time in mono with the length, Chair and type, Provider) in 76px / 1fr columns, then the visit track.
- **Visit track:** five steps (Booked, Confirmed, Waiting, In chair, Out) on a 2px line. Done steps are filled Console Cobalt with a cobalt line behind them; the current step is a white dot with a cobalt ring and a 3px Cobalt Wash halo, its label in Ink 600; later steps are grey. The steps come from the visit's state, never from the screen.
- **Planned for this visit:** when the card's `items` is not empty, a Label-style title and one line per item, then a `Patient` line: the label `Patient`, then the summed figure with its mark (`$250.00 est.`, `$250.00 EOB`), or `unknown` with its dashed treatment and note when any item is unknown. Only items whose `estimate_basis` is not null are summed, because a null basis means the server withheld the figure. The line is hidden when every `estimate_basis` is null.
- **Action footer:** pinned to the bottom on a slightly darker surface (`#fbfbfc`) with a hairline above: one secondary and one primary button, 36px tall, each with its key cap. The primary names the next step for the visit's state (`Seat in Op 1`) and comes from `allowed_actions`.

### At a Glance Card (approved refresh)
First card of the chart rail. A panel card whose body is a 2×2 grid of figures divided by hairlines and running edge to edge: a Label-style caption (11px, 600, Muted Ink), the figure (20px, 600, tabular), and a 12px Secondary Ink line beneath. An empty figure reads in muted 15px (`None booked`) and offers its action as a small button with a key cap (`Book B`). It takes the neutral status the chart banner used to carry, so the banner keeps alerts and warnings only.

## Do's and Don'ts

`ui/src/design-rules.test.ts` fails when a screen file adds a raw colour or a literal font size, and when a text ink or a meaningful mark misses its contrast ratio on a surface it sits on.

### Do:
- **Do** separate areas with tone and 1px Hairline first; use the resting shadow, never a heavier one, on panels at rest.
- **Do** keep Console Cobalt for selection, focus, toggled-on state and one primary action per region.
- **Do** put a key cap next to any control that has a shortcut.
- **Do** use JetBrains Mono for times, chart numbers and codes, and Inter with tabular numerals for amounts.
- **Do** use the 4px spacing scale and the 8px / 12px / round corner set.
- **Do** show alerts as Alert Brick pills with a dot, and unknown answers with a dashed border.
- **Do** keep each toolbar on one row at 1280px and up; shorten labels or use icon toggles with an aria-label and title before letting it wrap.
- **Do** lead any patient-facing panel with the patient's alerts, before visit or money details.
- **Do** pin a panel's next action to its bottom edge, with one primary named for the step it takes.

### Don't:
- **Don't** use Now Red for anything but the current-time line.
- **Don't** use cobalt to mean a status, a role or an alert.
- **Don't** introduce text below 11px. `ui/src/design-rules.test.ts` keeps the existing sizes under audit and rejects a new one.
- **Don't** add hard-coded hex colours in components; add or reuse a token in `ui/src/app.css`.
- **Don't** lift a panel with shadow to separate it; lift only on hover, drag or overlay.
- **Don't** add a strip or second toolbar row above the appointment grid for keys, hints or legends.
- **Don't** put neutral status chips (balance, coverage, recall) in the chart banner where they can push an alert to a second row.
