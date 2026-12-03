import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DEFAULT_PREFERENCES, readPreferences, savePreferences } from '../src/preferences.ts';

test('reader settings survive a reload and fall back for missing or invalid values', (t) => {
  let data: string | null = null;
  Object.defineProperty(globalThis, 'window', {
    configurable: true,
    value: { localStorage: { getItem: () => data, setItem: (_key: string, value: string) => { data = value; } } },
  });
  t.after(() => Reflect.deleteProperty(globalThis, 'window'));

  assert.deepEqual(readPreferences(), DEFAULT_PREFERENCES);
  assert.equal(readPreferences().font, 'jetbrains-mono');
  const chosen = {
    theme: 'gruvbox-material-dark-hard', font: 'system-serif', textSize: 'extra-large', lineSpacing: 'relaxed', showBacklinks: false, showStatistics: false,
  } as const;
  savePreferences(chosen);
  assert.deepEqual(readPreferences(), chosen);

  data = '{"theme":"sepia","lineSpacing":"relaxed","showStatistics":"false"}';
  assert.deepEqual(readPreferences(), { ...DEFAULT_PREFERENCES, lineSpacing: 'relaxed' });
  assert.equal(readPreferences().font, 'jetbrains-mono');

  data = '{"font":"unknown"}';
  assert.equal(readPreferences().font, 'jetbrains-mono');

  data = '{';
  assert.deepEqual(readPreferences(), DEFAULT_PREFERENCES);
});
