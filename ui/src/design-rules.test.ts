import assert from 'node:assert/strict';
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';
import { COLOUR_ALLOWANCE, CONTRAST_EXCEPTIONS, FONT_SIZE_ALLOWANCE, READING_FLOOR_ALLOWANCE } from './design-allowlist.ts';
import {
  colourLiterals,
  colourRatchet,
  contrastOf,
  contrastProblems,
  contrastRatio,
  fontSizeHits,
  fontSizeRatchet,
  lengthPx,
  minimumRatio,
  parseHex,
  ratchetAll,
  readingFloorRatchet,
  resolveColour,
  rootFontPx,
  roundRatio,
  themeTokens,
  type ContrastKind,
  type Located,
  type ThemeName,
} from './design-rules.ts';

const SRC = dirname(fileURLToPath(import.meta.url));

type Cite = { file: string; selector: string | null; has: string };

type CheckedPair = {
  kind: ContrastKind;
  theme: ThemeName;
  inkTheme?: ThemeName;
  ink: string;
  surface: string;
  ratio: string;
  uses: Cite[];
};

const at = (file: string, selector: string | null, has: string): Cite => ({ file, selector, has });

const APP = 'ui/src/app.css';
const APP_SHELL = 'ui/src/App.svelte';
const BREAKGLASS = 'ui/src/lib/BreakglassReviewsCard.svelte';
const CLAIMS = 'ui/src/lib/ClaimsCard.svelte';
const DAY_SHEET = 'ui/src/lib/DaySheetCard.svelte';
const LAYOUT = 'ui/src/lib/layout.ts';
const LEDGER = 'ui/src/lib/LedgerCard.svelte';
const PATIENT = 'ui/src/lib/PatientCard.svelte';
const REPORT = 'ui/src/lib/ReportCard.svelte';
const CARD = 'ui/src/lib/Card.svelte';
const COMMAND_BAR = 'ui/src/lib/CommandBar.svelte';
const DAY_BOOK = 'ui/src/lib/DayBook.svelte';
const GRID = 'ui/src/lib/Grid.svelte';
const RAIL = 'ui/src/lib/Rail.svelte';
const SIDE_PANEL = 'ui/src/lib/SidePanel.svelte';
const CHART = 'ui/src/lib/chart/Chart.svelte';
const BANNER = 'ui/src/lib/chart/ChartBanner.svelte';
const ODONTOGRAM = 'ui/src/lib/chart/Odontogram.svelte';
const PERIO = 'ui/src/lib/chart/PerioGrid.svelte';
const QUICK_LINE = 'ui/src/lib/chart/QuickLine.svelte';
const TOOTH_PANEL = 'ui/src/lib/chart/ToothPanel.svelte';
const MENU = 'ui/src/lib/menu/Menu.svelte';
const KEY_LIST = 'ui/src/lib/menu/KeyList.svelte';

const CHART_HOSTED = [
  /^ui\/src\/app\.css$/,
  /^ui\/src\/App\.svelte$/,
  /^ui\/src\/lib\/chart\//,
  /^ui\/src\/lib\/menu\//,
  /^ui\/src\/lib\/(?:CommandBar|PatientCard|LedgerCard|ClaimsCard|BreakglassReviewsCard|DaySheetCard|ReportCard)\.svelte$/,
];

const BODY_INK = at(APP, 'html, body', 'color: var(--ink)');
const BODY_GROUND = at(APP, 'html, body', 'background: var(--ground)');
const SCREEN_INK = at(CHART, '.screen', 'color: var(--ink)');
const SCREEN_GROUND = at(CHART, '.screen', 'background: var(--ground)');
const BOARD_STAGE = at(CHART, '.board', 'background: var(--stage)');
const PANEL_CARD_SURFACE = at(APP, '.panel-card', 'background: var(--surface)');
const COMMAND_BAR_SURFACE = at(COMMAND_BAR, '.command-bar', 'background: var(--surface)');
const MENU_SURFACE = at(MENU, '.menu', 'background: var(--surface)');
const MENU_ROW_INK = at(MENU, '.row', 'color: var(--ink)');
const MENU_ROW_HI = at(MENU, '.row.hi', 'background: var(--accent-soft)');
const MENU_HINT = at(MENU, '.hint', 'color: var(--muted)');
const MENU_ECHO = at(MENU, '.step-echo', 'color: var(--accent-ink)');
const MENU_MARK = at(MENU, 'mark', 'color: var(--accent)');
const MENU_GLYPH_HI = at(MENU, '.row.hi .glyph', 'color: var(--accent)');
const TOOTH_ROW_INK = at(TOOTH_PANEL, '.row', 'color: var(--ink)');
const TOOTH_ROW_HOVER = at(TOOTH_PANEL, 'button.row:hover', 'background: var(--hover)');
const TOOTH_ROW_ON = at(TOOTH_PANEL, 'button.row.on', 'background: var(--accent-soft)');
const TOOTH_BY = at(TOOTH_PANEL, '.lead, .by', 'color: var(--secondary)');
const TOOTH_TAG = at(TOOTH_PANEL, '.lead.tag', 'color: var(--planned-ink)');
const TOOTH_NONE = at(TOOTH_PANEL, '.none', 'color: var(--muted)');
const PERIO_GHOST_DEF = at(PERIO, '.perio', '--perio-ghost: var(--ghost)');
const PERIO_MISSING_DEF = at(PERIO, '.perio', '--perio-missing: var(--done-fill)');
const PERIO_MISSING_CELL = at(PERIO, '.column.missing .cell, .cell:disabled', 'background: var(--perio-missing)');
const PERIO_SECONDARY_DEF = at(PERIO, '.perio', '--perio-secondary: var(--muted)');
const PERIO_READONLY_INK_DEF = at(PERIO, '.perio', '--perio-readonly-ink: var(--muted)');
const PERIO_READONLY_INK = at(PERIO, '.perio.readonly .cell, .perio.readonly .figure, .perio.readonly .number, .perio.readonly .legend, .perio.readonly .row-labels', 'color: var(--perio-readonly-ink)');
const PERIO_READONLY_WASH = at(PERIO, '.perio.readonly', 'background: var(--perio-readonly-wash)');

const MENU_DIMMED_INK = at(MENU, '.row.dimmed', 'color: var(--muted)');
const MENU_KEY_GROUND = at(MENU, '.key', 'background: var(--ground)');
const HYG_SWATCH = at(GRID, null, 'style:background="var(--role-hygienist)"');
const DENT_SWATCH = at(GRID, null, 'style:background="var(--role-dentist)"');
const CORNER_SURFACE = at(GRID, '.corner', 'background: var(--surface)');
const STRIP_HYG = at(CARD, null, "hygienist: 'var(--role-hygienist)'");
const STRIP_DENT = at(CARD, null, "dentist: 'var(--role-dentist)'");
const STRIP_PAINT = at(CARD, null, 'style:background={strip.color}');
const CARD_FILL = at(CARD, '.card', 'background-color: var(--fill)');
const TOAST_INK = at(APP_SHELL, '.toast', 'color: var(--on-ink)');
const CHART_THEME_INK = at(APP, '.chart-theme', 'color: var(--ink)');
const TOAST_SURFACE = at(APP_SHELL, '.toast', 'background: var(--ink)');
const MENU_PANEL = at(MENU, '.menu', 'background: var(--surface)');
const KEY_LIST_PANEL = at(KEY_LIST, '.panel', 'background: var(--surface)');
const COMMAND_BAR_PANEL = at(COMMAND_BAR, '.command-bar', 'background: var(--surface)');
const OVERLAY_PANELS = [MENU_PANEL, KEY_LIST_PANEL, COMMAND_BAR_PANEL, at(PATIENT, '.panel', 'background: var(--surface)'), at(LEDGER, '.panel', 'background: var(--surface)'), at(CLAIMS, '.panel', 'background: var(--surface)'), at(BREAKGLASS, '.panel', 'background: var(--surface)'), at(DAY_SHEET, '.panel', 'background: var(--surface)'), at(REPORT, '.panel', 'background: var(--surface)')];
const CHART_THEME_SHELL = at(APP_SHELL, null, "class:chart-theme={screen === 'chart'}");

const PAIRS: CheckedPair[] = [
  { kind: 'text', theme: 'light', ink: 'var(--on-ink)', surface: 'var(--ink)', ratio: '18.26', uses: [TOAST_INK, TOAST_SURFACE] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--on-ink)', surface: 'var(--ink)', ratio: '15.59', uses: [TOAST_INK, TOAST_SURFACE] },
  { kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--ground)', ratio: '17.04', uses: [BODY_INK, BODY_GROUND] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--ink)', surface: 'var(--ground)', ratio: '15.59', uses: [SCREEN_INK, SCREEN_GROUND] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--ink)',
    surface: 'var(--surface)',
    ratio: '18.26',
    uses: [at(DAY_BOOK, '.select, .btn', 'color: var(--ink)'), at(DAY_BOOK, '.select, .btn', 'background: var(--surface)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--ink)',
    surface: 'var(--surface)',
    ratio: '14.34',
    uses: [at(CHART, '.toast-primary button', 'color: var(--ink)'), at(CHART, '.toast-primary button', 'background: var(--surface)'), CHART_THEME_INK, ...OVERLAY_PANELS],
  },
  { kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--hover)', ratio: '16.44', uses: [TOOTH_ROW_INK, TOOTH_ROW_HOVER] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--ink)', surface: 'var(--hover)', ratio: '13.09', uses: [TOOTH_ROW_INK, TOOTH_ROW_HOVER] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--ink)',
    surface: 'var(--kbd-bg)',
    ratio: '16.43',
    uses: [at(DAY_BOOK, '.btn kbd, .account-item kbd', 'color: var(--ink)'), at(DAY_BOOK, '.btn kbd, .account-item kbd', 'background: var(--kbd-bg)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--ink)',
    surface: 'var(--kbd-bg)',
    ratio: '12.95',
    uses: [at(CHART, '.tabs kbd', 'color: var(--ink)'), at(CHART, '.tabs kbd', 'background: var(--kbd-bg)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--ink)',
    surface: 'var(--stage)',
    ratio: '15.72',
    uses: [at(PERIO, '.number', 'color: var(--ink)'), BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--ink)',
    surface: 'var(--stage)',
    ratio: '15.07',
    uses: [at(PERIO, '.number', 'color: var(--ink)'), BOARD_STAGE],
  },
  { kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--accent-soft)', ratio: '15.36', uses: [MENU_ROW_INK, MENU_ROW_HI] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--ink)', surface: 'var(--accent-soft)', ratio: '11.83', uses: [MENU_ROW_INK, MENU_ROW_HI] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--secondary)',
    surface: 'var(--ground)',
    ratio: '7.29',
    uses: [at(MENU, '.crumb', 'color: var(--secondary)'), at(MENU, '.crumb', 'background: var(--ground)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--secondary)',
    surface: 'var(--ground)',
    ratio: '11.19',
    uses: [at(MENU, '.crumb', 'color: var(--secondary)'), at(MENU, '.crumb', 'background: var(--ground)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--secondary)',
    surface: 'var(--surface)',
    ratio: '7.82',
    uses: [at(GRID, '.corner', 'color: var(--secondary)'), at(GRID, '.corner', 'background: var(--surface)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--secondary)',
    surface: 'var(--surface)',
    ratio: '10.29',
    uses: [at(CHART, '.tabs button', 'color: var(--secondary)'), at(CHART, '.tabs button', 'background: var(--surface)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--secondary)',
    surface: 'var(--chip-bg)',
    ratio: '6.98',
    uses: [at(APP, '.pill', 'color: var(--secondary)'), at(APP, '.pill', 'background: var(--chip-bg)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--secondary)',
    surface: 'var(--chip-bg)',
    ratio: '9.28',
    uses: [at(APP, '.pill', 'color: var(--secondary)'), at(APP, '.pill', 'background: var(--chip-bg)'), at(CHART, null, 'class="pill"')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--secondary)',
    surface: 'var(--stage)',
    ratio: '6.73',
    uses: [at(PERIO, '.row-labels', 'color: var(--secondary)'), BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--secondary)',
    surface: 'var(--stage)',
    ratio: '10.82',
    uses: [at(PERIO, '.row-labels', 'color: var(--secondary)'), BOARD_STAGE],
  },
  { kind: 'text', theme: 'light', ink: 'var(--secondary)', surface: 'var(--hover)', ratio: '7.04', uses: [TOOTH_BY, TOOTH_ROW_HOVER] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--secondary)', surface: 'var(--hover)', ratio: '9.40', uses: [TOOTH_BY, TOOTH_ROW_HOVER] },
  { kind: 'text', theme: 'light', ink: 'var(--secondary)', surface: 'var(--accent-soft)', ratio: '6.58', uses: [TOOTH_BY, TOOTH_ROW_ON] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--secondary)', surface: 'var(--accent-soft)', ratio: '8.49', uses: [TOOTH_BY, TOOTH_ROW_ON] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--muted)',
    surface: 'var(--surface)',
    ratio: '6.20',
    uses: [at(RAIL, '.weekdays', 'color: var(--muted)'), at(RAIL, '.stats', 'background: var(--surface)'), MENU_DIMMED_INK, MENU_PANEL],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--muted)',
    surface: 'var(--surface)',
    ratio: '7.22',
    uses: [TOOTH_NONE, PANEL_CARD_SURFACE, MENU_DIMMED_INK, MENU_PANEL],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--muted)',
    surface: 'var(--stage)',
    ratio: '5.33',
    uses: [at(PERIO, '.figure', 'color: var(--perio-secondary)'), PERIO_SECONDARY_DEF, BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--muted)',
    surface: 'var(--stage)',
    ratio: '7.59',
    uses: [at(PERIO, '.figure', 'color: var(--perio-secondary)'), PERIO_SECONDARY_DEF, BOARD_STAGE],
  },
  { kind: 'text', theme: 'light', ink: 'var(--muted)', surface: 'var(--accent-soft)', ratio: '5.21', uses: [MENU_HINT, MENU_ROW_HI] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--muted)', surface: 'var(--accent-soft)', ratio: '5.96', uses: [MENU_HINT, MENU_ROW_HI] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--muted)',
    surface: 'var(--done-fill)',
    ratio: '5.43',
    uses: [
      at(CARD, '.card.checked-out', 'color: var(--muted)'),
      at(CARD, '.card.checked-out', 'background-color: var(--done-fill)'),
      at(GRID, '.colhead.note-lane .sub', 'color: var(--muted)'),
      at(GRID, '.colhead.note-lane', 'background: var(--done-fill)'),
    ],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--secondary)',
    surface: 'var(--done-fill)',
    ratio: '6.85',
    uses: [
      at(GRID, '.colhead.note-lane .title', 'color: var(--secondary)'),
      at(GRID, '.colhead.note-lane', 'background: var(--done-fill)'),
    ],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--muted)',
    surface: 'var(--noshow-fill)',
    ratio: '5.68',
    uses: [at(CARD, '.card.noshow', 'color: var(--muted)'), at(CARD, '.card.noshow', 'background-color: var(--noshow-fill)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--muted)',
    surface: 'color-mix(in srgb, var(--ground) 82%, var(--done-fill))',
    ratio: '5.72',
    uses: [
      PERIO_READONLY_INK,
      PERIO_READONLY_INK_DEF,
      PERIO_READONLY_WASH,
      at(PERIO, '.perio', '--perio-readonly-wash: color-mix(in srgb, var(--ground) 82%, var(--done-fill))'),
    ],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--muted)',
    surface: 'color-mix(in srgb, var(--ground) 70%, #1a1e27)',
    ratio: '7.61',
    uses: [
      PERIO_READONLY_INK,
      PERIO_READONLY_INK_DEF,
      PERIO_READONLY_WASH,
      at(PERIO, '.perio', '--perio-readonly-wash: color-mix(in srgb, var(--ground) 70%, #1a1e27)'),
    ],
  },
  { kind: 'text', theme: 'light', ink: 'var(--accent-ink)', surface: 'var(--surface)', ratio: '9.47', uses: [MENU_ECHO, MENU_SURFACE] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--accent-ink)', surface: 'var(--surface)', ratio: '10.38', uses: [MENU_ECHO, MENU_SURFACE] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--accent-ink)',
    surface: 'var(--accent-soft)',
    ratio: '7.97',
    uses: [at(CARD, '.chip.seat', 'color: var(--accent-ink)'), at(CARD, '.chip.seat', 'background: var(--accent-soft)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--accent-ink)',
    surface: 'var(--accent-soft)',
    ratio: '8.57',
    uses: [at(CHART, '.tabs button.on', 'color: var(--accent-ink)'), at(CHART, '.tabs button.on', 'background: var(--accent-soft)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--alert)',
    surface: 'var(--ground)',
    ratio: '6.13',
    uses: [at(CHART, '.failure', 'color: var(--alert)'), SCREEN_GROUND],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--alert)',
    surface: 'var(--ground)',
    ratio: '9.66',
    uses: [at(CHART, '.failure', 'color: var(--alert)'), SCREEN_GROUND],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--alert)',
    surface: 'var(--surface)',
    ratio: '6.57',
    uses: [at(QUICK_LINE, '.error', 'color: var(--alert)'), COMMAND_BAR_SURFACE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--alert)',
    surface: 'var(--surface)',
    ratio: '8.89',
    uses: [at(QUICK_LINE, '.error', 'color: var(--alert)'), COMMAND_BAR_SURFACE],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--alert)',
    surface: 'var(--alert-bg)',
    ratio: '6.05',
    uses: [at(APP, '.pill[data-kind=\'alert\'], .pill[data-kind=\'alert-unknown\']', 'color: var(--alert)'), at(APP, '.pill[data-kind=\'alert\'], .pill[data-kind=\'alert-unknown\']', 'background: var(--alert-bg)'), at(BANNER, null, 'data-kind={chip.kind}')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--alert)',
    surface: 'var(--alert-bg)',
    ratio: '8.87',
    uses: [at(APP, '.pill[data-kind=\'alert\'], .pill[data-kind=\'alert-unknown\']', 'color: var(--alert)'), at(APP, '.pill[data-kind=\'alert\'], .pill[data-kind=\'alert-unknown\']', 'background: var(--alert-bg)'), at(BANNER, null, 'data-kind={chip.kind}')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--warn-ink)',
    surface: 'var(--surface)',
    ratio: '5.93',
    uses: [at(QUICK_LINE, '.warning', 'color: var(--warn-ink)'), COMMAND_BAR_SURFACE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--warn-ink)',
    surface: 'var(--surface)',
    ratio: '10.55',
    uses: [at(QUICK_LINE, '.warning', 'color: var(--warn-ink)'), COMMAND_BAR_SURFACE],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--warn-ink)',
    surface: 'var(--warn-fill)',
    ratio: '5.29',
    uses: [at(CARD, '.chip.warn', 'color: var(--warn-ink)'), at(CARD, '.chip.warn', 'background: var(--warn-fill)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--warn-ink)',
    surface: 'var(--warn-fill)',
    ratio: '8.47',
    uses: [at(CHART, '.readonly', 'color: var(--warn-ink)'), at(CHART, '.readonly', 'background: var(--warn-fill)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--warn-ink)',
    surface: 'var(--stage)',
    ratio: '5.10',
    uses: [at(PERIO, '.secondary[data-row=\'cal\'] .figure.inconsistent', 'color: var(--warn-ink)'), BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--warn-ink)',
    surface: 'var(--stage)',
    ratio: '11.09',
    uses: [at(PERIO, '.secondary[data-row=\'cal\'] .figure.inconsistent', 'color: var(--warn-ink)'), BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--on-accent)',
    surface: 'var(--accent)',
    ratio: '5.90',
    uses: [at(DAY_BOOK, '.btn.primary', 'color: var(--on-accent)'), at(DAY_BOOK, '.btn.primary', 'background: var(--accent)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--surface)',
    surface: 'var(--ink)',
    ratio: '18.26',
    uses: [at(CHART, '.toast', 'color: var(--surface)'), at(CHART, '.toast', 'background: var(--ink)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--surface)',
    surface: 'var(--ink)',
    ratio: '14.34',
    uses: [at(CHART, '.toast', 'color: var(--surface)'), at(CHART, '.toast', 'background: var(--ink)')],
  },
  { kind: 'text', theme: 'light', ink: 'var(--accent)', surface: 'var(--surface)', ratio: '5.90', uses: [MENU_MARK, MENU_SURFACE] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--accent)', surface: 'var(--surface)', ratio: '6.50', uses: [MENU_MARK, MENU_SURFACE] },
  { kind: 'text', theme: 'light', ink: 'var(--accent)', surface: 'var(--accent-soft)', ratio: '4.96', uses: [MENU_GLYPH_HI, MENU_ROW_HI] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--accent)', surface: 'var(--accent-soft)', ratio: '5.37', uses: [MENU_GLYPH_HI, MENU_ROW_HI] },
  { kind: 'text', theme: 'light', ink: 'var(--planned-ink)', surface: 'var(--surface)', ratio: '5.93', uses: [TOOTH_TAG, PANEL_CARD_SURFACE] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--planned-ink)', surface: 'var(--surface)', ratio: '10.52', uses: [TOOTH_TAG, PANEL_CARD_SURFACE] },
  { kind: 'text', theme: 'light', ink: 'var(--planned-ink)', surface: 'var(--hover)', ratio: '5.34', uses: [TOOTH_TAG, TOOTH_ROW_HOVER] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--planned-ink)', surface: 'var(--hover)', ratio: '9.61', uses: [TOOTH_TAG, TOOTH_ROW_HOVER] },
  { kind: 'text', theme: 'light', ink: 'var(--planned-ink)', surface: 'var(--accent-soft)', ratio: '4.99', uses: [TOOTH_TAG, TOOTH_ROW_ON] },
  { kind: 'text', theme: 'dark-chart', ink: 'var(--planned-ink)', surface: 'var(--accent-soft)', ratio: '8.68', uses: [TOOTH_TAG, TOOTH_ROW_ON] },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--day-out)',
    surface: 'var(--surface)',
    ratio: '2.25',
    uses: [at(RAIL, '.day[data-state=\'outside\']', 'color: var(--day-out)'), at(RAIL, '.stats', 'background: var(--surface)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--noshow-chip)',
    surface: 'var(--hairline)',
    ratio: '8.91',
    uses: [at(CARD, '.chip.grey', 'color: var(--noshow-chip)'), at(CARD, '.chip.grey', 'background: var(--hairline)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--ghost)',
    surface: 'var(--done-fill)',
    ratio: '3.21',
    uses: [at(PERIO, '.column.missing .cell, .cell:disabled', 'color: var(--perio-ghost)'), PERIO_GHOST_DEF, PERIO_MISSING_CELL, PERIO_MISSING_DEF],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--ghost)',
    surface: 'var(--done-fill)',
    ratio: '2.09',
    uses: [at(PERIO, '.column.missing .cell, .cell:disabled', 'color: var(--perio-ghost)'), PERIO_GHOST_DEF, PERIO_MISSING_CELL, PERIO_MISSING_DEF],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--ghost)',
    surface: 'var(--stage)',
    ratio: '3.16',
    uses: [at(PERIO, '.column.missing .number, .column.missing .site', 'color: var(--perio-ghost)'), PERIO_GHOST_DEF, BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--ghost)',
    surface: 'var(--stage)',
    ratio: '7.59',
    uses: [at(PERIO, '.column.missing .number, .column.missing .site', 'color: var(--perio-ghost)'), PERIO_GHOST_DEF, BOARD_STAGE],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: 'color-mix(in srgb, var(--role-hygienist) 16%, var(--surface))',
    ratio: '3.58',
    uses: [
      at(GRID, '.clinician[data-role=\'hygienist\']', 'color: var(--role-hygienist)'),
      at(GRID, '.clinician[data-role=\'hygienist\']', 'background: color-mix(in srgb, var(--role-hygienist) 16%, var(--surface))'),
    ],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: 'color-mix(in srgb, var(--role-dentist) 14%, var(--surface))',
    ratio: '7.77',
    uses: [
      at(GRID, '.clinician[data-role=\'dentist\']', 'color: var(--role-dentist)'),
      at(GRID, '.clinician[data-role=\'dentist\']', 'background: color-mix(in srgb, var(--role-dentist) 14%, var(--surface))'),
    ],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--now)',
    surface: 'var(--surface)',
    ratio: '4.70',
    uses: [at(GRID, '.nowline', 'border-top: 2px solid var(--now)'), at(GRID, '.open', 'background: var(--surface)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--now)',
    surface: 'var(--chip-bg)',
    ratio: '4.20',
    uses: [at(GRID, '.nowline', 'border-top: 2px solid var(--now)'), at(GRID, '.col', 'background-color: var(--chip-bg)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--accent)',
    surface: 'var(--surface)',
    ratio: '5.90',
    uses: [at(QUICK_LINE, '.entry:focus', 'outline: 2px solid var(--accent)'), at(QUICK_LINE, '.entry', 'background: var(--surface)')],
  },
  {
    kind: 'mark',
    theme: 'dark-chart',
    ink: 'var(--accent)',
    surface: 'var(--surface)',
    ratio: '6.50',
    uses: [at(QUICK_LINE, '.entry:focus', 'outline: 2px solid var(--accent)'), at(QUICK_LINE, '.entry', 'background: var(--surface)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--accent)',
    surface: 'var(--ground)',
    ratio: '5.51',
    uses: [at(CHART, '.screen:focus-visible', 'outline: 2px solid var(--accent)'), SCREEN_GROUND],
  },
  {
    kind: 'mark',
    theme: 'dark-chart',
    ink: 'var(--accent)',
    surface: 'var(--ground)',
    ratio: '7.07',
    uses: [at(CHART, '.screen:focus-visible', 'outline: 2px solid var(--accent)'), SCREEN_GROUND],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--accent)',
    surface: 'var(--panel-foot)',
    ratio: '5.71',
    uses: [at(SIDE_PANEL, '.action.primary', 'border-color: var(--accent)'), at(SIDE_PANEL, '.foot', 'background: var(--panel-foot)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--accent)',
    surface: 'var(--stage)',
    ratio: '5.08',
    uses: [at(ODONTOGRAM, '.ring', 'stroke: var(--accent)'), BOARD_STAGE],
  },
  {
    kind: 'mark',
    theme: 'dark-chart',
    ink: 'var(--accent)',
    surface: 'var(--stage)',
    ratio: '6.83',
    uses: [at(ODONTOGRAM, '.ring', 'stroke: var(--accent)'), BOARD_STAGE],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--chart-missing)',
    surface: 'var(--done-fill)',
    ratio: '11.07',
    uses: [at(PERIO, '.strike', 'background: var(--chart-missing)'), PERIO_MISSING_CELL, PERIO_MISSING_DEF],
  },
  {
    kind: 'mark',
    theme: 'dark-chart',
    ink: 'var(--chart-missing)',
    surface: 'var(--done-fill)',
    ratio: '1.29',
    uses: [at(PERIO, '.strike', 'background: var(--chart-missing)'), PERIO_MISSING_CELL, PERIO_MISSING_DEF],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--muted)',
    surface: 'var(--ground)',
    ratio: '5.78',
    uses: [MENU_DIMMED_INK, MENU_KEY_GROUND],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--muted)',
    surface: 'var(--ground)',
    ratio: '7.85',
    uses: [MENU_DIMMED_INK, MENU_KEY_GROUND],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: 'var(--surface)',
    ratio: '4.39',
    uses: [HYG_SWATCH, CORNER_SURFACE],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: 'var(--surface)',
    ratio: '9.93',
    uses: [DENT_SWATCH, CORNER_SURFACE],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: '#e6f4f1',
    ratio: '3.88',
    uses: [STRIP_HYG, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#e6f4f1'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: '#e8eefc',
    ratio: '3.77',
    uses: [STRIP_HYG, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#e8eefc'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: '#efeafd',
    ratio: '3.73',
    uses: [STRIP_HYG, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#efeafd'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: '#fdf3e2',
    ratio: '3.99',
    uses: [STRIP_HYG, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#fdf3e2'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: '#fde8ea',
    ratio: '3.74',
    uses: [STRIP_HYG, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#fde8ea'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: '#ffffff',
    ratio: '4.39',
    uses: [STRIP_HYG, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#ffffff'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: 'var(--done-fill)',
    ratio: '3.84',
    uses: [STRIP_HYG, STRIP_PAINT, at(CARD, '.card.checked-out', 'background-color: var(--done-fill)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-hygienist)',
    surface: 'var(--noshow-fill)',
    ratio: '4.02',
    uses: [STRIP_HYG, STRIP_PAINT, at(CARD, '.card.noshow', 'background-color: var(--noshow-fill)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: '#e6f4f1',
    ratio: '8.79',
    uses: [STRIP_DENT, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#e6f4f1'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: '#e8eefc',
    ratio: '8.55',
    uses: [STRIP_DENT, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#e8eefc'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: '#efeafd',
    ratio: '8.45',
    uses: [STRIP_DENT, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#efeafd'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: '#fdf3e2',
    ratio: '9.03',
    uses: [STRIP_DENT, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#fdf3e2'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: '#fde8ea',
    ratio: '8.47',
    uses: [STRIP_DENT, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#fde8ea'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: '#ffffff',
    ratio: '9.93',
    uses: [STRIP_DENT, STRIP_PAINT, CARD_FILL, at(LAYOUT, null, "fill: '#ffffff'")],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: 'var(--done-fill)',
    ratio: '8.70',
    uses: [STRIP_DENT, STRIP_PAINT, at(CARD, '.card.checked-out', 'background-color: var(--done-fill)')],
  },
  {
    kind: 'mark',
    theme: 'light',
    ink: 'var(--role-dentist)',
    surface: 'var(--noshow-fill)',
    ratio: '9.11',
    uses: [STRIP_DENT, STRIP_PAINT, at(CARD, '.card.noshow', 'background-color: var(--noshow-fill)')],
  },
  {
    kind: 'text',
    theme: 'dark-chart',
    ink: 'var(--ink)',
    surface: 'var(--hairline)',
    ratio: '11.02',
    uses: [CHART_THEME_INK, at(LEDGER, 'tr.highlighted td', 'background: var(--hairline)'), at(REPORT, 'tr.highlighted td', 'background: var(--hairline)')],
  },
  {
    kind: 'text',
    theme: 'light',
    ink: 'var(--emer-ink)',
    surface: 'var(--emer-bg)',
    ratio: '7.85',
    uses: [at(CARD, '.emergency-mark', 'color: var(--emer-ink)'), at(CARD, '.emergency-mark', 'background: var(--emer-bg)')],
  },
];

const PAIR_KEYS = [
  'light|text|var(--on-ink)|var(--ink)',
  'dark-chart|text|var(--on-ink)|var(--ink)',
  'light|text|var(--ink)|var(--ground)',
  'dark-chart|text|var(--ink)|var(--ground)',
  'light|text|var(--ink)|var(--surface)',
  'dark-chart|text|var(--ink)|var(--surface)',
  'light|text|var(--ink)|var(--hover)',
  'dark-chart|text|var(--ink)|var(--hover)',
  'light|text|var(--ink)|var(--kbd-bg)',
  'dark-chart|text|var(--ink)|var(--kbd-bg)',
  'light|text|var(--ink)|var(--stage)',
  'dark-chart|text|var(--ink)|var(--stage)',
  'light|text|var(--ink)|var(--accent-soft)',
  'dark-chart|text|var(--ink)|var(--accent-soft)',
  'light|text|var(--secondary)|var(--ground)',
  'dark-chart|text|var(--secondary)|var(--ground)',
  'light|text|var(--secondary)|var(--surface)',
  'dark-chart|text|var(--secondary)|var(--surface)',
  'light|text|var(--secondary)|var(--chip-bg)',
  'dark-chart|text|var(--secondary)|var(--chip-bg)',
  'light|text|var(--secondary)|var(--stage)',
  'dark-chart|text|var(--secondary)|var(--stage)',
  'light|text|var(--secondary)|var(--hover)',
  'dark-chart|text|var(--secondary)|var(--hover)',
  'light|text|var(--secondary)|var(--accent-soft)',
  'dark-chart|text|var(--secondary)|var(--accent-soft)',
  'light|text|var(--muted)|var(--surface)',
  'dark-chart|text|var(--muted)|var(--surface)',
  'light|text|var(--muted)|var(--stage)',
  'dark-chart|text|var(--muted)|var(--stage)',
  'light|text|var(--muted)|var(--accent-soft)',
  'dark-chart|text|var(--muted)|var(--accent-soft)',
  'light|text|var(--muted)|var(--done-fill)',
  'light|text|var(--secondary)|var(--done-fill)',
  'light|text|var(--muted)|var(--noshow-fill)',
  'light|text|var(--muted)|color-mix(in srgb, var(--ground) 82%, var(--done-fill))',
  'dark-chart|text|var(--muted)|color-mix(in srgb, var(--ground) 70%, #1a1e27)',
  'light|text|var(--accent-ink)|var(--surface)',
  'dark-chart|text|var(--accent-ink)|var(--surface)',
  'light|text|var(--accent-ink)|var(--accent-soft)',
  'dark-chart|text|var(--accent-ink)|var(--accent-soft)',
  'light|text|var(--alert)|var(--ground)',
  'dark-chart|text|var(--alert)|var(--ground)',
  'light|text|var(--alert)|var(--surface)',
  'dark-chart|text|var(--alert)|var(--surface)',
  'light|text|var(--alert)|var(--alert-bg)',
  'dark-chart|text|var(--alert)|var(--alert-bg)',
  'light|text|var(--warn-ink)|var(--surface)',
  'dark-chart|text|var(--warn-ink)|var(--surface)',
  'light|text|var(--warn-ink)|var(--warn-fill)',
  'dark-chart|text|var(--warn-ink)|var(--warn-fill)',
  'light|text|var(--warn-ink)|var(--stage)',
  'dark-chart|text|var(--warn-ink)|var(--stage)',
  'light|text|var(--on-accent)|var(--accent)',
  'light|text|var(--surface)|var(--ink)',
  'dark-chart|text|var(--surface)|var(--ink)',
  'light|text|var(--accent)|var(--surface)',
  'dark-chart|text|var(--accent)|var(--surface)',
  'light|text|var(--accent)|var(--accent-soft)',
  'dark-chart|text|var(--accent)|var(--accent-soft)',
  'light|text|var(--planned-ink)|var(--surface)',
  'dark-chart|text|var(--planned-ink)|var(--surface)',
  'light|text|var(--planned-ink)|var(--hover)',
  'dark-chart|text|var(--planned-ink)|var(--hover)',
  'light|text|var(--planned-ink)|var(--accent-soft)',
  'dark-chart|text|var(--planned-ink)|var(--accent-soft)',
  'light|text|var(--day-out)|var(--surface)',
  'light|text|var(--noshow-chip)|var(--hairline)',
  'light|text|var(--ghost)|var(--done-fill)',
  'dark-chart|text|var(--ghost)|var(--done-fill)',
  'light|text|var(--ghost)|var(--stage)',
  'dark-chart|text|var(--ghost)|var(--stage)',
  'light|text|var(--role-hygienist)|color-mix(in srgb, var(--role-hygienist) 16%, var(--surface))',
  'light|text|var(--role-dentist)|color-mix(in srgb, var(--role-dentist) 14%, var(--surface))',
  'light|mark|var(--now)|var(--surface)',
  'light|mark|var(--now)|var(--chip-bg)',
  'light|mark|var(--accent)|var(--surface)',
  'dark-chart|mark|var(--accent)|var(--surface)',
  'light|mark|var(--accent)|var(--ground)',
  'dark-chart|mark|var(--accent)|var(--ground)',
  'light|mark|var(--accent)|var(--panel-foot)',
  'light|mark|var(--accent)|var(--stage)',
  'dark-chart|mark|var(--accent)|var(--stage)',
  'light|mark|var(--chart-missing)|var(--done-fill)',
  'dark-chart|mark|var(--chart-missing)|var(--done-fill)',
  'light|text|var(--muted)|var(--ground)',
  'dark-chart|text|var(--muted)|var(--ground)',
  'light|mark|var(--role-hygienist)|var(--surface)',
  'light|mark|var(--role-dentist)|var(--surface)',
  'light|mark|var(--role-hygienist)|#e6f4f1',
  'light|mark|var(--role-hygienist)|#e8eefc',
  'light|mark|var(--role-hygienist)|#efeafd',
  'light|mark|var(--role-hygienist)|#fdf3e2',
  'light|mark|var(--role-hygienist)|#fde8ea',
  'light|mark|var(--role-hygienist)|#ffffff',
  'light|mark|var(--role-hygienist)|var(--done-fill)',
  'light|mark|var(--role-hygienist)|var(--noshow-fill)',
  'light|mark|var(--role-dentist)|#e6f4f1',
  'light|mark|var(--role-dentist)|#e8eefc',
  'light|mark|var(--role-dentist)|#efeafd',
  'light|mark|var(--role-dentist)|#fdf3e2',
  'light|mark|var(--role-dentist)|#fde8ea',
  'light|mark|var(--role-dentist)|#ffffff',
  'light|mark|var(--role-dentist)|var(--done-fill)',
  'light|mark|var(--role-dentist)|var(--noshow-fill)',
  'dark-chart|text|var(--ink)|var(--hairline)',
  'light|text|var(--emer-ink)|var(--emer-bg)',
];

const COLOUR_FILES = [
  'ui/src/lib/BreakglassReviewsCard.svelte',
  'ui/src/lib/Card.svelte',
  'ui/src/lib/ClaimsCard.svelte',
  'ui/src/lib/DayBook.svelte',
  'ui/src/lib/DaySheetCard.svelte',
  'ui/src/lib/Grid.svelte',
  'ui/src/lib/LedgerCard.svelte',
  'ui/src/lib/PatientCard.svelte',
  'ui/src/lib/Recall.svelte',
  'ui/src/lib/ReportCard.svelte',
  'ui/src/lib/SignIn.svelte',
  'ui/src/lib/WeekView.svelte',
  'ui/src/lib/chart/Chart.svelte',
  'ui/src/lib/chart/Odontogram.svelte',
  'ui/src/lib/chart/PerioGrid.svelte',
  'ui/src/lib/chart/PerioReportHead.svelte',
  'ui/src/lib/layout.ts',
  'ui/src/lib/menu/KeyList.svelte',
  'ui/src/lib/menu/Menu.svelte',
];

const FONT_FILES = [
  'ui/src/App.svelte',
  'ui/src/lib/BreakglassReviewsCard.svelte',
  'ui/src/lib/Card.svelte',
  'ui/src/lib/ClaimsCard.svelte',
  'ui/src/lib/DayBook.svelte',
  'ui/src/lib/DaySheetCard.svelte',
  'ui/src/lib/Grid.svelte',
  'ui/src/lib/LedgerCard.svelte',
  'ui/src/lib/PatientCard.svelte',
  'ui/src/lib/Rail.svelte',
  'ui/src/lib/Recall.svelte',
  'ui/src/lib/ReportCard.svelte',
  'ui/src/lib/SidePanel.svelte',
  'ui/src/lib/SignIn.svelte',
  'ui/src/lib/WeekView.svelte',
  'ui/src/lib/WorkingNote.svelte',
  'ui/src/lib/chart/Chart.svelte',
  'ui/src/lib/chart/ChartBanner.svelte',
  'ui/src/lib/chart/ChartHistory.svelte',
  'ui/src/lib/chart/ContextMenu.svelte',
  'ui/src/lib/chart/GlanceCard.svelte',
  'ui/src/lib/chart/Odontogram.svelte',
  'ui/src/lib/chart/PerioExams.svelte',
  'ui/src/lib/chart/PerioGrid.svelte',
  'ui/src/lib/chart/PerioReportHead.svelte',
  'ui/src/lib/chart/PerioSummaryCard.svelte',
  'ui/src/lib/chart/QuickLine.svelte',
  'ui/src/lib/chart/Timeline.svelte',
  'ui/src/lib/chart/ToothCard.svelte',
  'ui/src/lib/menu/KeyList.svelte',
  'ui/src/lib/menu/Menu.svelte',
];

const FLOOR_FILES = [
  'ui/src/lib/Card.svelte',
  'ui/src/lib/Grid.svelte',
  'ui/src/lib/chart/Chart.svelte',
  'ui/src/lib/chart/ChartBanner.svelte',
  'ui/src/lib/chart/GlanceCard.svelte',
  'ui/src/lib/chart/Odontogram.svelte',
  'ui/src/lib/chart/PerioGrid.svelte',
  'ui/src/lib/chart/PerioSummaryCard.svelte',
  'ui/src/lib/chart/Timeline.svelte',
];

function pairKey(pair: { theme: string; inkTheme?: string; kind: string; ink: string; surface: string }): string {
  const inherited = pair.inkTheme === undefined || pair.inkTheme === pair.theme ? '' : `|ink from ${pair.inkTheme}`;
  return `${pair.theme}|${pair.kind}|${pair.ink}|${pair.surface}${inherited}`;
}

function listed(hits: Located[]): string[] {
  return hits.map((hit) => `${hit.line} ${hit.literal}`).sort();
}

function repoFile(abs: string): string {
  return `ui/src/${abs.slice(SRC.length + 1)}`;
}

function screenFiles(): string[] {
  const out: string[] = [];
  const visit = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const child = join(dir, entry.name);
      if (entry.isDirectory()) visit(child);
      else if ((entry.name.endsWith('.svelte') || entry.name.endsWith('.ts')) && !entry.name.endsWith('.test.ts')) out.push(repoFile(child));
    }
  };
  visit(SRC);
  return out;
}

function readScreen(file: string): { extension: 'ts' | 'svelte'; source: string } | null {
  const abs = join(SRC, file.slice('ui/src/'.length));
  if (!existsSync(abs)) return null;
  return { extension: file.endsWith('.ts') ? 'ts' : 'svelte', source: readFileSync(abs, 'utf8') };
}

function ruleBodies(file: string, selector: string): string[] {
  const text = readFileSync(join(SRC, file.slice('ui/src/'.length)), 'utf8');
  let region = text;
  if (file.endsWith('.svelte')) {
    const open = /<style[^>]*>/.exec(text);
    if (open === null) return [];
    region = text.slice(open.index + open[0].length, text.indexOf('</style>'));
  }
  const bodies: string[] = [];
  for (const rule of region.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (rule[1].replace(/\s+/g, ' ').trim() === selector) bodies.push(rule[2]);
  }
  return bodies;
}

function citeHolds(use: Cite): boolean {
  const abs = join(SRC, use.file.slice('ui/src/'.length));
  if (use.selector === null) return readFileSync(abs, 'utf8').includes(use.has);
  return ruleBodies(use.file, use.selector).some((body) => body.includes(use.has));
}

function citeProblems(pair: CheckedPair): string[] {
  const key = pairKey(pair);
  const problems: string[] = [];
  for (const use of pair.uses) {
    const where = `${use.file} ${use.selector ?? 'markup'}`;
    if (!existsSync(join(SRC, use.file.slice('ui/src/'.length)))) {
      problems.push(`${key}: ${where} is not a file`);
      continue;
    }
    if (!citeHolds(use)) problems.push(`${key}: ${where} does not contain ${use.has}`);
    if (pair.theme === 'dark-chart' && !CHART_HOSTED.some((hosted) => hosted.test(use.file))) {
      problems.push(`${key}: ${use.file} is not shown under the dark chart theme`);
    }
  }
  if (!pair.uses.some((use) => use.has.includes(pair.ink))) problems.push(`${key}: no cite holds the ink ${pair.ink}`);
  if (!pair.uses.some((use) => use.has.includes(pair.surface))) problems.push(`${key}: no cite holds the surface ${pair.surface}`);
  return problems;
}

function textTokens(): Map<string, string> {
  return themeTokens(appCss()).light;
}

function appCss(): string {
  return readFileSync(join(SRC, 'app.css'), 'utf8');
}

function measuredPairs(): Array<CheckedPair & { value: number }> {
  const themes = themeTokens(appCss());
  return PAIRS.map((pair) => {
    const tokens = pair.theme === 'light' ? themes.light : themes.darkChart;
    const inkTokens = (pair.inkTheme ?? pair.theme) === 'light' ? themes.light : themes.darkChart;
    return { ...pair, value: contrastOf(pair.ink, pair.surface, tokens, inkTokens) };
  });
}

describe('colour maths', () => {
  it('black_on_white_contrast_is_21', () => {
    assert.equal(contrastRatio(parseHex('#000'), parseHex('#fff')), 21);
  });

  it('grey_777_on_white_contrast_rounds_to_4_48', () => {
    const ratio = contrastRatio(parseHex('#777'), parseHex('#fff'));
    assert.equal(roundRatio(ratio), 4.48);
    assert.equal(ratio.toFixed(2), '4.48');
  });

  it('light_accent_soft_is_twelve_percent_accent_mixed_into_white', () => {
    const themes = themeTokens(appCss());
    const soft = resolveColour('var(--accent-soft)', themes.light);
    assert.equal(soft.r.toFixed(2), '230.04');
    assert.equal(soft.g.toFixed(2), '235.32');
    assert.equal(soft.b.toFixed(2), '249.72');
  });

  it('dark_chart_theme_uses_chart_theme_ink_and_dark_root_stage', () => {
    const themes = themeTokens(appCss());
    assert.deepEqual(resolveColour('var(--ink)', themes.darkChart), { r: 232, g: 234, b: 240 });
    assert.deepEqual(resolveColour('var(--stage)', themes.darkChart), { r: 18, g: 22, b: 29 });
    assert.deepEqual(resolveColour('var(--stage)', themes.light), { r: 236, g: 238, b: 242 });
    assert.deepEqual(resolveColour('var(--accent-soft)', themes.darkChart), { r: 31, g: 42, b: 69 });
    assert.equal(rootFontPx(appCss()), 13);
  });
});

describe('raw colours', () => {
  it('colour_scan_finds_hex_lengths_and_numeric_colour_functions', () => {
    const source = [
      '<script lang="ts">',
      '  // #111111',
      "  const kept = '#222222';",
      '  /* #333333 */',
      '</script>',
      '<!-- #444444 -->',
      '{#each items as item}',
      '  <i>item#fff</i>',
      '  <span style="color: #eac;">&#160;</span>',
      '{/each}',
      '<p style="color: #abc #abcd #aabbcc #aabbccdd"></p>',
      '<style>',
      '  .skip { color: /* #555555 */ #666666; }',
      '  .slash { color: // #777777',
      '    #888888; }',
      '  .fn { color: rgb(1, 2, 3); background: rgba(4, 5, 6, 0.5); }',
      '  .hsl { color: hsl(10, 20%, 30%); background: hsla(10, 20%, 30%, 0.25); }',
      '  .no { color: rgb(var(--ink) / 10%); }',
      '  .bad { color: #fffff; }',
      '</style>',
    ].join('\n');
    assert.deepEqual(listed(colourLiterals(source, 'svelte')), [
      '11 #aabbcc',
      '11 #aabbccdd',
      '11 #abc',
      '11 #abcd',
      '13 #666666',
      '14 #777777',
      '15 #888888',
      '16 rgb(1, 2, 3)',
      '16 rgba(4, 5, 6, 0.5)',
      '17 hsl(10, 20%, 30%)',
      '17 hsla(10, 20%, 30%, 0.25)',
      '3 #222222',
      '9 #eac',
    ]);
  });

  it('colour_function_names_are_matched_in_any_case', () => {
    const source =
      '<style>\n  .a { color: RGB(1, 2, 3); background: Rgba(4, 5, 6, 0.5); }\n  .b { color: HSL(10, 20%, 30%); outline-color: hSlA(10, 20%, 30%, 0.2); }\n</style>';
    assert.deepEqual(listed(colourLiterals(source, 'svelte')), [
      '2 RGB(1, 2, 3)',
      '2 Rgba(4, 5, 6, 0.5)',
      '3 HSL(10, 20%, 30%)',
      '3 hSlA(10, 20%, 30%, 0.2)',
    ]);
  });

  it('double_slash_inside_a_regex_literal_does_not_start_a_comment', () => {
    const cases: Array<[string, string[]]> = [
      ["const zz = /a\\/\\//;\nconst yy = '#abcdef';", ['2 #abcdef']],
      ["const zz = /[/]\\//g; const yy = '#abcdef';", ['1 #abcdef']],
      ["const ok = items.filter((x) => /a\\/\\//.test(x)) && '#abcdef';", ['1 #abcdef']],
      ["function f(x: string) {\n  return /a\\/\\//.test(x) ? '#abcdef' : '';\n}", ['2 #abcdef']],
      ["const q = /'/.test(s) ? '#abcdef' : '';", ['1 #abcdef']],
    ];
    for (const [source, expected] of cases) assert.deepEqual(listed(colourLiterals(source, 'ts')), expected, source);
    const script = '<script lang="ts">\n  const zz = /a\\/\\//;\n  const yy = \'#abcdef\';\n</script>';
    assert.deepEqual(listed(colourLiterals(script, 'svelte')), ['3 #abcdef']);
    assert.deepEqual(listed(colourLiterals("<p>{/a\\/\\//.test(x) ? '#abcdef' : ''}</p>", 'svelte')), ['1 #abcdef']);
  });

  it('double_slash_starts_a_comment_only_outside_strings_templates_and_regex_literals', () => {
    const cases: Array<[string, string[]]> = [
      ['const a = 1; // #111111\nconst b = 2;', []],
      ["const a = 'http://x'; const b = '#abcdef';", ['1 #abcdef']],
      ['const a = "http://x"; const b = "#abcdef";', ['1 #abcdef']],
      ['const a = `http://x ${"#abcdef"}`;', ['1 #abcdef']],
      ['const a = `http://x ${b // #111111\n}`; const c = `#abcdef`;', ['2 #abcdef']],
      ['const half = total / 2; // #111111\nconst c = "#abcdef";', ['2 #abcdef']],
      ['const r = (a + b) / 2; /* #111111 */ const c = "#abcdef";', ['1 #abcdef']],
      ['const r = items[0] / 2; // #111111', []],
      ['/* #111111 */ const x = /ab/g; // #222222', []],
    ];
    for (const [source, expected] of cases) assert.deepEqual(listed(colourLiterals(source, 'ts')), expected, source);
  });

  it('colour_angle_and_percent_units_are_matched_in_any_case', () => {
    const source = '<style>\n  .a { color: hsl(120DEG, 50%, 50%); background: hsla(0.5TURN, 20%, 30%, 0.5); }\n  .b { color: hsl(1RAD 2% 3%); }\n</style>';
    assert.deepEqual(listed(colourLiterals(source, 'svelte')), [
      '2 hsl(120DEG, 50%, 50%)',
      '2 hsla(0.5TURN, 20%, 30%, 0.5)',
      '3 hsl(1RAD 2% 3%)',
    ]);
  });

  it('extra_raw_colour_names_file_line_literal_and_app_css_token', () => {
    const hits = colourLiterals('<style>\n  .a { color: #abc; }\n</style>', 'svelte');
    assert.deepEqual(colourRatchet('ui/src/Example.svelte', hits, 0), [
      'ui/src/Example.svelte:2 #abc: use a token in ui/src/app.css (1 raw colours, allowance 0)',
    ]);
    assert.deepEqual(
      ratchetAll(['ui/src/New.svelte'], {}, (_file, allowance) => colourRatchet('ui/src/New.svelte', [{ line: 4, literal: '#ff00aa' }], allowance)),
      ['ui/src/New.svelte:4 #ff00aa: use a token in ui/src/app.css (1 raw colours, allowance 0)'],
    );
  });

  it('fewer_raw_colours_say_to_lower_the_allowance', () => {
    assert.deepEqual(colourRatchet('ui/src/Example.svelte', [], 2), [
      'ui/src/Example.svelte: lower the allowance (0 raw colours, allowance 2)',
    ]);
  });

  it('layout_legend_records_why_appointment_type_tints_stay_in_code', () => {
    assert.equal(COLOUR_ALLOWANCE['ui/src/lib/layout.ts']?.count, 30);
    assert.equal(COLOUR_ALLOWANCE['ui/src/lib/layout.ts']?.reason, 'Appointment type tints kept in code (DESIGN.md LEGEND): 20 in LEGEND, 5 in LEGEND_BY_NAME, 5 fallback colours in tintFor for a missing or unlisted type colour.');
    assert.deepEqual(
      Object.entries(COLOUR_ALLOWANCE)
        .filter(([, row]) => row.reason !== undefined)
        .map(([file]) => file),
      ['ui/src/lib/layout.ts'],
    );
  });

  it('screen_files_match_the_raw_colour_allowance', () => {
    assert.deepEqual(Object.keys(COLOUR_ALLOWANCE).sort(), [...COLOUR_FILES].sort());
    assert.deepEqual(
      ratchetAll(screenFiles(), COLOUR_ALLOWANCE, (file, allowance) => {
        const screen = readScreen(file);
        const hits = screen === null ? [] : colourLiterals(screen.source, screen.extension);
        return colourRatchet(file, hits, allowance);
      }),
      [],
    );
  });
});

describe('font sizes', () => {
  it('font_size_scan_counts_literals_and_a_calc_with_any_literal_length_but_not_a_text_token_or_a_calc_of_tokens', () => {
    const source = [
      '<style>',
      '  .token { font-size: var(--text-sm); }',
      '  .calc { font-size: calc(var(--text-xs) + 1px); }',
      '  .tokencalc { font-size: calc(var(--text-sm) * 2); }',
      '  .base { font-size: 13px; }',
      '  .floor { font-size: 10.5px; }',
      '  .rem { font-size: 0.75rem; }',
      '  .edge { font-size: 11px; }',
      '  .above { font-size: 11.5px; }',
      '  .em { font-size: 1em; }',
      '  .bang { font-size: 9px !important; }',
      '  /* font-size: 8px; */',
      '</style>',
    ].join('\n');
    assert.deepEqual(
      fontSizeHits(source, 'svelte', 13, textTokens()).map((hit) => `${hit.line} ${hit.literal} ${hit.px}`),
      ['3 calc(var(--text-xs) + 1px) 12', '5 13px 13', '6 10.5px 10.5', '7 0.75rem 9.75', '8 11px 11', '9 11.5px 11.5', '10 1em 13', '11 9px 9'],
    );
    assert.equal(lengthPx('0.75rem', 13), 9.75);
    assert.equal(lengthPx('0.75rem', 16), 12);
    assert.equal(lengthPx('11px', 13), 11);
    assert.equal(lengthPx('10.5px', 13), 10.5);
    assert.equal(lengthPx('11.5px', 13), 11.5);
    const at13 = fontSizeHits('<style>\n  .a { font-size: 0.75rem; }\n</style>', 'svelte', 13, textTokens());
    const at16 = fontSizeHits('<style>\n  .a { font-size: 0.75rem; }\n</style>', 'svelte', 16, textTokens());
    assert.deepEqual(
      readingFloorRatchet('ui/src/Example.svelte', at13, 0),
      ['ui/src/Example.svelte:2 0.75rem: text below 11px (1 below the reading floor, allowance 0)'],
    );
    assert.deepEqual(readingFloorRatchet('ui/src/Example.svelte', at16, 0), []);
  });

  it('inline_style_font_size_without_a_trailing_semicolon_is_a_literal', () => {
    const hits = fontSizeHits('<p style="font-size: 9px">x</p>\n<p style=\'font-size:7px\'>y</p>', 'svelte', 13, textTokens());
    assert.deepEqual(
      hits.map((hit) => `${hit.line} ${hit.literal} ${hit.px} ${hit.isLiteral}`),
      ['1 9px 9 true', '2 7px 7 true'],
    );
  });

  it('svelte_style_directive_font_size_is_a_literal_and_a_token_is_not', () => {
    const source = ['<p style:font-size="9px">a</p>', "<p style:font-size={'8px'}>b</p>", '<p style:font-size="var(--text-sm)">c</p>', '<p style:font-size={size}>d</p>'].join('\n');
    assert.deepEqual(
      fontSizeHits(source, 'svelte', 13, textTokens()).map((hit) => `${hit.line} ${hit.literal} ${hit.px}`),
      ['1 9px 9', '2 8px 8'],
    );
  });

  it('font_shorthand_size_token_is_a_literal_unless_it_is_a_text_token_or_inherit', () => {
    const source = [
      '<style>',
      '  .a { font: 600 8.5px var(--font-mono); }',
      '  .b { font: 12px/1.4 var(--font-ui); }',
      '  .c { font: italic 600 var(--text-sm) var(--font-ui); }',
      '  .d { font: inherit; }',
      '  .e { font: 700 0.5rem/1 serif; }',
      '  .f { font: 600 calc(7px + 1px) var(--font-ui); }',
      '</style>',
    ].join('\n');
    assert.deepEqual(
      fontSizeHits(source, 'svelte', 13, textTokens()).map((hit) => `${hit.line} ${hit.literal} ${hit.px}`),
      ['2 8.5px 8.5', '3 12px 12', '6 0.5rem 6.5', '7 calc(7px + 1px) 8'],
    );
  });

  it('calc_with_any_literal_length_is_a_literal_and_is_resolved_against_app_css_for_the_reading_floor', () => {
    const source = [
      '<style>',
      '  .a { font-size: calc(7px + 1px); }',
      '  .b { font-size: calc(var(--text-xs) - 4px); }',
      '  .c { font-size: calc(var(--text-xs) * 0.5); }',
      '  .d { font-size: calc(var(--text-sm) * 2); }',
      '  .e { font-size: CALC(var(--text-xs) + 1px); }',
      '</style>',
    ].join('\n');
    const hits = fontSizeHits(source, 'svelte', 13, textTokens());
    assert.deepEqual(
      hits.map((hit) => `${hit.line} ${hit.literal} ${hit.px} ${hit.isLiteral}`),
      [
        '2 calc(7px + 1px) 8 true',
        '3 calc(var(--text-xs) - 4px) 7 true',
        '4 calc(var(--text-xs) * 0.5) 5.5 false',
        '6 CALC(var(--text-xs) + 1px) 12 true',
      ],
    );
    assert.deepEqual(
      readingFloorRatchet('ui/src/Example.svelte', hits, 0).map((line) => line.replace(/^ui\/src\/Example.svelte:/, '')),
      [
        '2 calc(7px + 1px): text below 11px (3 below the reading floor, allowance 0)',
        '3 calc(var(--text-xs) - 4px): text below 11px (3 below the reading floor, allowance 0)',
        '4 calc(var(--text-xs) * 0.5): text below 11px (3 below the reading floor, allowance 0)',
      ],
    );
    assert.deepEqual(
      fontSizeRatchet('ui/src/Example.svelte', hits, 0).map((line) => line.replace(/^ui\/src\/Example.svelte:/, '').split(':')[0]),
      ['2 calc(7px + 1px)', '3 calc(var(--text-xs) - 4px)', '6 CALC(var(--text-xs) + 1px)'],
    );
  });

  it('an_unresolvable_font_size_calc_fails_loud', () => {
    assert.throws(() => fontSizeHits('<style>.a { font-size: calc(var(--text-nope) + 1px); }</style>', 'svelte', 13, textTokens()), /unresolved font-size/);
  });

  it('clamp_min_and_max_with_a_literal_length_are_literals_resolved_to_their_smallest_bound', () => {
    const source = [
      '<style>',
      '  .a { font-size: clamp(8px, 1vw, 12px); }',
      '  .b { font-size: max(9px, 1em); }',
      '  .c { font-size: min(9px, 1em); }',
      '  .d { font-size: clamp(var(--text-xs), 1vw, 20px); }',
      '  .e { font-size: min(var(--text-sm), var(--text-lg)); }',
      '  .g { font-size: max(var(--text-sm), var(--text-xs) * 0.5); }',
      '  .h { font-size: max(5px, 1vw); }',
      '</style>',
    ].join('\n');
    const hits = fontSizeHits(source, 'svelte', 13, textTokens());
    assert.deepEqual(
      hits.map((hit) => `${hit.line} ${hit.literal} ${hit.px} ${hit.isLiteral}`),
      [
        '2 clamp(8px, 1vw, 12px) 8 true',
        '3 max(9px, 1em) 13 true',
        '4 min(9px, 1em) 9 true',
        '5 clamp(var(--text-xs), 1vw, 20px) 11 true',
        '8 max(5px, 1vw) 5 true',
      ],
    );
    assert.deepEqual(
      readingFloorRatchet('ui/src/Example.svelte', hits, 0).map((line) => line.split(':')[1].split(' ')[0]),
      ['2', '4', '8'],
    );
  });

  it('font_size_values_the_scanner_cannot_read_fail_loud_and_known_keywords_are_skipped', () => {
    const unreadable = ['1vw', 'var(--size)', 'clamp(1vw, 2vw, 3vw)', 'calc(1vw + 2vw)', 'garbage', 'fit(9px)', 'min(5px, 1vw)', 'min(var(--text-xs), 1vw)', 'calc(min(var(--text-xs), 1vw))', '9pt', '0.6vw'];
    for (const value of unreadable) {
      assert.throws(
        () => fontSizeHits(`<style>.a { font-size: ${value}; }</style>`, 'svelte', 13, textTokens()),
        /unresolved font-size/,
        value,
      );
    }
    const skipped = ['inherit', 'initial', 'unset', 'larger', 'smaller', 'medium', 'INHERIT'];
    for (const value of skipped) {
      assert.deepEqual(fontSizeHits(`<style>.a { font-size: ${value}; }</style>`, 'svelte', 13, textTokens()), [], value);
    }
  });

  it('font_properties_functions_and_units_are_matched_in_any_case', () => {
    const source = [
      '<style>',
      '  .a { FONT-SIZE: 9px; }',
      '  .b { font-size: 9PX; }',
      '  .c { Font: 600 7PX var(--font-mono); }',
      '  .d { font-size: CLAMP(8PX, 1vw, 12Px); }',
      '  .e { font-size: 0.5REM; }',
      '  .f { font-size: 8px !IMPORTANT; }',
      '</style>',
      '<p style:font-size="9Px">x</p>',
    ].join('\n');
    assert.deepEqual(
      fontSizeHits(source, 'svelte', 13, textTokens()).map((hit) => `${hit.line} ${hit.literal} ${hit.px}`),
      ['2 9px 9', '3 9PX 9', '4 7PX 7', '5 CLAMP(8PX, 1vw, 12Px) 8', '6 0.5REM 6.5', '7 8px 8', '9 9Px 9'],
    );
    assert.equal(lengthPx('9PX', 13), 9);
    assert.equal(lengthPx('2EM', 13), 26);
  });

  it('a_percentage_font_size_is_a_literal_resolved_against_the_root_size_for_the_floor', () => {
    const source = ['<style>', '  .a { font-size: 60%; }', '  .b { font-size: 100%; }', '  .c { font: 600 70% var(--font-ui); }', '</style>'].join('\n');
    const hits = fontSizeHits(source, 'svelte', 13, textTokens());
    assert.deepEqual(
      hits.map((hit) => `${hit.line} ${hit.literal} ${hit.px} ${hit.isLiteral}`),
      ['2 60% 7.8 true', '3 100% 13 true', '4 70% 9.1 true'],
    );
    assert.equal(lengthPx('50%', 16), 8);
    assert.deepEqual(
      readingFloorRatchet('ui/src/Example.svelte', hits, 0).map((line) => line.split(':')[1].split(' ')[0]),
      ['2', '4'],
    );
  });

  it('a_font_shorthand_with_a_size_the_scanner_cannot_read_fails_loud', () => {
    for (const value of ['600 9pt var(--font-ui)', '600 0.6vw serif', 'italic 1.2ch x', '700 min(5px, 1vw) x']) {
      assert.throws(() => fontSizeHits(`<style>.a { font: ${value}; }</style>`, 'svelte', 13, textTokens()), /unresolved font-size/, value);
    }
    assert.deepEqual(fontSizeHits('<style>.a { font: inherit; }</style>', 'svelte', 13, textTokens()), []);
    assert.deepEqual(fontSizeHits('<style>.a { font: 600 var(--text-sm) var(--font-ui); }</style>', 'svelte', 13, textTokens()), []);
  });

  it('a_font_shorthand_with_no_size_fails_loud_unless_it_is_a_global_or_system_font_keyword', () => {
    for (const value of ['600 var(--font-mono)', 'var(--font-ui)', 'italic bold serif', 'inherit bold']) {
      assert.throws(() => fontSizeHits(`<style>.a { font: ${value}; }</style>`, 'svelte', 13, textTokens()), /unresolved font-size/, value);
    }
    for (const value of ['inherit', 'unset', 'caption', 'status-bar', 'REVERT-LAYER']) {
      assert.deepEqual(fontSizeHits(`<style>.a { font: ${value}; }</style>`, 'svelte', 13, textTokens()), [], value);
    }
  });

  it('keyword_font_sizes_resolve_to_the_medium_16px_scale_and_meet_the_11px_floor', () => {
    const scale: Record<string, number> = { 'xx-small': 9, 'x-small': 10, small: 13, medium: 16, large: 18, 'x-large': 24, 'xx-large': 32, 'xxx-large': 48 };
    for (const [keyword, px] of Object.entries(scale)) {
      const expected = px < 11 ? [{ literal: keyword, px }] : [];
      const longhand = fontSizeHits(`<style>.a { font-size: ${keyword}; }</style>`, 'svelte', 13, textTokens());
      const shorthand = fontSizeHits(`<style>.a { font: 600 ${keyword} serif; }</style>`, 'svelte', 13, textTokens());
      const directive = fontSizeHits(`<p style:font-size="${keyword.toUpperCase()}">x</p>`, 'svelte', 13, textTokens());
      assert.deepEqual(longhand.map(({ literal, px: size }) => ({ literal, px: size })), expected, keyword);
      assert.deepEqual(shorthand.map(({ literal, px: size }) => ({ literal, px: size })), expected, keyword);
      assert.deepEqual(directive.map(({ px: size }) => size), px < 11 ? [px] : [], keyword);
    }
    const hits = fontSizeHits('<style>.a { font-size: xx-small; }\n.b { font: x-small serif; }</style>', 'svelte', 13, textTokens());
    assert.deepEqual(
      readingFloorRatchet('ui/src/Example.svelte', hits, 0).map((line) => line.split(':')[1].split(' ')[0]),
      ['1', '2'],
    );
  });

  it('a_style_directive_template_literal_is_read_like_a_string_unless_it_interpolates', () => {
    const hits = fontSizeHits('<p style:font-size={`8px`}>x</p>\n<p style:font-size={`var(--text-sm)`}>y</p>', 'svelte', 13, textTokens());
    assert.deepEqual(hits.map((hit) => `${hit.line} ${hit.literal} ${hit.px}`), ['1 8px 8']);
    assert.throws(() => fontSizeHits('<p style:font-size={`${size}px`}>x</p>', 'svelte', 13, textTokens()), /unresolved font-size/);
  });

  it('extra_literal_font_size_names_the_declaration', () => {
    const hits = fontSizeHits('<style>\n  .a { font-size: 9px; }\n</style>', 'svelte', 13, textTokens());
    assert.deepEqual(fontSizeRatchet('ui/src/Example.svelte', hits, 0), [
      'ui/src/Example.svelte:2 9px: literal font-size; use var(--text-*) (1 literal font sizes, allowance 0)',
    ]);
  });

  it('fewer_literal_font_sizes_say_to_lower_the_allowance', () => {
    assert.deepEqual(fontSizeRatchet('ui/src/Example.svelte', [], 2), [
      'ui/src/Example.svelte: lower the allowance (0 literal font sizes, allowance 2)',
    ]);
  });

  it('screen_files_match_the_literal_font_size_allowance', () => {
    const rootPx = rootFontPx(appCss());
    assert.equal(rootPx, 13);
    assert.deepEqual(Object.keys(FONT_SIZE_ALLOWANCE).sort(), [...FONT_FILES].sort());
    assert.deepEqual(
      ratchetAll(screenFiles(), FONT_SIZE_ALLOWANCE, (file, allowance) => {
        const screen = readScreen(file);
        const hits = screen === null ? [] : fontSizeHits(screen.source, screen.extension, rootPx, textTokens());
        return fontSizeRatchet(file, hits, allowance);
      }),
      [],
    );
  });

  it('sub_11px_font_size_is_its_own_reading_floor_failure', () => {
    const hits = fontSizeHits('<style>\n  .a { font-size: 13px; }\n  .b { font-size: 9px; }\n</style>', 'svelte', 13, textTokens());
    assert.deepEqual(fontSizeRatchet('ui/src/Example.svelte', hits, 0), [
      'ui/src/Example.svelte:2 13px: literal font-size; use var(--text-*) (2 literal font sizes, allowance 0)',
      'ui/src/Example.svelte:3 9px: literal font-size; use var(--text-*) (2 literal font sizes, allowance 0)',
    ]);
    assert.deepEqual(readingFloorRatchet('ui/src/Example.svelte', hits, 0), [
      'ui/src/Example.svelte:3 9px: text below 11px (1 below the reading floor, allowance 0)',
    ]);
  });

  it('fewer_sub_11px_font_sizes_say_to_lower_the_allowance', () => {
    const hits = fontSizeHits('<style>\n  .a { font-size: 12px; }\n</style>', 'svelte', 13, textTokens());
    assert.deepEqual(readingFloorRatchet('ui/src/Example.svelte', hits, 1), [
      'ui/src/Example.svelte: lower the allowance (0 font sizes below 11px, allowance 1)',
    ]);
  });

  it('screen_files_match_the_reading_floor_allowance', () => {
    const rootPx = rootFontPx(appCss());
    assert.deepEqual(Object.keys(READING_FLOOR_ALLOWANCE).sort(), [...FLOOR_FILES].sort());
    assert.deepEqual(
      ratchetAll(screenFiles(), READING_FLOOR_ALLOWANCE, (file, allowance) => {
        const screen = readScreen(file);
        const hits = screen === null ? [] : fontSizeHits(screen.source, screen.extension, rootPx, textTokens());
        return readingFloorRatchet(file, hits, allowance);
      }),
      [],
    );
  });
});

describe('contrast', () => {
  it('checked_contrast_pairs_are_exactly_these', () => {
    assert.deepEqual(PAIRS.map(pairKey), PAIR_KEYS);
    assert.equal(minimumRatio('text'), 4.5);
    assert.equal(minimumRatio('mark'), 3);
  });

  it('each_checked_pair_cites_screen_lines_where_its_ink_and_its_surface_meet', () => {
    const problems = PAIRS.flatMap((pair) => citeProblems(pair));
    assert.deepEqual(problems, []);
  });

  it('a_cite_that_misses_its_rule_or_declaration_or_a_pair_without_ink_and_surface_cites_is_reported', () => {
    const good = at(APP, 'html, body', 'color: var(--ink)');
    const base: CheckedPair = { kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--ground)', ratio: '1', uses: [good, BODY_GROUND] };
    const key = 'light|text|var(--ink)|var(--ground)';
    assert.deepEqual(citeProblems(base), []);
    assert.deepEqual(citeProblems({ ...base, uses: [at(APP, 'html, body', 'color: var(--secondary)'), BODY_GROUND, good] }), [
      `${key}: ui/src/app.css html, body does not contain color: var(--secondary)`,
    ]);
    assert.deepEqual(citeProblems({ ...base, uses: [at(APP, '.no-such-rule', 'color: var(--ink)'), BODY_GROUND] }), [
      `${key}: ui/src/app.css .no-such-rule does not contain color: var(--ink)`,
    ]);
    assert.deepEqual(citeProblems({ ...base, uses: [at(CHART, null, 'no such markup'), good, BODY_GROUND] }), [
      `${key}: ui/src/lib/chart/Chart.svelte markup does not contain no such markup`,
    ]);
    assert.deepEqual(citeProblems({ ...base, uses: [good] }), [`${key}: no cite holds the surface var(--ground)`]);
    assert.deepEqual(citeProblems({ ...base, uses: [at('ui/src/lib/Nope.svelte', null, 'x'), good, BODY_GROUND] }), [
      `${key}: ui/src/lib/Nope.svelte markup is not a file`,
    ]);
    assert.deepEqual(citeProblems({ ...base, theme: 'dark-chart', uses: [good, BODY_GROUND, HYG_SWATCH] }), [
      'dark-chart|text|var(--ink)|var(--ground): ui/src/lib/Grid.svelte is not shown under the dark chart theme',
    ]);
  });

  it('overlay_cards_and_the_app_shell_count_as_shown_under_the_dark_chart_theme_and_day_book_files_do_not', () => {
    const hosted = [
      'ui/src/app.css',
      'ui/src/App.svelte',
      'ui/src/lib/CommandBar.svelte',
      'ui/src/lib/PatientCard.svelte',
      'ui/src/lib/LedgerCard.svelte',
      'ui/src/lib/ClaimsCard.svelte',
      'ui/src/lib/BreakglassReviewsCard.svelte',
      'ui/src/lib/DaySheetCard.svelte',
      'ui/src/lib/ReportCard.svelte',
      'ui/src/lib/menu/Menu.svelte',
      'ui/src/lib/menu/KeyList.svelte',
      'ui/src/lib/chart/Chart.svelte',
    ];
    const dayBookOnly = ['ui/src/lib/Grid.svelte', 'ui/src/lib/Card.svelte', 'ui/src/lib/DayBook.svelte', 'ui/src/lib/Rail.svelte', 'ui/src/lib/SidePanel.svelte'];
    assert.deepEqual(hosted.filter((file) => !CHART_HOSTED.some((pattern) => pattern.test(file))), []);
    assert.deepEqual(dayBookOnly.filter((file) => CHART_HOSTED.some((pattern) => pattern.test(file))), []);
  });

  it('text_ink_pairs_meet_4_5_or_a_named_exception_with_its_ratio', () => {
    const measured = measuredPairs();
    assert.deepEqual(
      measured.filter((pair) => pair.kind === 'text').map((pair) => `${pairKey(pair)}|${roundRatio(pair.value).toFixed(2)}`),
      PAIRS.filter((pair) => pair.kind === 'text').map((pair) => `${pairKey(pair)}|${pair.ratio}`),
    );
    const textExceptions = CONTRAST_EXCEPTIONS.filter((item) => item.kind === 'text');
    assert.deepEqual(
      textExceptions.map((item) => item.name),
      [
        'outside month day on the rail surface',
        'missing perio cell on the done fill',
        'missing perio cell on the done fill in the dark chart',
        'missing perio number on the chart stage',
        'hygienist initials on the role wash',
      ],
    );
    assert.deepEqual(
      contrastProblems(
        measured.filter((pair) => pair.kind === 'text').map((pair) => ({ ...pair, name: pairKey(pair), ratio: pair.value })),
        textExceptions,
      ),
      [],
    );
  });

  it('meaningful_marks_meet_3_to_1_or_a_named_exception_with_its_ratio', () => {
    const measured = measuredPairs();
    assert.deepEqual(
      measured.filter((pair) => pair.kind === 'mark').map((pair) => `${pairKey(pair)}|${roundRatio(pair.value).toFixed(2)}`),
      PAIRS.filter((pair) => pair.kind === 'mark').map((pair) => `${pairKey(pair)}|${pair.ratio}`),
    );
    const markExceptions = CONTRAST_EXCEPTIONS.filter((item) => item.kind === 'mark');
    assert.deepEqual(
      markExceptions.map((item) => `${item.name}|${item.theme}|${item.ink}|${item.surface}|${item.ratio.toFixed(2)}`),
      ['missing perio strike on the done fill in the dark chart|dark-chart|var(--chart-missing)|var(--done-fill)|1.29'],
    );
    assert.deepEqual(
      contrastProblems(
        measured.filter((pair) => pair.kind === 'mark').map((pair) => ({ ...pair, name: pairKey(pair), ratio: pair.value })),
        markExceptions,
      ),
      [],
    );
  });

  it('an_exception_for_ink_from_another_theme_does_not_cover_the_same_tokens_in_one_theme', () => {
    const pair = { name: 'p', kind: 'text' as const, theme: 'dark-chart' as const, ink: 'var(--ink)', surface: 'var(--surface)', ratio: 1.06 };
    const inherited = { ...pair, inkTheme: 'light' as const };
    const exception = { name: 'inherited', kind: 'text' as const, theme: 'dark-chart' as const, inkTheme: 'light' as const, ink: 'var(--ink)', surface: 'var(--surface)', ratio: 1.06 };
    assert.deepEqual(contrastProblems([inherited], [exception]), []);
    assert.deepEqual(contrastProblems([pair], [exception]), [
      'dark-chart var(--ink) on var(--surface) is 1.06:1, below 4.5',
      'inherited: matches no checked pair',
    ]);
    assert.deepEqual(contrastProblems([inherited], []), ['dark-chart var(--ink) (ink from light) on var(--surface) is 1.06:1, below 4.5']);
  });

  it('contrast_problem_messages_name_the_pair_the_ratio_and_the_exception', () => {
    assert.deepEqual(
      contrastProblems(
        [
          { name: 'low', kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--ground)', ratio: 3.209 },
          { name: 'ok', kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--surface)', ratio: 5 },
          { name: 'mark', kind: 'mark', theme: 'light', ink: 'var(--now)', surface: 'var(--surface)', ratio: 2 },
        ],
        [
          { name: 'still failing', kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--ground)', ratio: 3 },
          { name: 'now passing', kind: 'text', theme: 'light', ink: 'var(--ink)', surface: 'var(--surface)', ratio: 5 },
          { name: 'orphan', kind: 'text', theme: 'dark-chart', ink: 'var(--muted)', surface: 'var(--ground)', ratio: 1 },
          { name: 'orphan', kind: 'mark', theme: 'light', ink: 'var(--now)', surface: 'var(--chip-bg)', ratio: 1 },
          { name: '', kind: 'text', theme: 'light', ink: 'var(--alert)', surface: 'var(--ground)', ratio: 1 },
        ],
      ),
      [
        'still failing: measured 3.21, exception says 3',
        'now passing: ratio 5 meets 4.5; remove the exception',
        'light var(--now) on var(--surface) is 2:1, below 3',
        'orphan: matches no checked pair',
        ': matches no checked pair',
        'a contrast exception has no name',
        'orphan: exception name is duplicated',
      ],
    );
    assert.deepEqual(
      contrastProblems([{ name: 'low', kind: 'text', theme: 'dark-chart', ink: 'var(--ghost)', surface: 'var(--done-fill)', ratio: 2.09 }], []),
      ['dark-chart var(--ghost) on var(--done-fill) is 2.09:1, below 4.5'],
    );
  });
});
