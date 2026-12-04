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
import { flushSync } from 'react-dom';
import { Backlinks } from './Backlinks';
import { Explorer, type Reveal } from './Explorer';
import { useMedia } from './media';
import { readPreferences, savePreferences, type Preferences } from './preferences';
import { Reader } from './Reader';
import Switcher, { type OpenTarget, type SwitcherMode } from './Switcher';
import { noteHref, readLastNote, readRouteNote, writeLastNote } from './route';
import { pickBlock } from './text';
import { baseName, buildTree, DEFAULT_NOTE, folderOf, hasNote, notePaths, resolveNote } from './vault';

// Matches the desktop breakpoint in styles.css.
const WIDE_QUERY = '(min-width: 960px)';
// The outline panel starts open only when there is room for it beside the files and the note.
const ROOMY_QUERY = '(min-width: 1280px)';
const VAULT_NAME = 'sample-vault';
// The desktop lists this many recent notes first in the empty switcher (`RECENT_NOTES`).
const RECENT_NOTES = 20;

const Settings = lazy(() => import('./Settings'));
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

const numbers = new Intl.NumberFormat('en');

const BLOCKS = 'p, li, td, th, h1, h2, h3, h4, h5, h6, pre, blockquote, dd';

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
  // The innermost blocks that hold the match, properties included; the hit's line decides between
  // them. Rendered words can differ from the line's Markdown, so a block never has to match it whole.
  const needle = target.text.toLowerCase();
  const holds = (el: Element) => el.textContent?.toLowerCase().includes(needle) ?? false;
  const blocks = [
    ...document.querySelectorAll<HTMLElement>('.sheet .properties > div'),
    ...[...prose.querySelectorAll<HTMLElement>(BLOCKS)].filter(
      (block) => holds(block) && ![...block.querySelectorAll(BLOCKS)].some(holds),
    ),
  ];
  const i = pickBlock(
    blocks.map((block) => block.textContent ?? ''),
    target.text,
    target.context,
    target.others,
  );
  return blocks[i] ?? null;
}

// Gives a landing element a focus target without adding a tab stop.
function focusAt(el: HTMLElement) {
  if (!el.matches('a, button, [tabindex]')) el.tabIndex = -1;
  el.focus({ preventScroll: true });
}

// Code blocks and tables are tab stops only when they scroll sideways, so the keyboard can pan them.
function syncScrollables() {
  for (const el of document.querySelectorAll<HTMLElement>('.sheet .prose :is(pre, .table-scroll)')) {
    if (el.scrollWidth > el.clientWidth + 1) el.tabIndex = 0;
    else el.removeAttribute('tabindex');
  }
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
  if (!headings.length) return <p className="panel-empty">This note has no headings.</p>;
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
  settings: 'M3 5h4m4 0h6M3 10h8m4 0h2M3 15h2m4 0h8M9 3v4M13 8v4M7 13v4',
};

/** The control that opened a panel or dialog, to return focus to it on close. */
function takeOpener(opener?: HTMLElement): HTMLElement | null {
  const focused = document.activeElement;
  return opener ?? (focused instanceof HTMLElement && focused !== document.body ? focused : null);
}

/** Focuses the stored opener after the closing render commits, without scrolling the note to it. */
function returnFocus(ref: { current: HTMLElement | null }) {
  const opener = ref.current;
  ref.current = null;
  if (opener?.isConnected) requestAnimationFrame(() => opener.focus({ preventScroll: true }));
}

export function App() {
  const tree = useMemo(() => buildTree(notePaths), []);
  const wide = useMedia(WIDE_QUERY);
  const roomy = useMedia(ROOMY_QUERY);
  const [note, setNote] = useState(initialNote);
  // The note on screen, for handlers that outlive a render (history, links, panels).
  const noteRef = useRef(note);
  // Narrow screens show one panel at a time as a sheet over the note.
  const [sheet, setSheet] = useState<Panel>(null);
  // Wide screens keep the files sidebar and the outline panel side by side with the note.
  const [sidebarOpen, setSidebarOpen] = useState(true);
  // The outline follows the room available until the reader opens or closes it.
  const [outlineChoice, setOutlineChoice] = useState<boolean | null>(null);
  const outlineOpen = outlineChoice ?? roomy;
  const [activeHeading, setActiveHeading] = useState<string | null>(null);
  const [details, setDetails] = useState<NoteDetails | null>(null);
  const stats = details?.path === note ? details : null;
  const headings = stats?.headings ?? NO_HEADINGS;
  const [reveal, setReveal] = useState<Reveal | null>(null);
  const [switcher, setSwitcher] = useState<SwitcherMode | null>(null);
  const [preferences, setPreferences] = useState(readPreferences);
  const [settings, setSettings] = useState(false);
  const [recent, setRecent] = useState<string[]>([]);
  // The trigger of the open dialog (Find or Settings). One dialog replacing another keeps the first trigger.
  const dialogOpener = useRef<HTMLElement | null>(null);
  const [nav, setNav] = useState(() => {
    const idx = historyState()?.idx ?? 0;
    return { idx, max: idx };
  });
  const sheetOpener = useRef<HTMLElement | null>(null);
  const mainRef = useRef<HTMLElement>(null);
  const revealing = useRef(false);
  // The place a jump, a deep link or Back landed on, and the scroll position it left. It stays the
  // outline's current heading until the reader scrolls away, even when the page cannot bring it
  // up to the line the outline follows.
  const jumped = useRef<{ id: string; y: number } | null>(null);
  // Re-reads the outline's current heading; a jump that cannot scroll any further fires no scroll.
  const repick = useRef<(() => void) | null>(null);
  const pin = (id: string | undefined) => {
    jumped.current = id ? { id, y: window.scrollY } : null;
    repick.current?.();
  };
  // What to do with the scroll position once the next note is rendered.
  const pendingScroll = useRef<{ restore?: number; focus: boolean; target?: OpenTarget }>({ focus: false });
  // The scroll applied when a note appeared, repeated once the sections below the note (backlinks,
  // statistics) are laid out, since a short page may have clamped it.
  const settle = useRef<{ apply: () => void; y: number } | null>(null);
  // Set when the outline sheet opens; focus waits for the current heading to be marked.
  const focusOutline = useRef(false);
  const headingCount = useRef(0);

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
      setSwitcher(null);
      if (path === noteRef.current) {
        // Back or Forward between places in the same note: no render, only the reading position.
        const target = anchorTarget(window.location.hash);
        if (state?.scroll !== undefined) window.scrollTo(0, state.scroll);
        else if (target) target.scrollIntoView();
        else window.scrollTo(0, 0);
        pin(target?.id);
        return;
      }
      pendingScroll.current = { restore: state?.scroll, focus: false };
      noteRef.current = path;
      setNote(path);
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

  useEffect(() => {
    if (!focusOutline.current || sheet !== 'outline' || !activeHeading) return;
    focusOutline.current = false;
    requestAnimationFrame(() => {
      if (document.activeElement?.closest('#outline')) return;
      document.querySelector<HTMLElement>('#outline [aria-current="location"]')?.focus({ preventScroll: true });
    });
  }, [activeHeading, sheet]);

  // Code blocks and tables can start or stop overflowing when the width changes.
  useEffect(() => {
    let frame = 0;
    const onResize = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(syncScrollables);
    };
    window.addEventListener('resize', onResize);
    return () => {
      window.removeEventListener('resize', onResize);
      cancelAnimationFrame(frame);
    };
  }, []);

  /**
   * Opens a note, a place in it, or both, as a new history entry. Opening the note already on
   * screen with no destination does nothing, so the reader keeps their place.
   */
  const navigate = useCallback((path: string, hash = '', target?: OpenTarget): boolean => {
    const sameNote = path === noteRef.current;
    if (sameNote && !hash && !target) return false;
    setSheet(null);
    saveScroll();
    const idx = (historyState()?.idx ?? 0) + 1;
    window.history.pushState({ idx } satisfies HistoryState, '', noteHref(path) + hash);
    setNav({ idx, max: idx });
    if (sameNote) {
      const anchor = anchorTarget(hash);
      const destination = anchor ?? landing(target);
      if (destination) {
        if (anchor) destination.scrollIntoView();
        else destination.scrollIntoView({ block: 'center' });
        pin(anchor?.id);
        flash(destination);
        // Focus after the commit: the reader may still be behind a closing panel or dialog.
        requestAnimationFrame(() => focusAt(destination));
      } else window.scrollTo(0, 0);
      // The new entry starts with its own position, so Forward returns here.
      saveScroll();
      return true;
    }
    pendingScroll.current = { focus: true, target };
    noteRef.current = path;
    setNote(path);
    return true;
  }, []);

  const onShown = useCallback((path: string) => {
    const { restore, focus, target: opened } = pendingScroll.current;
    pendingScroll.current = { focus: false };
    const target = anchorTarget(window.location.hash);
    const landed = landing(opened);
    let apply: (() => void) | null = null;
    if (restore !== undefined) apply = () => window.scrollTo(0, restore);
    else if (target) apply = () => target.scrollIntoView();
    else if (landed) apply = () => landed.scrollIntoView({ block: 'center' });
    else if (focus) window.scrollTo(0, 0);
    apply?.();
    pin(target?.id);
    settle.current = apply ? { apply, y: window.scrollY } : null;
    if (focus && (target ?? landed)) flash(target ?? landed);
    if (focus && landed) {
      // Continue keyboard reading at the backlink or matched paragraph.
      focusAt(landed);
    } else if (focus) {
      // Move focus into the new note so keyboard and screen reader users start reading there.
      const heading = document.querySelector<HTMLElement>('.sheet h1');
      if (heading) focusAt(heading);
    }
    syncScrollables();
    // The outline and the counts come from the note already in the DOM, read once per note.
    const prose = document.querySelector<HTMLElement>('.sheet .prose:not(.placeholder)');
    if (!prose) {
      setDetails(null);
      return;
    }
    const empty = prose.classList.contains('empty-note');
    // Headings only screen readers see, such as the footnotes label, and the H1 that already
    // serves as the note's title stay out of the outline, so every note's outline starts alike.
    const headings = empty
      ? []
      : [...prose.querySelectorAll<HTMLElement>(':is(h1, h2, h3, h4, h5, h6)[id]:not(.sr-only)')]
          .filter((el) => !(el.tagName === 'H1' && el === prose.firstElementChild && prose.classList.contains('has-title')))
          .map((el) => ({ id: el.id, text: el.textContent ?? '', level: Number(el.tagName[1]) }));
    const text = empty ? '' : (prose.textContent ?? '');
    const words = text.match(/[\p{L}\p{N}][\p{L}\p{N}'’_-]*/gu)?.length ?? 0;
    const properties = document.querySelectorAll('.sheet .properties > div').length;
    setDetails({ path, headings, words, characters: text.replace(/\s+/g, ' ').trim().length, properties });
  }, []);

  useEffect(() => {
    const pending = settle.current;
    settle.current = null;
    if (!stats || !pending) return;
    // Only when the reader has not scrolled since.
    const frame = requestAnimationFrame(() => {
      if (Math.abs(window.scrollY - pending.y) >= 2) return;
      pending.apply();
      if (jumped.current) jumped.current.y = window.scrollY;
    });
    return () => cancelAnimationFrame(frame);
  }, [stats]);

  headingCount.current = headings.length;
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
    let frame = 0;
    const pick = () => {
      frame = 0;
      const limit = window.innerHeight * 0.3;
      let index = 0;
      elements.forEach((el, i) => {
        if (el.getBoundingClientRect().top <= limit) index = i;
      });
      // The heading a jump landed on stays current until the reader scrolls; near the end of a
      // note the page may stop before it reaches the line, or carry later headings past it.
      const inView = (el: HTMLElement) => {
        const top = el.getBoundingClientRect().top;
        return top >= 0 && top < window.innerHeight;
      };
      const spot = jumped.current;
      const pinned = spot && Math.abs(window.scrollY - spot.y) < 2 ? elements.findIndex((el) => el.id === spot.id) : -1;
      if (pinned >= 0 && inView(elements[pinned])) index = pinned;
      else {
        jumped.current = null;
        const atBottom = window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 2;
        if (atBottom) {
          for (let i = elements.length - 1; i > index; i -= 1) {
            if (inView(elements[i])) {
              index = i;
              break;
            }
          }
        }
      }
      setActiveHeading(elements[index]?.id ?? null);
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(pick);
    };
    window.addEventListener('scroll', schedule, { passive: true });
    window.addEventListener('resize', schedule);
    repick.current = schedule;
    pick();
    return () => {
      repick.current = null;
      window.removeEventListener('scroll', schedule);
      window.removeEventListener('resize', schedule);
      cancelAnimationFrame(frame);
    };
  }, [headings, outlineVisible]);

  // Follow note links and same-note anchors inside the reader without reloading the page, so
  // each jump is a history entry that Back and Forward return to with its reading position.
  const onReaderClick = (event: MouseEvent<HTMLElement>) => {
    if (event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const link = (event.target as Element).closest<HTMLAnchorElement>('a[href]');
    if (!link || link.target) return;
    const raw = link.getAttribute('href') ?? '';
    if (raw.startsWith('#')) {
      event.preventDefault();
      if (raw.length > 1) navigate(noteRef.current, raw);
      return;
    }
    if (!link.classList.contains('internal')) return;
    const url = new URL(link.href);
    const path = url.searchParams.get('n');
    if (!path) return;
    const resolved = hasNote(path) ? path : resolveNote(path);
    if (!resolved) return;
    event.preventDefault();
    navigate(resolved, url.hash);
  };

  const closeSheet = useCallback(() => {
    setSheet(null);
    // The opener sits in the inert note area until this render commits.
    returnFocus(sheetOpener);
  }, []);

  // `opener` is the control that asked for the panel. Safari does not focus a pressed button, so
  // it is passed in rather than read from the focused element.
  const openSheet = (panel: Exclude<Panel, null>, opener?: HTMLElement) => {
    if (sheet === panel) {
      closeSheet();
      return;
    }
    if (!sheet) sheetOpener.current = takeOpener(opener);
    setSheet(panel);
  };

  const openSwitcher = useCallback((mode: SwitcherMode, opener?: HTMLElement) => {
    if (!dialogOpener.current) dialogOpener.current = takeOpener(opener);
    // Keep the field focus inside the gesture that opens the on-screen keyboard.
    flushSync(() => {
      setSwitcher(mode);
      setSettings(false);
      setSheet(null);
    });
  }, []);

  const closeSwitcher = useCallback((restoreFocus = true) => {
    setSwitcher(null);
    if (restoreFocus) returnFocus(dialogOpener);
    else dialogOpener.current = null;
  }, []);

  const openSettings = (opener: HTMLElement) => {
    if (!dialogOpener.current) dialogOpener.current = takeOpener(opener);
    setSettings(true);
    setSheet(null);
  };

  const closeSettings = useCallback(() => {
    setSettings(false);
    returnFocus(dialogOpener);
  }, []);

  // One write path for every control in the dialog. The patch merges into the latest state, so two
  // changes in the same tick cannot drop each other; the stored copy is applied at once, so the
  // change is visible behind the dialog and survives a reload.
  const changePreferences = (patch: Partial<Preferences>) => {
    setPreferences((current) => {
      const next = { ...current, ...patch };
      savePreferences(next);
      return next;
    });
  };

  // The desktop hotkeys: Mod+O for the quick switcher, Mod+Shift+F to search all files.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (settings) return;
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
  }, [openSwitcher, settings]);

  const openFromSwitcher = useCallback(
    (path: string, target: OpenTarget) => {
      if (path === noteRef.current && !target) {
        // The note is already open: close the dialog and keep the reading position.
        closeSwitcher(true);
        return;
      }
      // Focus moves into the opened note, not back to the trigger.
      closeSwitcher(false);
      navigate(path, '', target);
    },
    [closeSwitcher, navigate],
  );

  const openFromFiles = useCallback(
    (path: string) => {
      if (!navigate(path)) closeSheet();
    },
    [navigate, closeSheet],
  );

  // A breadcrumb folder opens the files panel at that folder.
  const showFolder = (path: string, opener: HTMLElement) => {
    revealing.current = true;
    setReveal({ path, nonce: Date.now() });
    if (wide) setSidebarOpen(true);
    else openSheet('files', opener);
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
    focusOutline.current = sheet === 'outline' && headingCount.current > 0;
    const revealed = revealing.current;
    revealing.current = false;
    // Start keyboard focus inside the sheet, on the open note or the heading being read; an empty
    // outline focuses the sheet itself, so focus never falls back to the page.
    const frame = requestAnimationFrame(() => {
      // A breadcrumb reveal places focus on its folder inside the explorer.
      if (revealed || document.activeElement?.closest(`#${sheet}`)) return;
      if (sheet === 'outline' && focusOutline.current) return;
      const candidates =
        sheet === 'files' ? ['#files [role="treeitem"][tabindex="0"]'] : ['#outline [aria-current="location"]', '#outline a'];
      const target =
        candidates.map((selector) => document.querySelector<HTMLElement>(selector)).find(Boolean) ??
        document.getElementById(sheet);
      target?.focus({ preventScroll: true });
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

  // The tab already names the note, so the breadcrumb only gives its folders.
  const crumbs = segments.length > 0 && (
    <nav className="crumbs" aria-label="Note location">
      <ol>
        {segments.map((name, i) => {
          const path = segments.slice(0, i + 1).join('/');
          return (
            <li key={path}>
              <button
                type="button"
                className="crumb"
                title={i < segments.length - 1 ? path : undefined}
                onClick={(event) => showFolder(path, event.currentTarget)}
              >
                {name}
              </button>
            </li>
          );
        })}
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
      <a
        className="skip"
        href="#note"
        inert={covered}
        onClick={(event) => {
          // Move focus without a fragment entry in the history or a jump away from the reading position.
          event.preventDefault();
          mainRef.current?.focus({ preventScroll: true });
        }}
      >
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
            onClick={() => setOutlineChoice(!outlineOpen)}
            title="Outline"
          >
            <Icon d={ICONS.outline} />
            <span className="sr-only">Outline</span>
          </button>
          <button
            type="button"
            className="icon-button rail-end"
            aria-haspopup="dialog"
            aria-expanded={settings}
            aria-controls="reader-settings"
            onClick={(event) => openSettings(event.currentTarget)}
            aria-label="Settings"
            title="Settings"
          >
            <Icon d={ICONS.settings} />
            <span className="sr-only">Settings</span>
          </button>
        </nav>
      )}

      <aside
        id="files"
        className="panel files"
        aria-label="Files"
        tabIndex={-1}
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
        <Explorer tree={tree} current={note} onOpen={openFromFiles} reveal={reveal} rowHeight={wide ? 30 : 44} />
        <div className={import.meta.env.VITE_GITHUB_VAULT === '1' ? 'panel-foot has-github' : 'panel-foot'}>
          <Icon d={ICONS.vault} />
          <span className="vault-name">{VAULT_NAME}</span>
          {import.meta.env.VITE_GITHUB_VAULT === '1' && (
            <a className="panel-foot-link" href="./?vault=github">Connect with GitHub</a>
          )}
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
              {crumbs || <span />}
              <div className="context-end">
                <button
                  type="button"
                  className="find-button"
                  onClick={(event) => openSwitcher('notes', event.currentTarget)}
                  aria-keyshortcuts={isMac ? 'Meta+O' : 'Control+O'}
                >
                  <Icon d={ICONS.search} />
                  <span>Find</span>
                  <kbd aria-hidden="true">{isMac ? '⌘O' : 'Ctrl+O'}</kbd>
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
              onClick={(event) => openSheet('files', event.currentTarget)}
              title={note}
            >
              <span className="sr-only">Show in files: </span>
              {folder && <span className="where-folder">{segments.join(' / ')}</span>}
              <span className="where-title">{title}</span>
            </button>
            <button
              type="button"
              className="icon-button"
              aria-haspopup="dialog"
              aria-expanded={settings}
              aria-controls="reader-settings"
              onClick={(event) => openSettings(event.currentTarget)}
              aria-label="Settings"
              title="Settings"
            >
              <Icon d={ICONS.settings} />
            </button>
          </header>
        )}
        <main id="note" className="reader" ref={mainRef} tabIndex={-1} onClick={onReaderClick}>
          <Reader path={note} onShown={onShown} />
          {stats && preferences.showBacklinks && (
            <Backlinks key={note} path={note} onOpen={(source, target) => navigate(source, '', target)} />
          )}
        </main>
        {stats && preferences.showStatistics && (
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
        tabIndex={-1}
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
        <Switcher mode={switcher} onMode={setSwitcher} recent={recent} onOpen={openFromSwitcher} onClose={closeSwitcher} />
      )}

      {settings && (
        <Suspense fallback={null}>
          <Settings preferences={preferences} onChange={changePreferences} onClose={closeSettings} />
        </Suspense>
      )}

      {!wide && (
        <>
          <div className="scrim" data-open={sheet ? '' : undefined} onClick={closeSheet} aria-hidden="true" />
          <nav className="dock" aria-label="Panels" inert={switcher || settings ? true : undefined}>
            <button
              type="button"
              aria-expanded={sheet === 'files'}
              aria-controls="files"
              onClick={(event) => openSheet('files', event.currentTarget)}
            >
              <Icon d={ICONS.files} />
              <span className="dock-label">Files</span>
            </button>
            <button
              type="button"
              aria-expanded={sheet === 'outline'}
              aria-controls="outline"
              onClick={(event) => openSheet('outline', event.currentTarget)}
            >
              <Icon d={ICONS.outline} />
              <span className="dock-label">Outline</span>
              {headings.length > 0 && (
                <span className="dock-count">
                  <span className="sr-only">, </span>
                  {headings.length}
                  <span className="sr-only">{headings.length === 1 ? ' heading' : ' headings'}</span>
                </span>
              )}
            </button>
            <button
              type="button"
              aria-haspopup="dialog"
              aria-expanded={switcher !== null}
              onClick={(event) => openSwitcher('notes', event.currentTarget)}
            >
              <Icon d={ICONS.search} />
              <span className="dock-label">Find</span>
            </button>
          </nav>
        </>
      )}
    </div>
  );
}
