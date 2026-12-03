import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent,
} from 'react';
import { Backlinks } from './Backlinks';
import { Explorer, type Reveal } from './Explorer';
import { warmIndex } from './indexClient';
import { Reader } from './Reader';
import type { OpenTarget, SwitcherMode } from './Switcher';
import { noteHref, readLastNote, readRouteNote, VAULT_HREF, writeLastNote } from './route';
import { baseName, buildTree, DEFAULT_NOTE, folderOf, hasNote, notePaths, resolveNote } from './vault';

// Matches the desktop breakpoint in styles.css.
const WIDE_QUERY = '(min-width: 960px)';
// The outline panel starts open only when there is room for it beside the files and the note.
const ROOMY_QUERY = '(min-width: 1280px)';
const VAULT_NAME = 'sample-vault';
// The desktop lists this many recent notes first in the empty switcher (`RECENT_NOTES`).
const RECENT_NOTES = 20;

// The switcher and search dialog, with the index client behind it, load on first use.
const Switcher = lazy(() => import('./Switcher'));
const isMac = /Mac|iPhone|iPad/.test(navigator.platform);

type HistoryState = { scroll?: number; idx?: number } | null;
type Panel = 'files' | 'outline' | null;
type Heading = { id: string; text: string; level: number };
type NoteDetails = { path: string; headings: Heading[]; words: number; characters: number; properties: number };
const NO_HEADINGS: Heading[] = [];

function initialNote(): string {
  const routed = readRouteNote();
  if (routed && hasNote(routed)) return routed;
  const last = readLastNote();
  if (!routed && last && hasNote(last)) return last;
  return hasNote(DEFAULT_NOTE) ? DEFAULT_NOTE : notePaths[0];
}

function anchorTarget(hash: string): HTMLElement | null {
  if (!hash || hash === '#') return null;
  let id = hash.slice(1);
  try {
    id = decodeURIComponent(id);
  } catch {
    // Use the fragment as written.
  }
  return document.getElementById(id);
}

function historyState(): HistoryState {
  return (window.history.state as HistoryState) ?? null;
}

// Stores the reading position in the current history entry. Called when the reader stops
// scrolling and before leaving the entry, never once per frame.
function saveScroll() {
  window.history.replaceState({ ...historyState(), scroll: window.scrollY } satisfies HistoryState, '');
}

function useMedia(query: string): boolean {
  const [matches, setMatches] = useState(() => window.matchMedia(query).matches);
  useEffect(() => {
    const media = window.matchMedia(query);
    const onChange = () => setMatches(media.matches);
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, [query]);
  return matches;
}

const numbers = new Intl.NumberFormat('en');

// The element an opened backlink or search hit points at inside the rendered note.
function landing(target: OpenTarget): HTMLElement | null {
  const prose = document.querySelector<HTMLElement>('.sheet .prose');
  if (!prose || !target) return null;
  if ('linkTo' in target) {
    const href = noteHref(target.linkTo);
    const links = [...prose.querySelectorAll<HTMLAnchorElement>('a.internal')].filter((link) =>
      link.getAttribute('href')?.split('#')[0] === href,
    );
    return links[target.nth] ?? links[0] ?? null;
  }
  // The first block whose text holds the match; its words can differ from the line's Markdown.
  const needle = target.text.toLowerCase();
  const blocks = prose.querySelectorAll<HTMLElement>('p, li, td, th, h1, h2, h3, h4, h5, h6, pre, blockquote, dd');
  for (const block of blocks) {
    if (block.textContent?.toLowerCase().includes(needle)) {
      const inner = [...block.querySelectorAll<HTMLElement>('p, li')].find((el) => el.textContent?.toLowerCase().includes(needle));
      return inner ?? block;
    }
  }
  return null;
}

function plural(count: number, one: string, many: string): string {
  return `${numbers.format(count)} ${count === 1 ? one : many}`;
}

// Marks a heading reached by a jump, or a link or match opened from backlinks or search, so the
// eye finds it; the attribute clears itself.
function flash(target: HTMLElement | null) {
  if (!target) return;
  target.removeAttribute('data-flash');
  void target.offsetWidth;
  target.setAttribute('data-flash', '');
  target.addEventListener('animationend', () => target.removeAttribute('data-flash'), { once: true });
}

type OutlineProps = { headings: Heading[]; active: string | null; onJump: (id: string) => void };

function Outline({ headings, active, onJump }: OutlineProps) {
  if (!headings.length) return <p className="panel-empty">No headings in this note.</p>;
  // Indent relative to the shallowest heading, so a note without an H1 does not start indented.
  const top = Math.min(...headings.map((heading) => heading.level));
  return (
    <ol className="outline-list">
      {headings.map((heading) => (
        <li key={heading.id} style={{ '--depth': heading.level - top } as CSSProperties}>
          <a
            href={`#${encodeURIComponent(heading.id)}`}
            aria-current={heading.id === active ? 'location' : undefined}
            onClick={(event) => {
              if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
              event.preventDefault();
              onJump(heading.id);
            }}
          >
            {heading.text}
          </a>
        </li>
      ))}
    </ol>
  );
}

function Icon({ d }: { d: string }) {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true">
      <path d={d} />
    </svg>
  );
}

const ICONS = {
  back: 'M12 4.5L6.5 10l5.5 5.5',
  forward: 'M8 4.5l5.5 5.5L8 15.5',
  files: 'M2.5 5.5a1.5 1.5 0 0 1 1.5-1.5h3.6l1.8 2h6.6a1.5 1.5 0 0 1 1.5 1.5v7a1.5 1.5 0 0 1-1.5 1.5H4a1.5 1.5 0 0 1-1.5-1.5z',
  outline: 'M3 5h1.5M7 5h10M5 10h1.5M9 10h8M5 15h1.5M9 15h8',
  close: 'M5.5 5.5l9 9M14.5 5.5l-9 9',
  search: 'M9 3.5a5.5 5.5 0 1 1 0 11 5.5 5.5 0 0 1 0-11zM13 13l4 4',
  expand: 'M6.5 8.5L10 12l3.5-3.5',
  note: 'M5 2.5h6.5L15 6v11.5H5zM11.5 2.5V6H15',
  vault: 'M3 6.5L10 3l7 3.5v7L10 17l-7-3.5zM3 6.5l7 3.5 7-3.5M10 10v7',
};

export function App() {
  const tree = useMemo(() => buildTree(notePaths), []);
  const wide = useMedia(WIDE_QUERY);
  const [note, setNote] = useState(initialNote);
  // Narrow screens show one panel at a time as a sheet over the note.
  const [sheet, setSheet] = useState<Panel>(null);
  // Wide screens keep the files sidebar and the outline panel side by side with the note.
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [outlineOpen, setOutlineOpen] = useState(() => window.matchMedia(ROOMY_QUERY).matches);
  const [activeHeading, setActiveHeading] = useState<string | null>(null);
  const [details, setDetails] = useState<NoteDetails | null>(null);
  const stats = details?.path === note ? details : null;
  const headings = stats?.headings ?? NO_HEADINGS;
  const [reveal, setReveal] = useState<Reveal | null>(null);
  const [switcher, setSwitcher] = useState<SwitcherMode | null>(null);
  const [recent, setRecent] = useState<string[]>([]);
  const switcherOpener = useRef<HTMLElement | null>(null);
  const [nav, setNav] = useState(() => {
    const idx = historyState()?.idx ?? 0;
    return { idx, max: idx };
  });
  const sheetOpener = useRef<HTMLElement | null>(null);
  const revealing = useRef(false);
  // What to do with the scroll position once the next note is rendered.
  const pendingScroll = useRef<{ restore?: number; focus: boolean; target?: OpenTarget }>({ focus: false });

  // Normalize the address to the note being shown, so a reload or a shared link reopens it, and
  // number the entry so the back and forward buttons know where they are.
  useEffect(() => {
    const url = readRouteNote() !== note ? noteHref(note) + window.location.hash : undefined;
    window.history.replaceState({ ...historyState(), idx: nav.idx } satisfies HistoryState, '', url);
    // Only on startup; later changes go through `navigate` and `popstate`.
  }, []);

  useEffect(() => {
    window.history.scrollRestoration = 'manual';
    const onPopState = (event: PopStateEvent) => {
      const state = event.state as HistoryState;
      const routed = readRouteNote();
      const path = routed && hasNote(routed) ? routed : DEFAULT_NOTE;
      setNav((prev) => ({ idx: state?.idx ?? 0, max: Math.max(prev.max, state?.idx ?? 0) }));
      setSheet(null);
      pendingScroll.current = { restore: state?.scroll, focus: false };
      setNote((prev) => {
        if (prev === path) {
          const target = anchorTarget(window.location.hash);
          if (state?.scroll !== undefined) window.scrollTo(0, state.scroll);
          else if (target) target.scrollIntoView();
          else window.scrollTo(0, 0);
          pendingScroll.current = { focus: false };
        }
        return path;
      });
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  // Remember where the reader stopped so Back returns to the same paragraph.
  useEffect(() => {
    const supportsScrollEnd = 'onscrollend' in window;
    let timer = 0;
    const onScroll = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(saveScroll, 200);
    };
    if (supportsScrollEnd) window.addEventListener('scrollend', saveScroll);
    else window.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('pagehide', saveScroll);
    return () => {
      window.removeEventListener('scrollend', saveScroll);
      window.removeEventListener('scroll', onScroll);
      window.removeEventListener('pagehide', saveScroll);
      window.clearTimeout(timer);
    };
  }, []);

  useEffect(() => {
    writeLastNote(note);
    setRecent((prev) => [note, ...prev.filter((path) => path !== note)].slice(0, RECENT_NOTES));
  }, [note]);

  const navigate = useCallback((path: string, hash = '', target?: OpenTarget) => {
    setSheet(null);
    saveScroll();
    const sameNote = path === readRouteNote();
    const idx = (historyState()?.idx ?? 0) + 1;
    window.history.pushState({ idx } satisfies HistoryState, '', noteHref(path) + hash);
    setNav({ idx, max: idx });
    if (sameNote) {
      const anchor = anchorTarget(hash);
      const destination = anchor ?? landing(target);
      if (destination) {
        if (anchor) destination.scrollIntoView();
        else destination.scrollIntoView({ block: 'center' });
        flash(destination);
        // Focus after the commit: the reader may still be behind a closing panel or dialog.
        if (!destination.matches('a, [tabindex]')) destination.tabIndex = -1;
        requestAnimationFrame(() => destination.focus({ preventScroll: true }));
      } else window.scrollTo(0, 0);
      return;
    }
    pendingScroll.current = { focus: true, target };
    setNote(path);
  }, []);

  const onShown = useCallback((path: string) => {
    const { restore, focus, target: opened } = pendingScroll.current;
    pendingScroll.current = { focus: false };
    const target = anchorTarget(window.location.hash);
    const landed = landing(opened);
    if (restore !== undefined) window.scrollTo(0, restore);
    else if (target) {
      target.scrollIntoView();
      if (focus) flash(target);
    } else if (landed) {
      landed.scrollIntoView({ block: 'center' });
      flash(landed);
    } else if (focus) window.scrollTo(0, 0);
    if (focus && landed) {
      // Continue keyboard reading at the backlink or matched paragraph.
      if (!landed.matches('a, [tabindex]')) landed.tabIndex = -1;
      landed.focus({ preventScroll: true });
    } else if (focus) {
      // Move focus into the new note so keyboard and screen reader users start reading there.
      const heading = document.querySelector<HTMLElement>('.sheet h1');
      if (heading) {
        heading.tabIndex = -1;
        heading.focus({ preventScroll: true });
      }
    }
    // The outline and the counts come from the note already in the DOM, read once per note.
    const prose = document.querySelector<HTMLElement>('.sheet .prose:not(.placeholder)');
    if (!prose) {
      setDetails(null);
      return;
    }
    const headings = [...prose.querySelectorAll<HTMLElement>('h1[id], h2[id], h3[id], h4[id], h5[id], h6[id]')].map((el) => ({
      id: el.id, text: el.textContent ?? '', level: Number(el.tagName[1]),
    }));
    const text = prose.textContent ?? '';
    const words = text.match(/[\p{L}\p{N}][\p{L}\p{N}'’_-]*/gu)?.length ?? 0;
    const properties = document.querySelectorAll('.sheet .properties > div').length;
    setDetails({ path, headings, words, characters: text.replace(/\s+/g, ' ').trim().length, properties });
  }, []);

  const outlineVisible = wide ? outlineOpen : sheet === 'outline';
  // Only track the current heading while the outline is visible.
  useEffect(() => {
    if (!outlineVisible || !headings.length) {
      setActiveHeading(null);
      return;
    }
    const elements = headings
      .map((heading) => document.getElementById(heading.id))
      .filter((el): el is HTMLElement => el !== null);
    const pick = () => {
      const limit = window.innerHeight * 0.3;
      let current: string | null = elements[0]?.id ?? null;
      for (const el of elements) {
        if (el.getBoundingClientRect().top <= limit) current = el.id;
        else break;
      }
      setActiveHeading(current);
    };
    const observer = new IntersectionObserver(pick, { rootMargin: '0px 0px -70% 0px' });
    for (const el of elements) observer.observe(el);
    pick();
    return () => observer.disconnect();
  }, [headings, outlineVisible]);

  // Follow note links inside the reader without reloading the page.
  const onReaderClick = (event: MouseEvent<HTMLElement>) => {
    if (event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = (event.target as Element).closest<HTMLAnchorElement>('a.internal');
    if (!link) return;
    const url = new URL(link.href);
    const path = url.searchParams.get('n');
    if (!path) return;
    const resolved = hasNote(path) ? path : resolveNote(path);
    if (!resolved) return;
    event.preventDefault();
    navigate(resolved, url.hash);
  };

  const openSheet = (panel: Exclude<Panel, null>) => {
    if (sheet === panel) {
      closeSheet();
      return;
    }
    if (!sheet) sheetOpener.current = document.activeElement as HTMLElement | null;
    setSheet(panel);
  };

  const closeSheet = useCallback(() => {
    setSheet(null);
    // The opener sits in the inert note area until this render commits, so focus it afterwards.
    const opener = sheetOpener.current;
    sheetOpener.current = null;
    if (opener) requestAnimationFrame(() => opener.focus());
  }, []);

  const openSwitcher = useCallback((mode: SwitcherMode) => {
    setSwitcher((current) => {
      if (!current) switcherOpener.current = document.activeElement as HTMLElement | null;
      return mode;
    });
    setSheet(null);
  }, []);

  const closeSwitcher = useCallback((restoreFocus = true) => {
    setSwitcher(null);
    const opener = switcherOpener.current;
    switcherOpener.current = null;
    if (restoreFocus && opener?.isConnected) requestAnimationFrame(() => opener.focus());
  }, []);

  // The desktop hotkeys: Mod+O for the quick switcher, Mod+Shift+F to search all files.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const mod = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      if (!mod || event.altKey) return;
      const key = event.key.toLowerCase();
      if (key === 'o' && !event.shiftKey) openSwitcher('notes');
      else if (key === 'f' && event.shiftKey) openSwitcher('text');
      else return;
      event.preventDefault();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [openSwitcher]);

  const openFromSwitcher = useCallback(
    (path: string, target: OpenTarget) => {
      // Focus moves into the opened note, not back to the trigger.
      closeSwitcher(false);
      navigate(path, '', target);
    },
    [closeSwitcher, navigate],
  );

  // A breadcrumb folder opens the files panel at that folder.
  const showFolder = (path: string) => {
    revealing.current = true;
    setReveal({ path, nonce: Date.now() });
    if (wide) setSidebarOpen(true);
    else openSheet('files');
  };

  useEffect(() => {
    if (wide) setSheet(null);
  }, [wide]);

  useEffect(() => {
    if (!sheet) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') closeSheet();
    };
    window.addEventListener('keydown', onKey);
    const revealed = revealing.current;
    revealing.current = false;
    // Start keyboard focus inside the sheet, on the open note or the heading being read.
    const frame = requestAnimationFrame(() => {
      // A breadcrumb reveal places focus on its folder inside the explorer.
      if (revealed || document.activeElement?.closest(`#${sheet}`)) return;
      const selector =
        sheet === 'files' ? '#files [role="treeitem"][tabindex="0"]' : '#outline [aria-current="location"], #outline a';
      document.querySelector<HTMLElement>(selector)?.focus();
    });
    return () => {
      window.removeEventListener('keydown', onKey);
      cancelAnimationFrame(frame);
    };
  }, [sheet, closeSheet]);

  const folder = folderOf(note);
  const segments = folder ? folder.split('/') : [];
  const title = baseName(note);
  const covered = !wide && sheet !== null ? true : undefined;

  const crumbs = (
    <nav className="crumbs" aria-label="Note location">
      <ol>
        {segments.map((name, i) => {
          const path = segments.slice(0, i + 1).join('/');
          return (
            <li key={path}>
              <button type="button" className="crumb" onClick={() => showFolder(path)}>
                {name}
              </button>
            </li>
          );
        })}
        <li>
          <span className="crumb current" aria-current="page">
            {title}
          </span>
        </li>
      </ol>
    </nav>
  );

  const historyButtons = (
    <div className="history">
      <button
        type="button"
        className="icon-button"
        disabled={nav.idx <= 0}
        onClick={() => window.history.back()}
        aria-label="Back"
        title="Back"
      >
        <Icon d={ICONS.back} />
      </button>
      <button
        type="button"
        className="icon-button"
        disabled={nav.idx >= nav.max}
        onClick={() => window.history.forward()}
        aria-label="Forward"
        title="Forward"
      >
        <Icon d={ICONS.forward} />
      </button>
    </div>
  );

  const vaultLink = VAULT_HREF && <a className="button vault-link" href={VAULT_HREF}>My vault</a>;

  const appClass = [
    'app',
    wide ? 'wide' : 'narrow',
    wide && sidebarOpen ? 'with-sidebar' : '',
    wide && outlineOpen ? 'with-outline' : '',
    !wide && sheet ? `sheet-${sheet}` : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <div className={appClass}>
      <a className="skip" href="#note">
        Skip to note
      </a>

      {wide && (
        <nav className="rail" aria-label="Panels">
          <button
            type="button"
            className="icon-button"
            aria-pressed={sidebarOpen}
            aria-controls="files"
            onClick={() => setSidebarOpen((open) => !open)}
            title="Files"
          >
            <Icon d={ICONS.files} />
            <span className="sr-only">Files</span>
          </button>
          <button
            type="button"
            className="icon-button"
            aria-pressed={outlineOpen}
            aria-controls="outline"
            onClick={() => setOutlineOpen((open) => !open)}
            title="Outline"
          >
            <Icon d={ICONS.outline} />
            <span className="sr-only">Outline</span>
          </button>
        </nav>
      )}

      <aside
        id="files"
        className="panel files"
        aria-label="Files"
        hidden={wide ? !sidebarOpen : undefined}
        data-open={!wide && sheet === 'files' ? '' : undefined}
        inert={!wide && sheet !== 'files' ? true : undefined}
      >
        <div className="panel-head">
          <h2>Files</h2>
          <span className="panel-count">{numbers.format(notePaths.length)} notes</span>
          {!wide && (
            <button type="button" className="icon-button" onClick={closeSheet} aria-label="Close files">
              <Icon d={ICONS.close} />
            </button>
          )}
        </div>
        <Explorer tree={tree} current={note} onOpen={navigate} reveal={reveal} rowHeight={wide ? 28 : 44} />
        <div className="panel-foot">
          <Icon d={ICONS.vault} />
          <span className="vault-name">{VAULT_NAME}</span>
        </div>
      </aside>

      <div className="main" inert={covered}>
        {wide ? (
          <header className="chrome">
            <div className="tabstrip">
              <div className="tab" title={note}>
                <Icon d={ICONS.note} />
                <span>{title}</span>
              </div>
            </div>
            <div className="context">
              {historyButtons}
              {crumbs}
              <div className="context-end">
                {vaultLink}
                <button
                  type="button"
                  className="icon-button"
                  onClick={() => openSwitcher('notes')}
                  onPointerEnter={warmIndex}
                  aria-label="Find a note"
                  aria-keyshortcuts={isMac ? 'Meta+O' : 'Control+O'}
                  title={`Find a note (${isMac ? '⌘O' : 'Ctrl+O'})`}
                >
                  <Icon d={ICONS.search} />
                </button>
              </div>
            </div>
          </header>
        ) : (
          <header className="topbar">
            {historyButtons}
            <button
              type="button"
              className="where"
              aria-controls="files"
              aria-expanded={sheet === 'files'}
              onClick={() => openSheet('files')}
              title={note}
            >
              <span className="sr-only">Show in files: </span>
              {folder && <span className="where-folder">{segments.join(' / ')}</span>}
              <span className="where-title">{title}</span>
              <Icon d={ICONS.expand} />
            </button>
            {vaultLink}
          </header>
        )}
        <main id="note" className="reader" onClick={onReaderClick}>
          <Reader path={note} onShown={onShown} />
          {stats && <Backlinks key={note} path={note} onOpen={(source, target) => navigate(source, '', target)} />}
        </main>
        {stats && (
          <footer className={wide ? 'status note-meta' : 'note-meta'} aria-label="Note statistics">
            <div>
              <span>{plural(stats.properties, 'property', 'properties')}</span>
              <span>{plural(stats.words, 'word', 'words')}</span>
              <span>{plural(stats.characters, 'character', 'characters')}</span>
            </div>
          </footer>
        )}
      </div>

      <aside
        id="outline"
        className="panel outline"
        aria-label="Outline"
        hidden={wide ? !outlineOpen : undefined}
        data-open={!wide && sheet === 'outline' ? '' : undefined}
        inert={!wide && sheet !== 'outline' ? true : undefined}
      >
        <div className="panel-head">
          <h2>Outline</h2>
          {!wide && (
            <button type="button" className="icon-button" onClick={closeSheet} aria-label="Close outline">
              <Icon d={ICONS.close} />
            </button>
          )}
        </div>
        <Outline headings={headings} active={activeHeading} onJump={(id) => navigate(note, `#${encodeURIComponent(id)}`)} />
      </aside>

      {switcher && (
        <Suspense fallback={null}>
          <Switcher mode={switcher} onMode={setSwitcher} recent={recent} onOpen={openFromSwitcher} onClose={closeSwitcher} />
        </Suspense>
      )}

      {!wide && (
        <>
          <div className="scrim" data-open={sheet ? '' : undefined} onClick={closeSheet} aria-hidden="true" />
          <nav className="dock" aria-label="Panels" inert={switcher ? true : undefined}>
            <button
              type="button"
              aria-expanded={sheet === 'files'}
              aria-controls="files"
              onClick={() => openSheet('files')}
            >
              <Icon d={ICONS.files} />
              <span>Files</span>
            </button>
            <button
              type="button"
              aria-expanded={sheet === 'outline'}
              aria-controls="outline"
              onClick={() => openSheet('outline')}
            >
              <Icon d={ICONS.outline} />
              <span>Outline</span>
              {headings.length > 0 && <span className="dock-count">{headings.length}</span>}
            </button>
            <button
              type="button"
              aria-haspopup="dialog"
              aria-expanded={switcher !== null}
              onClick={() => openSwitcher('notes')}
              onPointerDown={warmIndex}
            >
              <Icon d={ICONS.search} />
              <span>Find</span>
            </button>
          </nav>
        </>
      )}
    </div>
  );
}
