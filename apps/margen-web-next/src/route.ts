// Routes live in the query string (`?n=<vault path>`), which keeps the fragment free for native
// heading anchors and needs no server rewrites on a GitHub Pages subpath.
export function readRouteNote(): string | null {
  return new URLSearchParams(window.location.search).get('n');
}

export function noteHref(path: string): string {
  return `?n=${encodeURIComponent(path).replace(/%2F/g, '/')}`;
}

// Only the Pages build ships the Rune vault app beside the sample reader.
export const VAULT_HREF = import.meta.env.VITE_PAGES_VAULT === 'true' ? './vault/' : undefined;

const LAST_NOTE_KEY = 'margen-web-next:last-note';

export function readLastNote(): string | null {
  try {
    return window.localStorage.getItem(LAST_NOTE_KEY);
  } catch {
    return null;
  }
}

export function writeLastNote(path: string): void {
  try {
    window.localStorage.setItem(LAST_NOTE_KEY, path);
  } catch {
    // Private modes and full quotas only lose the resume point, never a note.
  }
}
