// Reading themes, text size, fonts and per-role colors. Pure data and functions: the build inlines
// `bootPreferences` into index.html so the first paint already has the stored preferences, the lazy
// Settings panel reuses it to apply a change, and `node --test` checks the presets' contrast.

export type PresetId = 'obsidian-light' | 'obsidian-dark' | 'gruvbox-material-dark-hard';
/** What is stored: `light` and `dark` are the preset ids the reader publishes. */
export type ThemeId = 'system' | 'light' | 'dark' | 'gruvbox-material-dark-hard';
export type Font = 'jetbrains-mono' | 'system-sans' | 'system-serif';
export type TextSize = 'regular' | 'large' | 'extra-large';
export type LineSpacing = 'regular' | 'relaxed';

export type Preferences = {
  theme: ThemeId;
  font: Font;
  textSize: TextSize;
  lineSpacing: LineSpacing;
  showBacklinks: boolean;
  showStatistics: boolean;
  /** Color overrides per preset, so comparing presets never loses a change. Keys are role tokens. */
  colors: Partial<Record<PresetId, Record<string, string>>>;
};

export const STORAGE_KEY = 'margen-web-next:reader-preferences';
export const THEMES: ThemeId[] = ['system', 'light', 'dark', 'gruvbox-material-dark-hard'];
export const FONTS: Font[] = ['jetbrains-mono', 'system-sans', 'system-serif'];
export const TEXT_SIZES: TextSize[] = ['regular', 'large', 'extra-large'];
export const LINE_SPACINGS: LineSpacing[] = ['regular', 'relaxed'];

export const DEFAULT_PREFERENCES: Preferences = {
  theme: 'system',
  font: 'jetbrains-mono',
  textSize: 'regular',
  lineSpacing: 'regular',
  showBacklinks: true,
  showStatistics: true,
  colors: {},
};

// A theme id from before the reader published `light`/`dark` still opens with its palette.
const ALIASES: Record<string, ThemeId> = {
  'obsidian-light': 'light',
  'obsidian-dark': 'dark',
};

type Preset = { scheme: 'light' | 'dark'; tokens: Record<string, string> };

// Surfaces, text and UI states. Light and dark are the desktop's Obsidian palettes
// (crates/core-config/src/theme.rs); Gruvbox Material Dark Hard keeps its green accent.
const LIGHT: Preset = {
  scheme: 'light',
  tokens: {
    '--bg-primary': '#ffffff',
    '--bg-secondary': '#f6f6f6',
    '--bg-elevated': '#ffffff',
    '--code-bg': '#f5f5f5',
    '--border': '#e4e4e4',
    '--border-strong': '#d4d4d4',
    '--text-normal': '#222222',
    '--text-muted': '#5c5c5c',
    '--text-faint': '#6b6b6b',
    '--text-faint-raised': '#6b6b6b',
    '--accent': '#7852ee',
    '--accent-ink': '#6440d6',
    '--accent-on': '#ffffff',
    '--accent-soft': 'rgba(120, 82, 238, 0.1)',
    '--item-active': '#e4e4e4',
    '--item-active-ink': '#222222',
    '--item-hover': '#efefef',
    '--item-press': '#dddddd',
    '--selection': 'rgba(120, 82, 238, 0.22)',
    '--tint': 'rgba(34, 34, 34, 0.04)',
    '--mark-alpha': '45%',
    '--callout-ink': '48%',
    '--scrim': 'rgba(0, 0, 0, 0.2)',
    '--shadow-sheet': '0 -1px 0 #e4e4e4, 0 -12px 40px rgba(0, 0, 0, 0.12)',
    '--skeleton': '#ececec',
    '--scroll-shadow': 'rgba(0, 0, 0, 0.18)',
    '--md-title': '#222222',
    '--md-h1': '#222222',
    '--md-h2': '#222222',
    '--md-h3': '#222222',
    '--md-h4': '#222222',
    '--md-h5': '#222222',
    '--md-h6': '#222222',
    '--md-marker': '#6b6b6b',
    '--md-task': '#7852ee',
    '--md-bold': '#222222',
    '--md-italic': '#222222',
    '--md-del': '#5c5c5c',
    '--md-underline': '#222222',
    '--md-link': '#7852ee',
    '--md-link-underline': '#c9baf8',
    '--md-tag': '#6440d6',
    '--md-code': '#222222',
    '--md-quote': '#7852ee',
    '--md-mark': '#f0c674',
    '--md-th': '#222222',
    '--callout-info': '#7aa2f7',
    '--callout-tip': '#4cc2a5',
    '--callout-success': '#4caf7d',
    '--callout-warning': '#e0b341',
    '--callout-danger': '#e05252',
    '--callout-abstract': '#54c2c2',
  },
};

const DARK: Preset = {
  scheme: 'dark',
  tokens: {
    '--bg-primary': '#1e1e1e',
    '--bg-secondary': '#262626',
    '--bg-elevated': '#2b2b2b',
    '--code-bg': '#2a2a2a',
    '--border': '#363636',
    '--border-strong': '#444444',
    '--text-normal': '#dadada',
    '--text-muted': '#b3b3b3',
    '--text-faint': '#999999',
    '--text-faint-raised': '#999999',
    '--accent': '#a88bfa',
    '--accent-ink': '#bba5fc',
    '--accent-on': '#1e1e1e',
    '--accent-soft': 'rgba(168, 139, 250, 0.16)',
    '--item-active': '#363636',
    '--item-active-ink': '#dadada',
    '--item-hover': '#2e2e2e',
    '--item-press': '#3d3d3d',
    '--selection': 'rgba(168, 139, 250, 0.3)',
    '--tint': 'rgba(218, 218, 218, 0.05)',
    '--mark-alpha': '22%',
    '--callout-ink': '72%',
    '--scrim': 'rgba(0, 0, 0, 0.45)',
    '--shadow-sheet': '0 -1px 0 #363636, 0 -12px 40px rgba(0, 0, 0, 0.45)',
    '--skeleton': '#2c2c2c',
    '--scroll-shadow': 'rgba(255, 255, 255, 0.2)',
    '--md-title': '#dadada',
    '--md-h1': '#dadada',
    '--md-h2': '#dadada',
    '--md-h3': '#dadada',
    '--md-h4': '#dadada',
    '--md-h5': '#dadada',
    '--md-h6': '#dadada',
    '--md-marker': '#999999',
    '--md-task': '#a88bfa',
    '--md-bold': '#dadada',
    '--md-italic': '#dadada',
    '--md-del': '#b3b3b3',
    '--md-underline': '#dadada',
    '--md-link': '#a88bfa',
    '--md-link-underline': '#554a76',
    '--md-tag': '#bba5fc',
    '--md-code': '#dadada',
    '--md-quote': '#a88bfa',
    '--md-mark': '#f0c674',
    '--md-th': '#dadada',
    '--callout-info': '#7aa2f7',
    '--callout-tip': '#4cc2a5',
    '--callout-success': '#4caf7d',
    '--callout-warning': '#e0b341',
    '--callout-danger': '#e05252',
    '--callout-abstract': '#54c2c2',
  },
};

// Faint text is #948576 on the page; on raised surfaces (sheets, dialogs) it would fall below
// 4.5:1, so those use a lighter step of the same hue.
const GRUVBOX: Preset = {
  scheme: 'dark',
  tokens: {
    '--bg-primary': '#1d2021',
    '--bg-secondary': '#181a1b',
    '--bg-elevated': '#282828',
    '--code-bg': '#282828',
    '--border': '#3c3836',
    '--border-strong': '#504945',
    '--text-normal': '#d4be98',
    '--text-muted': '#a89984',
    '--text-faint': '#948576',
    '--text-faint-raised': '#a08f7f',
    '--accent': '#a9b665',
    '--accent-ink': '#a9b665',
    '--accent-on': '#1d2021',
    '--accent-soft': 'rgba(169, 182, 101, 0.14)',
    '--item-active': '#2c2b29',
    '--item-active-ink': '#a9b665',
    '--item-hover': '#252423',
    '--item-press': '#32302f',
    '--selection': 'rgba(169, 182, 101, 0.24)',
    '--tint': 'rgba(212, 190, 152, 0.05)',
    '--mark-alpha': '25%',
    '--callout-ink': '85%',
    '--scrim': 'rgba(0, 0, 0, 0.5)',
    '--shadow-sheet': '0 -1px 0 #3c3836, 0 -12px 40px rgba(0, 0, 0, 0.5)',
    '--skeleton': '#282828',
    '--scroll-shadow': 'rgba(212, 190, 152, 0.2)',
    '--md-title': '#ea6962',
    '--md-h1': '#ea6962',
    '--md-h2': '#e78a4e',
    '--md-h3': '#d8a657',
    '--md-h4': '#a9b665',
    '--md-h5': '#89b482',
    '--md-h6': '#d3869b',
    '--md-marker': '#a89984',
    '--md-task': '#a9b665',
    '--md-bold': '#e78a4e',
    '--md-italic': '#a9b665',
    '--md-del': '#a89984',
    '--md-underline': '#d8a657',
    '--md-link': '#7daea3',
    '--md-link-underline': '#43594f',
    '--md-tag': '#a9b665',
    '--md-code': '#89b482',
    '--md-quote': '#89b482',
    '--md-mark': '#d8a657',
    '--md-th': '#d4be98',
    '--callout-info': '#7daea3',
    '--callout-tip': '#89b482',
    '--callout-success': '#a9b665',
    '--callout-warning': '#d8a657',
    '--callout-danger': '#ea6962',
    '--callout-abstract': '#89b482',
  },
};

export const PRESETS: Record<PresetId, Preset> = {
  'obsidian-light': LIGHT,
  'obsidian-dark': DARK,
  'gruvbox-material-dark-hard': GRUVBOX,
};

/**
 * How a role's color is checked: text needs 4.5:1 and marks, rules and strokes 3:1 on the page;
 * a highlight is checked by the text on it, a callout by its title on its own tint.
 */
type Check = 'text' | 'code' | 'graphic' | 'mark' | 'callout' | 'surface' | 'decor';

export type Role = { token: string; label: string; group: string; check: Check };

// Every role here is wired to the reader's CSS; a role without a visible effect does not belong.
export const ROLES: Role[] = [
  { token: '--md-title', label: 'Note title', group: 'Headings', check: 'text' },
  { token: '--md-h1', label: 'Heading 1', group: 'Headings', check: 'text' },
  { token: '--md-h2', label: 'Heading 2', group: 'Headings', check: 'text' },
  { token: '--md-h3', label: 'Heading 3', group: 'Headings', check: 'text' },
  { token: '--md-h4', label: 'Heading 4', group: 'Headings', check: 'text' },
  { token: '--md-h5', label: 'Heading 5', group: 'Headings', check: 'text' },
  { token: '--md-h6', label: 'Heading 6', group: 'Headings', check: 'text' },
  { token: '--md-marker', label: 'Bullets and numbers', group: 'Lists', check: 'graphic' },
  { token: '--md-task', label: 'Done task', group: 'Lists', check: 'graphic' },
  { token: '--md-bold', label: 'Bold', group: 'Emphasis', check: 'text' },
  { token: '--md-italic', label: 'Italic', group: 'Emphasis', check: 'text' },
  { token: '--md-del', label: 'Strikethrough', group: 'Emphasis', check: 'text' },
  { token: '--md-underline', label: 'Underline stroke', group: 'Emphasis', check: 'graphic' },
  { token: '--md-mark', label: 'Highlight', group: 'Emphasis', check: 'mark' },
  { token: '--md-link', label: 'Links', group: 'Links and tags', check: 'text' },
  { token: '--md-link-underline', label: 'Link underline', group: 'Links and tags', check: 'decor' },
  { token: '--md-tag', label: 'Tags', group: 'Links and tags', check: 'text' },
  { token: '--md-code', label: 'Inline code', group: 'Code and tables', check: 'code' },
  { token: '--md-th', label: 'Table headers', group: 'Code and tables', check: 'text' },
  { token: '--md-quote', label: 'Quote rule', group: 'Quotes and callouts', check: 'graphic' },
  { token: '--callout-info', label: 'Note callout', group: 'Quotes and callouts', check: 'callout' },
  { token: '--callout-tip', label: 'Tip callout', group: 'Quotes and callouts', check: 'callout' },
  { token: '--callout-success', label: 'Success callout', group: 'Quotes and callouts', check: 'callout' },
  { token: '--callout-warning', label: 'Warning callout', group: 'Quotes and callouts', check: 'callout' },
  { token: '--callout-danger', label: 'Danger callout', group: 'Quotes and callouts', check: 'callout' },
  { token: '--bg-primary', label: 'Page background', group: 'Surfaces', check: 'surface' },
  { token: '--text-normal', label: 'Body text', group: 'Surfaces', check: 'text' },
  { token: '--accent', label: 'Accent', group: 'Surfaces', check: 'graphic' },
];

export const BOOT_DATA = {
  key: STORAGE_KEY,
  themes: THEMES,
  fonts: FONTS,
  textSizes: TEXT_SIZES,
  lineSpacings: LINE_SPACINGS,
  aliases: ALIASES,
  roles: ROLES.map((role) => role.token),
  presets: PRESETS,
};

/**
 * Reads, validates and applies the reader preferences, and returns the clean result. The build
 * inlines this function in `<head>` through `Function.prototype.toString`, so it must not reference
 * anything outside its own body. `raw` is the stored JSON; when it is undefined the function reads
 * localStorage. Only known values, whitelisted role tokens and `#rrggbb` colors survive; anything
 * else falls back to the defaults.
 */
export function bootPreferences(data: typeof BOOT_DATA, raw?: string | null): Preferences {
  const w = typeof window === 'undefined' ? undefined : (window as Window & { __margenWatch?: boolean });
  let source = raw;
  if (source === undefined) {
    try {
      source = w ? w.localStorage.getItem(data.key) : null;
    } catch {
      source = null;
    }
  }
  let parsed: unknown = null;
  try {
    parsed = source ? JSON.parse(source) : null;
  } catch {
    parsed = null;
  }
  const input = parsed && typeof parsed === 'object' ? (parsed as Record<string, unknown>) : {};
  const pick = <T extends string>(values: T[], value: unknown): T | undefined =>
    typeof value === 'string' && (values as string[]).indexOf(value) >= 0 ? (value as T) : undefined;
  // `hasOwnProperty` keeps names such as `__proto__` from reading the object's prototype.
  const alias =
    typeof input.theme === 'string' && Object.prototype.hasOwnProperty.call(data.aliases, input.theme)
      ? (data.aliases as Record<string, ThemeId>)[input.theme]
      : undefined;
  const prefs: Preferences = {
    theme: alias ?? pick(data.themes, input.theme) ?? 'system',
    font: pick(data.fonts, input.font) ?? 'jetbrains-mono',
    textSize: pick(data.textSizes, input.textSize) ?? 'regular',
    lineSpacing: pick(data.lineSpacings, input.lineSpacing) ?? 'regular',
    showBacklinks: typeof input.showBacklinks === 'boolean' ? input.showBacklinks : true,
    showStatistics: typeof input.showStatistics === 'boolean' ? input.showStatistics : true,
    colors: {},
  };
  const colors = input.colors && typeof input.colors === 'object' ? (input.colors as Record<string, unknown>) : {};
  for (const id of Object.keys(data.presets)) {
    const set = colors[id];
    if (!set || typeof set !== 'object') continue;
    const clean: Record<string, string> = {};
    for (const token of data.roles) {
      const value = (set as Record<string, unknown>)[token];
      if (typeof value === 'string' && /^#[0-9a-fA-F]{6}$/.test(value)) clean[token] = value.toLowerCase();
    }
    if (Object.keys(clean).length) prefs.colors[id as PresetId] = clean;
  }
  if (!w || typeof document === 'undefined') return prefs;

  const media = w.matchMedia('(prefers-color-scheme: dark)');
  const preset = prefs.theme === 'system' ? (media.matches ? 'obsidian-dark' : 'obsidian-light') : prefs.theme === 'light' ? 'obsidian-light' : prefs.theme === 'dark' ? 'obsidian-dark' : 'gruvbox-material-dark-hard';
  const tokens: Record<string, string> = { ...data.presets[preset as PresetId].tokens, ...(prefs.colors[preset as PresetId] ?? {}) };
  // A custom accent also tints the soft fills drawn from it (tag pills, a landed block). The value
  // passed the hex check above, so it is safe inside the color function.
  if (tokens['--accent'] !== data.presets[preset as PresetId].tokens['--accent']) tokens['--accent-soft'] = 'color-mix(in srgb, ' + tokens['--accent'] + ' 14%, transparent)';
  const root = document.documentElement;
  for (const name of Object.keys(tokens)) root.style.setProperty(name, tokens[name]);
  root.style.colorScheme = data.presets[preset as PresetId].scheme;
  // The published theme ids: `light`, `dark` and the Gruvbox preset's own id.
  root.dataset.theme = preset === 'obsidian-dark' ? 'dark' : preset === 'obsidian-light' ? 'light' : preset;
  root.dataset.font = prefs.font;
  root.dataset.textSize = prefs.textSize;
  root.dataset.lineSpacing = prefs.lineSpacing;
  // One browser bar color, the page's own background. The script runs before the rest of <head> is
  // parsed, so it adds the tag itself; index.html has none that could win over it.
  const metas = document.querySelectorAll('meta[name="theme-color"]');
  let meta = metas[0];
  for (let i = 1; i < metas.length; i += 1) metas[i].remove();
  if (!meta) {
    meta = document.createElement('meta');
    meta.setAttribute('name', 'theme-color');
    document.head.appendChild(meta);
  }
  meta.setAttribute('content', tokens['--bg-primary']);
  meta.removeAttribute('media');
  if (!w.__margenWatch) {
    w.__margenWatch = true;
    const self = bootPreferences;
    media.addEventListener('change', () => self(data));
  }
  return prefs;
}

/** The preset a theme shows: System follows the device. */
export function resolvePreset(theme: ThemeId, systemDark: boolean): PresetId {
  if (theme === 'system') return systemDark ? 'obsidian-dark' : 'obsidian-light';
  return theme === 'light' ? 'obsidian-light' : theme === 'dark' ? 'obsidian-dark' : theme;
}

/** A role's color in a preset, with the reader's override if there is one. */
export function roleColor(prefs: Preferences, preset: PresetId, token: string): string {
  return prefs.colors[preset]?.[token] ?? PRESETS[preset].tokens[token];
}

// WCAG 2 contrast on sRGB hex colors; `alpha` blends over a base the way CSS composites.
type Rgb = [number, number, number];

export function hexToRgb(hex: string): Rgb {
  const n = Number.parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => v / 255) as Rgb;
}

export function blend(top: Rgb, alpha: number, base: Rgb): Rgb {
  return top.map((v, i) => v * alpha + base[i] * (1 - alpha)) as Rgb;
}

function luminance(rgb: Rgb): number {
  const [r, g, b] = rgb.map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: Rgb, b: Rgb): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}

/**
 * The contrast a role reaches where the reader draws it, and the minimum it needs: text on the
 * page, highlighted body text, a callout title on its tint, or body text on a new background.
 */
export function roleContrast(prefs: Preferences, preset: PresetId, token: string): { ratio: number; minimum: number } {
  const role = ROLES.find((entry) => entry.token === token);
  const color = (name: string) => hexToRgb(roleColor(prefs, preset, name));
  const tokens = PRESETS[preset].tokens;
  const page = color('--bg-primary');
  const text = color('--text-normal');
  const value = color(token);
  switch (role?.check) {
    case 'graphic':
      return { ratio: contrast(value, page), minimum: 3 };
    case 'decor':
      // The link's own color carries the meaning; its underline is a quiet second cue.
      return { ratio: contrast(value, page), minimum: 1 };
    case 'mark':
      return { ratio: contrast(text, blend(value, Number.parseFloat(tokens['--mark-alpha']) / 100, page)), minimum: 4.5 };
    case 'callout': {
      const ink = Number.parseFloat(tokens['--callout-ink']) / 100;
      return { ratio: contrast(blend(value, ink, text), blend(value, 0.09, page)), minimum: 4.5 };
    }
    case 'code':
      // Inline code sits on its own background, not on the page.
      return { ratio: contrast(value, color('--code-bg')), minimum: 4.5 };
    case 'surface':
      return { ratio: contrast(text, value), minimum: 4.5 };
    default:
      return { ratio: contrast(value, page), minimum: 4.5 };
  }
}
