import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { quickSwitch, search } from './indexClient';
import type { QuickRow, SearchHit } from './indexProtocol';
import { clipSnippet } from './text';
import { folderOf } from './vault';

export type SwitcherMode = 'notes' | 'text';

/**
 * Where to land inside the opened note: the first text match of a search hit, with its line and
 * the hit's other terms to tell apart blocks that share the word, or the `nth` link that points at
 * `linkTo`, for a backlink.
 */
export type OpenTarget = { text: string; context?: string; others?: string[] } | { linkTo: string; nth: number } | undefined;

// The desktop limits: 50 switcher candidates (`palette::SWITCHER_LIMIT`) and 100 search hits
// (`search::RESULT_LIMIT`). Both lists stay short enough to render in full.
const SWITCHER_LIMIT = 50;
const SEARCH_LIMIT = 100;
const SEARCH_DELAY = 120;

type Row = { path: string; title: string; snippets?: SearchHit['snippets'] };

type SettledState =
  | { status: 'ready'; rows: Row[] }
  | { status: 'invalid'; message: string }
  | { status: 'error' };

type State = SettledState | { status: 'loading' };

type Props = {
  mode: SwitcherMode;
  onMode: (mode: SwitcherMode) => void;
  /** Notes opened this session, most recent first; the empty switcher lists them first. */
  recent: string[];
  onOpen: (path: string, target: OpenTarget) => void;
  onClose: () => void;
};

function highlight(text: string, ranges: [number, number][]): ReactNode[] {
  const out: ReactNode[] = [];
  let at = 0;
  ranges.forEach(([start, end], i) => {
    if (start > at) out.push(text.slice(at, start));
    out.push(<mark key={i}>{text.slice(start, end)}</mark>);
    at = end;
  });
  if (at < text.length) out.push(text.slice(at));
  return out;
}

// Mirrors `State::quick_switch` on the desktop: recent notes first for an empty query.
function withRecent(rows: QuickRow[], recent: string[]): Row[] {
  if (!recent.length) return rows;
  const byPath = new Map(rows.map((row) => [row.path, row]));
  const first: Row[] = [];
  for (const path of recent) {
    const name = path.slice(path.lastIndexOf('/') + 1).replace(/\.md$/i, '');
    first.push(byPath.get(path) ?? { path, title: name });
  }
  const seen = new Set(recent);
  return [...first, ...rows.filter((row) => !seen.has(row.path))].slice(0, SWITCHER_LIMIT);
}

const MODES: SwitcherMode[] = ['notes', 'text'];
// A pending query shows its status only when it takes longer than this, so fast answers do not flash.
const SLOW = 300;

export default function Switcher({ mode, onMode, recent, onOpen, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const radios = useRef<(HTMLButtonElement | null)[]>([]);
  const [query, setQuery] = useState('');
  const [resolved, setResolved] = useState<{
    mode: SwitcherMode;
    query: string;
    state: SettledState;
  }>();
  const [active, setActive] = useState(0);
  const [attempt, setAttempt] = useState(0);
  const [slow, setSlow] = useState(false);
  // A mode picked with the arrow keys keeps focus on the segment; a pressed one returns to the field.
  const focusField = useRef(true);
  // The last mouse position; a list that scrolls under a resting pointer must not move the selection.
  const pointer = useRef<{ x: number; y: number } | null>(null);
  const listId = useId();

  useLayoutEffect(() => {
    const el = dialog.current;
    if (el && !el.open) el.showModal();
    input.current?.focus();
  }, []);

  useEffect(() => {
    if (focusField.current) input.current?.focus();
    focusField.current = true;
  }, [mode]);

  // On phones the on-screen keyboard covers the bottom of the layout viewport. Size the dialog to
  // the visible part so the field and the list stay reachable; without the API it fills the screen.
  useEffect(() => {
    const viewport = window.visualViewport;
    const el = dialog.current;
    if (!viewport || !el) return;
    const update = () => {
      el.style.setProperty('--vv-height', `${viewport.height}px`);
      el.style.setProperty('--vv-top', `${viewport.offsetTop}px`);
    };
    update();
    viewport.addEventListener('resize', update);
    viewport.addEventListener('scroll', update);
    return () => {
      viewport.removeEventListener('resize', update);
      viewport.removeEventListener('scroll', update);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    const complete = (state: SettledState) => {
      if (cancelled) return;
      setResolved({ mode, query, state });
      setActive(0);
    };
    const run = async () => {
      try {
        if (mode === 'notes') {
          const rows = await quickSwitch(query, SWITCHER_LIMIT + recent.length);
          const shown = query.trim() ? rows.slice(0, SWITCHER_LIMIT) : withRecent(rows, recent);
          complete({ status: 'ready', rows: shown });
        } else if (!query.trim()) {
          complete({ status: 'ready', rows: [] });
        } else {
          const result = await search(query, SEARCH_LIMIT);
          complete(result.status === 'ok' ? { status: 'ready', rows: result.hits } : result);
        }
      } catch {
        complete({ status: 'error' });
      }
    };
    // The switcher answers each keystroke; text search waits for a short pause in typing.
    const timer = window.setTimeout(run, mode === 'text' && query.trim() ? SEARCH_DELAY : 0);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [mode, query, recent, attempt]);

  // Enter must not open a hit from the previous query while the current one is pending.
  const state: State = resolved?.mode === mode && resolved.query === query ? resolved.state : { status: 'loading' };
  const loading = state.status === 'loading';
  // While the next answer is pending, the previous rows of the same mode stay in place instead of
  // collapsing the list on every keystroke.
  const stale = loading && resolved?.mode === mode && resolved.state.status === 'ready' ? resolved.state.rows : null;
  const rows = state.status === 'ready' ? state.rows : (stale ?? []);

  useEffect(() => {
    setSlow(false);
    if (!loading) return;
    const timer = window.setTimeout(() => setSlow(true), SLOW);
    return () => window.clearTimeout(timer);
  }, [loading, mode, query]);

  useLayoutEffect(() => {
    list.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' });
  }, [active, rows]);

  const open = (row: Row | undefined) => {
    if (state.status !== 'ready' || !row) return;
    const snippet = row.snippets?.[0];
    const range = snippet?.ranges[0];
    onOpen(
      row.path,
      snippet && range
        ? {
            text: snippet.text.slice(range[0], range[1]),
            context: snippet.text,
            others: snippet.ranges.slice(1).map(([start, end]) => snippet.text.slice(start, end)),
          }
        : undefined,
    );
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    switch (event.key) {
      case 'ArrowDown':
        if (rows.length) setActive((i) => Math.min(rows.length - 1, i + 1));
        break;
      case 'ArrowUp':
        setActive((i) => Math.max(0, i - 1));
        break;
      case 'Home':
      case 'End':
        if (!event.ctrlKey && !event.metaKey) return;
        if (rows.length) setActive(event.key === 'Home' ? 0 : rows.length - 1);
        break;
      case 'Enter':
        open(rows[active]);
        break;
      case 'Escape':
        // A search field clears itself on Escape; here Escape always dismisses, as on the desktop.
        onClose();
        break;
      default:
        return;
    }
    event.preventDefault();
  };

  // The segments are a radio group: one tab stop, arrow keys move and select.
  const onRadioKey = (event: KeyboardEvent<HTMLButtonElement>) => {
    const step = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[event.key];
    if (!step) return;
    event.preventDefault();
    const next = MODES[(MODES.indexOf(mode) + step + MODES.length) % MODES.length];
    focusField.current = false;
    onMode(next);
    radios.current[MODES.indexOf(next)]?.focus();
  };

  const clear = () => {
    setQuery('');
    input.current?.focus();
  };

  const optionId = (i: number) => `${listId}-${i}`;
  const trimmed = query.trim();
  const empty =
    mode === 'notes'
      ? trimmed
        ? `No notes match “${trimmed}”.`
        : 'This vault has no notes.'
      : trimmed
        ? `No text matches “${trimmed}”.`
        : 'Type to search the text of every note.';

  return (
    <dialog
      ref={dialog}
      className="switcher"
      aria-label={mode === 'notes' ? 'Quick switcher' : 'Search'}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        // A press on the backdrop, outside the panel, dismisses.
        if (event.target === dialog.current) onClose();
      }}
    >
      <div className="switcher-panel">
        <div className="switcher-head">
          <div className="segments" role="radiogroup" aria-label="Search in">
            {MODES.map((value, i) => (
              <button
                key={value}
                ref={(el) => {
                  radios.current[i] = el;
                }}
                type="button"
                role="radio"
                aria-checked={mode === value}
                tabIndex={mode === value ? 0 : -1}
                onClick={() => onMode(value)}
                onKeyDown={onRadioKey}
              >
                {value === 'notes' ? 'Notes' : 'Text'}
              </button>
            ))}
          </div>
          <button type="button" className="icon-button switcher-close" onClick={onClose} aria-label="Close">
            <svg viewBox="0 0 20 20" aria-hidden="true">
              <path d="M5.5 5.5l9 9M14.5 5.5l-9 9" />
            </svg>
          </button>
        </div>
        <div className="switcher-field">
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <circle cx="9" cy="9" r="5.5" />
            <path d="M13 13l4 4" />
          </svg>
          <input
            ref={input}
            type="search"
            role="combobox"
            aria-expanded={rows.length > 0}
            aria-controls={listId}
            aria-autocomplete="list"
            aria-activedescendant={rows.length ? optionId(active) : undefined}
            aria-label={mode === 'notes' ? 'Find a note' : 'Search note text'}
            placeholder={mode === 'notes' ? 'Find a note...' : 'Search note text...'}
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            enterKeyHint="go"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={onKeyDown}
          />
          {query && (
            <button
              type="button"
              className="icon-button field-clear"
              aria-label="Clear search"
              // Keep focus, and the on-screen keyboard, in the field.
              onPointerDown={(event) => event.preventDefault()}
              onClick={clear}
            >
              <svg viewBox="0 0 20 20" aria-hidden="true">
                <path d="M6.5 6.5l7 7M13.5 6.5l-7 7" />
              </svg>
            </button>
          )}
        </div>
        <ul
          ref={list}
          id={listId}
          role="listbox"
          aria-label={mode === 'notes' ? 'Notes' : 'Matches'}
          className="switcher-list"
          aria-busy={loading}
          data-stale={stale ? '' : undefined}
          hidden={!rows.length}
          onPointerMove={(event) => {
            if (event.pointerType !== 'mouse') return;
            const last = pointer.current;
            pointer.current = { x: event.clientX, y: event.clientY };
            // The first event only records where the pointer rests, such as when the dialog opens
            // under it; only a real move picks a row.
            if (!last || (last.x === event.clientX && last.y === event.clientY)) return;
            const option = (event.target as Element).closest<HTMLElement>('[data-index]');
            const i = Number(option?.dataset.index);
            if (option && i !== active) setActive(i);
          }}
        >
          {rows.map((row, i) => {
            const folder = folderOf(row.path);
            return (
              <li
                key={row.path}
                id={optionId(i)}
                role="option"
                aria-selected={i === active}
                aria-disabled={stale ? true : undefined}
                data-index={i}
                onClick={() => open(row)}
              >
                <span className="option-title">{row.title}</span>
                {folder && <span className="option-path">{folder.split('/').join(' / ')}</span>}
                {row.snippets?.slice(0, 2).map((snippet) => {
                  const clipped = clipSnippet(snippet.text, snippet.ranges);
                  return (
                    <span key={snippet.line} className="option-snippet">
                      {highlight(clipped.text, clipped.ranges)}
                    </span>
                  );
                })}
              </li>
            );
          })}
        </ul>
        {loading && !stale && (
          <p className="switcher-note" role="status">
            {slow ? (resolved ? 'Searching...' : 'Loading the index...') : ''}
          </p>
        )}
        {state.status === 'ready' && !rows.length && (
          <p className="switcher-note" role="status">
            {empty}
          </p>
        )}
        {state.status === 'invalid' && (
          <p className="switcher-note invalid" role="status">
            The query is not valid: {state.message}.
          </p>
        )}
        {state.status === 'error' && (
          <div className="switcher-note" role="alert">
            <span>The index could not be loaded.</span>
            <button
              type="button"
              className="button"
              onClick={() => {
                setResolved(undefined);
                setAttempt((n) => n + 1);
              }}
            >
              Try again
            </button>
          </div>
        )}
        {rows.length > 0 && (
          <p className="switcher-keys" aria-hidden="true">
            <span>
              <kbd>↑</kbd>
              <kbd>↓</kbd> navigate
            </span>
            <span>
              <kbd>↵</kbd> open
            </span>
            <span>
              <kbd>esc</kbd> dismiss
            </span>
          </p>
        )}
      </div>
    </dialog>
  );
}
