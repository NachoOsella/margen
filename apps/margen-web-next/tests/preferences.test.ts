// The public settings module: one key, one schema, defaults for anything missing. Run with
// `npm test`.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DEFAULT_PREFERENCES, STORAGE_KEY, readPreferences, savePreferences } from '../src/preferences.ts';

function fakeStorage() {
  const store = new Map<string, string>();
  const g = globalThis as Record<string, unknown>;
  g.window = {
    localStorage: {
      getItem: (key: string) => (store.has(key) ? (store.get(key) as string) : null),
      setItem: (key: string, value: string) => {
        store.set(key, value);
      },
    },
  };
  return store;
}

test('reader settings survive a reload under one key and fall back for invalid values', (t) => {
  const store = fakeStorage();
  t.after(() => Reflect.deleteProperty(globalThis, 'window'));

  assert.deepEqual(readPreferences(), DEFAULT_PREFERENCES);
  assert.equal(readPreferences().font, 'jetbrains-mono');

  const chosen = {
    theme: 'gruvbox-material-dark-hard',
    font: 'system-serif',
    textSize: 'extra-large',
    lineSpacing: 'relaxed',
    showBacklinks: false,
    showStatistics: false,
    colors: { 'gruvbox-material-dark-hard': { '--md-h1': '#ea6962' } },
  } as const;
  savePreferences(chosen);
  assert.deepEqual([...store.keys()], [STORAGE_KEY]);
  assert.deepEqual(readPreferences(), chosen);

  store.set(STORAGE_KEY, '{"theme":"sepia","lineSpacing":"relaxed","showStatistics":"false"}');
  assert.deepEqual(readPreferences(), { ...DEFAULT_PREFERENCES, lineSpacing: 'relaxed' });

  store.set(STORAGE_KEY, '{"font":"unknown","textSize":"huge"}');
  assert.equal(readPreferences().font, 'jetbrains-mono');
  assert.equal(readPreferences().textSize, 'regular');

  store.set(STORAGE_KEY, '{');
  assert.deepEqual(readPreferences(), DEFAULT_PREFERENCES);
});

test('storage that throws leaves the defaults in place', (t) => {
  const g = globalThis as Record<string, unknown>;
  g.window = {
    localStorage: {
      getItem: () => {
        throw new Error('SecurityError');
      },
      setItem: () => {
        throw new Error('QuotaExceededError');
      },
    },
  };
  t.after(() => Reflect.deleteProperty(globalThis, 'window'));
  assert.deepEqual(readPreferences(), DEFAULT_PREFERENCES);
  assert.doesNotThrow(() => savePreferences({ ...DEFAULT_PREFERENCES, theme: 'dark' }));
});
