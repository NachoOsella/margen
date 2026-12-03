const KEY = 'margen-web-next:reader-preferences';
export const DARK_QUERY = '(prefers-color-scheme: dark)';

export type Preferences = {
  theme: 'system' | 'light' | 'dark' | 'gruvbox-material-dark-hard';
  font: 'jetbrains-mono' | 'system-sans' | 'system-serif';
  textSize: 'regular' | 'large' | 'extra-large';
  lineSpacing: 'regular' | 'relaxed';
  showBacklinks: boolean;
  showStatistics: boolean;
};

export const DEFAULT_PREFERENCES: Preferences = {
  theme: 'system',
  font: 'jetbrains-mono',
  textSize: 'regular',
  lineSpacing: 'regular',
  showBacklinks: true,
  showStatistics: true,
};

export function applyTheme(theme: Preferences['theme'], prefersDark: boolean): void {
  const resolved = theme === 'system' ? (prefersDark ? 'dark' : 'light') : theme;
  document.documentElement.dataset.theme = resolved;
  const background = getComputedStyle(document.documentElement).getPropertyValue('--bg-primary').trim();
  if (background) document.querySelector('meta[name="theme-color"]')?.setAttribute('content', background);
}

export function readPreferences(): Preferences {
  try {
    const saved = JSON.parse(window.localStorage.getItem(KEY) ?? 'null') as Partial<Preferences> | null;
    const theme = saved?.theme;
    return {
      theme: theme === 'light' || theme === 'dark' || theme === 'gruvbox-material-dark-hard' ? theme : DEFAULT_PREFERENCES.theme,
      font: saved?.font === 'system-sans' || saved?.font === 'system-serif' ? saved.font : DEFAULT_PREFERENCES.font,
      textSize: saved?.textSize === 'large' || saved?.textSize === 'extra-large' ? saved.textSize : DEFAULT_PREFERENCES.textSize,
      lineSpacing: saved?.lineSpacing === 'relaxed' ? saved.lineSpacing : DEFAULT_PREFERENCES.lineSpacing,
      showBacklinks: typeof saved?.showBacklinks === 'boolean' ? saved.showBacklinks : DEFAULT_PREFERENCES.showBacklinks,
      showStatistics: typeof saved?.showStatistics === 'boolean' ? saved.showStatistics : DEFAULT_PREFERENCES.showStatistics,
    };
  } catch {
    return DEFAULT_PREFERENCES;
  }
}

export function savePreferences(preferences: Preferences): void {
  try {
    window.localStorage.setItem(KEY, JSON.stringify(preferences));
  } catch {
    // Changes still apply for the current page if browser storage is unavailable.
  }
}
