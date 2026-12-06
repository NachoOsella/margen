// Theme presets, stored preferences and contrast. Run with `npm test`.
import assert from 'node:assert/strict';
import { afterEach, test } from 'node:test';
import {
  BOOT_DATA,
  DEFAULT_PREFERENCES,
  PRESETS,
  ROLES,
  STORAGE_KEY,
  bootPreferences,
  blend,
  contrast,
  hexToRgb,
  roleColor,
  roleContrast,
  type Preferences,
  type PresetId,
} from '../src/theme.ts';

const IDS = Object.keys(PRESETS) as PresetId[];
const DEFAULTS: Preferences = DEFAULT_PREFERENCES;
const ratio = (a: string, b: string) => contrast(hexToRgb(a), hexToRgb(b));
const rgba = (value: string) => {
  const [r, g, b, a] = /rgba\(([^)]+)\)/.exec(value)![1].split(',').map((part) => Number(part.trim()));
  return { rgb: [r / 255, g / 255, b / 255] as [number, number, number], alpha: a };
};

test('every role reaches its minimum contrast where the reader draws it, in every preset', () => {
  for (const id of IDS) {
    for (const role of ROLES) {
      const { ratio: value, minimum } = roleContrast(DEFAULTS, id, role.token);
      assert.ok(value >= minimum, `${id} ${role.token}: ${value.toFixed(2)} < ${minimum}`);
    }
  }
});

test('UI text keeps AA on the surfaces it sits on', () => {
  for (const id of IDS) {
    const t = PRESETS[id].tokens;
    const pairs: [string, string, string][] = [
      ['--text-normal', '--bg-secondary', 'body on sidebars'],
      ['--text-muted', '--bg-primary', 'muted on page'],
      ['--text-muted', '--bg-elevated', 'muted on sheets'],
      ['--text-faint', '--bg-primary', 'faint on page'],
      ['--text-faint', '--bg-secondary', 'faint on sidebars'],
      ['--text-faint-raised', '--bg-elevated', 'faint on sheets'],
      ['--item-active-ink', '--item-active', 'active row'],
      ['--accent-on', '--accent', 'checkmark on accent'],
      ['--text-normal', '--code-bg', 'code block'],
    ];
    for (const [fg, bg, what] of pairs) {
      const value = ratio(t[fg], t[bg]);
      assert.ok(value >= 4.5, `${id} ${what}: ${value.toFixed(2)}`);
    }
    // Tag chips: tag ink on the tag background (hex or rgba over page).
    const tagBg = t['--tag-bg'].startsWith('#')
      ? hexToRgb(t['--tag-bg'])
      : (() => {
          const soft = rgba(t['--tag-bg']);
          return blend(soft.rgb, soft.alpha, hexToRgb(t['--bg-primary']));
        })();
    const tag = contrast(hexToRgb(t['--md-tag']), tagBg);
    assert.ok(tag >= 4.5, `${id} tag pill: ${tag.toFixed(2)}`);
  }
});

test('the Obsidian presets keep the colors the reader had before themes', () => {
  const before: Record<string, Record<string, string>> = {
    'obsidian-light': {
      '--bg-primary': '#ffffff',
      '--bg-secondary': '#f6f6f6',
      '--bg-elevated': '#ffffff',
      '--code-bg': '#f5f5f5',
      '--border': '#e4e4e4',
      '--border-strong': '#d4d4d4',
      '--text-normal': '#222222',
      '--text-muted': '#5c5c5c',
      '--text-faint': '#6b6b6b',
      '--accent': '#7852ee',
      '--accent-ink': '#6440d6',
      '--item-active': '#e4e4e4',
    },
    'obsidian-dark': {
      '--bg-primary': '#1e1e1e',
      '--bg-secondary': '#262626',
      '--bg-elevated': '#2b2b2b',
      '--code-bg': '#2a2a2a',
      '--border': '#363636',
      '--border-strong': '#444444',
      '--text-normal': '#dadada',
      '--text-muted': '#b3b3b3',
      '--text-faint': '#999999',
      '--accent': '#a88bfa',
      '--accent-ink': '#bba5fc',
      '--item-active': '#363636',
    },
  };
  for (const [id, tokens] of Object.entries(before)) {
    for (const [token, value] of Object.entries(tokens)) assert.equal(PRESETS[id as PresetId].tokens[token], value, `${id} ${token}`);
  }
});

test('Gruvbox Material Dark Hard matches Obsidian Material Gruvbox', () => {
  const t = PRESETS['gruvbox-material-dark-hard'].tokens;
  const expected: Record<string, string> = {
    '--bg-primary': '#1d2021',
    '--bg-secondary': '#1d2021',
    '--code-bg': '#3c3836',
    '--border': '#3c3836',
    '--text-normal': '#d4be98',
    '--text-muted': '#bdae93',
    '--text-faint': '#a89984',
    '--accent': '#7daea3',
    '--accent-on': '#1d2021',
    '--md-link': '#7daea3',
    '--md-title': '#e78a4e',
    '--md-h1': '#ea6962',
    '--md-h2': '#e78a4e',
    '--md-bold': '#e78a4e',
    '--md-h3': '#a9b665',
    '--md-h4': '#89b482',
    '--md-italic': '#89b482',
    '--md-h5': '#7daea3',
    '--md-code': '#7daea3',
    '--md-h6': '#d3869b',
    '--md-marker': '#d3869b',
    '--md-tag': '#89b482',
    '--md-mark': '#e78a4e',
  };
  for (const [token, value] of Object.entries(expected)) assert.equal(t[token], value, token);
  assert.equal(PRESETS['gruvbox-material-dark-hard'].scheme, 'dark');
});

test('every preset defines the same tokens, and every role is one of them', () => {
  const names = Object.keys(PRESETS['obsidian-light'].tokens).sort();
  for (const id of IDS) assert.deepEqual(Object.keys(PRESETS[id].tokens).sort(), names, id);
  for (const role of ROLES) assert.ok(names.includes(role.token), role.token);
  for (const role of ROLES) {
    for (const id of IDS) assert.match(PRESETS[id].tokens[role.token], /^#[0-9a-f]{6}$/, `${id} ${role.token}`);
  }
});

test('stored preferences are validated: unknown values, bad JSON and non-hex colors are dropped', () => {
  assert.deepEqual(bootPreferences(BOOT_DATA, null), DEFAULTS);
  assert.deepEqual(bootPreferences(BOOT_DATA, ''), DEFAULTS);
  assert.deepEqual(bootPreferences(BOOT_DATA, '{not json'), DEFAULTS);
  assert.deepEqual(bootPreferences(BOOT_DATA, '[]'), DEFAULTS);
  assert.deepEqual(bootPreferences(BOOT_DATA, '"dark"'), DEFAULTS);
  assert.deepEqual(bootPreferences(BOOT_DATA, '{"theme":"solarized","textSize":"huge","colors":7}'), DEFAULTS);
  assert.deepEqual(bootPreferences(BOOT_DATA, '{"theme":"__proto__","font":"constructor"}'), DEFAULTS);

  // A theme id from before the reader published `light`/`dark` keeps its palette.
  assert.equal(bootPreferences(BOOT_DATA, '{"theme":"obsidian-dark"}').theme, 'dark');

  const prefs = bootPreferences(
    BOOT_DATA,
    JSON.stringify({
      theme: 'gruvbox-material-dark-hard',
      font: 'system-serif',
      textSize: 'extra-large',
      lineSpacing: 'relaxed',
      showStatistics: false,
      colors: {
        'gruvbox-material-dark-hard': {
          '--md-h1': '#ABCDEF',
          '--md-h2': 'red',
          '--md-h3': '#fff',
          '--md-h4': '#123456; background: url(x)',
          '--md-h5': '#12345g',
          '--md-h6': 12,
          '--position': '#123456',
          'background-image': '#123456',
        },
        'obsidian-light': { '--md-link': '#00ff00', '--md-bold': ['#000000'] },
        'not-a-preset': { '--md-h1': '#000000' },
        'obsidian-dark': { '--md-h1': 'nope' },
      },
    }),
  );
  assert.deepEqual(prefs, {
    theme: 'gruvbox-material-dark-hard',
    font: 'system-serif',
    textSize: 'extra-large',
    lineSpacing: 'relaxed',
    showStatistics: false,
    colors: {
      'gruvbox-material-dark-hard': { '--md-h1': '#abcdef' },
      'obsidian-light': { '--md-link': '#00ff00' },
    },
  });
});

test('overrides belong to one preset and fall back to its defaults elsewhere', () => {
  const prefs: Preferences = { ...DEFAULTS, theme: 'dark', colors: { 'obsidian-dark': { '--md-h1': '#ff0000' } } };
  assert.equal(roleColor(prefs, 'obsidian-dark', '--md-h1'), '#ff0000');
  assert.equal(roleColor(prefs, 'obsidian-light', '--md-h1'), PRESETS['obsidian-light'].tokens['--md-h1']);
  assert.equal(roleColor(prefs, 'gruvbox-material-dark-hard', '--md-h1'), '#ea6962');
});

test('contrast follows overrides: a dim heading or a new page color is flagged', () => {
  const dim: Preferences = { ...DEFAULTS, colors: { 'obsidian-dark': { '--md-h2': '#333333' } } };
  const h2 = roleContrast(dim, 'obsidian-dark', '--md-h2');
  assert.ok(h2.ratio < h2.minimum);
  const page: Preferences = { ...DEFAULTS, colors: { 'obsidian-light': { '--bg-primary': '#333333' } } };
  const body = roleContrast(page, 'obsidian-light', '--md-h1');
  assert.ok(body.ratio < 4.5);
  const surface = roleContrast(page, 'obsidian-light', '--bg-primary');
  assert.ok(surface.ratio < surface.minimum);
});

// A stand-in for the few DOM pieces the boot script touches.
type FakeMeta = { attrs: Map<string, string>; removed: boolean };
function fakeDom(stored: string | null, dark: boolean, storageThrows = false, metaCount = 2) {
  const props = new Map<string, string>();
  const dataset: Record<string, string> = {};
  const style = { colorScheme: '', setProperty: (name: string, value: string) => props.set(name, value) };
  const metas: FakeMeta[] = Array.from({ length: metaCount }, () => ({ attrs: new Map([['content', '#ffffff'], ['media', 'm']]), removed: false }));
  const listeners: (() => void)[] = [];
  const g = globalThis as Record<string, unknown>;
  g.window = {
    localStorage: {
      getItem: (key: string) => {
        if (storageThrows) throw new Error('SecurityError');
        return key === STORAGE_KEY ? stored : null;
      },
    },
    matchMedia: () => ({ matches: dark, addEventListener: (_: string, fn: () => void) => listeners.push(fn) }),
  };
  const element = (meta: FakeMeta) => ({
    setAttribute: (name: string, value: string) => meta.attrs.set(name, value),
    removeAttribute: (name: string) => meta.attrs.delete(name),
    remove: () => {
      meta.removed = true;
    },
  });
  g.document = {
    documentElement: { style, dataset },
    head: { appendChild: () => undefined },
    createElement: () => {
      const meta: FakeMeta = { attrs: new Map(), removed: false };
      metas.push(meta);
      return element(meta);
    },
    querySelectorAll: () => metas.map(element),
  };
  return { props, dataset, style, metas, listeners };
}

afterEach(() => {
  const g = globalThis as Record<string, unknown>;
  delete g.window;
  delete g.document;
});

test('the boot script applies theme, font, size, spacing and overrides before the app runs', () => {
  const dom = fakeDom(
    JSON.stringify({
      theme: 'gruvbox-material-dark-hard',
      font: 'system-serif',
      textSize: 'large',
      lineSpacing: 'relaxed',
      colors: { 'gruvbox-material-dark-hard': { '--md-h1': '#112233', '--accent': '#336699' } },
    }),
    false,
  );
  bootPreferences(BOOT_DATA);
  assert.equal(dom.dataset.theme, 'gruvbox-material-dark-hard');
  assert.equal(dom.dataset.font, 'system-serif');
  assert.equal(dom.dataset.textSize, 'large');
  assert.equal(dom.dataset.lineSpacing, 'relaxed');
  assert.equal(dom.style.colorScheme, 'dark');
  assert.equal(dom.props.get('--bg-primary'), '#1d2021');
  assert.equal(dom.props.get('--md-h1'), '#112233');
  assert.equal(dom.props.get('--md-h2'), '#e78a4e');
  // A custom accent also tints the soft fills drawn from it.
  assert.equal(dom.props.get('--accent-soft'), 'color-mix(in srgb, #336699 14%, transparent)');
  // One browser bar color for every scheme: the page's own background.
  assert.equal(dom.metas[0].attrs.get('content'), '#1d2021');
  assert.equal(dom.metas[0].attrs.has('media'), false);
  assert.equal(dom.metas[1].removed, true);
  assert.equal(dom.listeners.length, 1);
});

test('default theme is Material Gruvbox; System follows OS scheme; unreadable storage falls back to default', () => {
  let dom = fakeDom(null, true);
  bootPreferences(BOOT_DATA);
  assert.equal(dom.dataset.theme, 'gruvbox-material-dark-hard');
  assert.equal(dom.metas[0].attrs.get('content'), '#1d2021');

  dom = fakeDom('{"theme":"system"}', true);
  bootPreferences(BOOT_DATA);
  assert.equal(dom.dataset.theme, 'dark');
  assert.equal(dom.metas[0].attrs.get('content'), '#1e1e1e');

  dom = fakeDom('{"theme":"dark"}', false, true);
  assert.deepEqual(bootPreferences(BOOT_DATA), DEFAULTS);
  assert.equal(dom.dataset.theme, 'gruvbox-material-dark-hard');
  assert.equal(dom.dataset.font, 'jetbrains-mono');
  assert.equal(dom.dataset.textSize, 'regular');
  assert.equal(dom.props.get('--accent-soft'), PRESETS['gruvbox-material-dark-hard'].tokens['--accent-soft']);
});

test('the boot script adds the browser bar color when the page has none yet', () => {
  const dom = fakeDom('{"theme":"dark"}', false, false, 0);
  bootPreferences(BOOT_DATA);
  assert.equal(dom.metas.length, 1);
  assert.equal(dom.metas[0].attrs.get('name'), 'theme-color');
  assert.equal(dom.metas[0].attrs.get('content'), '#1e1e1e');
});

test('the boot script is self-contained, so the build can inline its source', () => {
  const source = bootPreferences.toString();
  // Only its parameters, globals and its own name; no imported helper may be referenced.
  for (const name of ['PRESETS', 'ROLES', 'THEMES', 'FONTS', 'TEXT_SIZES', 'LINE_SPACINGS', 'STORAGE_KEY', 'DEFAULT_PREFERENCES', 'resolvePreset', 'roleColor', 'ALIASES']) {
    assert.ok(!new RegExp(`\\b${name}\\b`).test(source), name);
  }
});
