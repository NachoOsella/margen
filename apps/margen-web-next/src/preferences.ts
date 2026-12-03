// The public shape of the reader's settings: one key, validated before the first paint by the
// script the build inlines (see theme.ts), and saved here when the Settings panel changes a value.
import { BOOT_DATA, STORAGE_KEY, bootPreferences, type Preferences } from './theme.ts';

export { DEFAULT_PREFERENCES, STORAGE_KEY } from './theme.ts';
export type { Font, LineSpacing, Preferences, TextSize, ThemeId } from './theme.ts';

/** The stored preferences, with defaults for anything missing or invalid. Also applies them. */
export function readPreferences(raw?: string | null): Preferences {
  return bootPreferences(BOOT_DATA, raw);
}

/** Applies the preferences to the page without writing them, such as after a reset. */
export function applyPreferences(preferences: Preferences): void {
  bootPreferences(BOOT_DATA, JSON.stringify(preferences));
}

/** Stores the preferences when the browser allows it, and applies them either way. */
export function savePreferences(preferences: Preferences): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(preferences));
  } catch {
    // Private browsing or full storage: the choice lasts until the page is closed.
  }
  applyPreferences(preferences);
}
