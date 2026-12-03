import { useEffect, useRef, useState, type MouseEvent } from 'react';
import { backlinks } from './indexClient';
import type { BacklinkRow } from './indexProtocol';
import { noteHref } from './route';
import type { OpenTarget } from './Switcher';
import { baseName, folderOf } from './vault';

// How long the section stays visible before the index starts.
const DWELL = 600;

type Group = { source: string; rows: BacklinkRow[] };

type State =
  | { status: 'waiting' }
  | { status: 'loading' }
  | { status: 'ready'; total: number; groups: Group[] }
  | { status: 'error' };

type Props = {
  path: string;
  /** Opens the note that holds a link, at that link. */
  onOpen: (source: string, target: OpenTarget) => void;
};

// Groups by source note in the index's order, as the desktop panel does (`rightpanel.rs`).
function group(rows: BacklinkRow[]): Group[] {
  const groups: Group[] = [];
  const at = new Map<string, Group>();
  for (const row of rows) {
    let entry = at.get(row.source);
    if (!entry) {
      entry = { source: row.source, rows: [] };
      at.set(row.source, entry);
      groups.push(entry);
    }
    entry.rows.push(row);
  }
  return groups;
}

// The context is the Markdown line; list, task, quote and heading markers are dropped for reading.
function trimMarkers(text: string): [string, number] {
  const marker = /^(?:\s*(?:[-*+]|\d+[.)])\s+(?:\[.\]\s+)?|\s*>\s*|\s*#{1,6}\s+)/.exec(text);
  return marker ? [text.slice(marker[0].length), marker[0].length] : [text, 0];
}

// The link itself reads as its label, the way it renders.
function linkLabel(raw: string): string {
  const match = /^!?\[\[([^\]|]*)(?:\|([^\]]*))?\]\]$/.exec(raw);
  if (!match) return raw;
  return (match[2] ?? match[1].replace(/#.*$/, '').replace(/^.*\//, '')).trim() || raw;
}

/**
 * The notes that link here, under the note. The index starts only when this section comes near
 * the screen and the browser is idle, so opening a note never waits for it.
 */
export function Backlinks({ path, onOpen }: Props) {
  const section = useRef<HTMLElement>(null);
  const [state, setState] = useState<State>({ status: 'waiting' });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    setState({ status: 'waiting' });
    const el = section.current;
    if (!el) return;
    let cancelled = false;
    let idle = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const load = () => {
      setState({ status: 'loading' });
      backlinks(path)
        .then((rows) => !cancelled && setState({ status: 'ready', total: rows.length, groups: group(rows) }))
        .catch(() => !cancelled && setState({ status: 'error' }));
    };
    // Only a reader who reaches the end of the note starts the index, and never in the frames
    // that show it: the section has to stay on screen for a moment first.
    const observer = new IntersectionObserver((entries) => {
      clearTimeout(timer);
      if (!entries.some((entry) => entry.isIntersecting)) return;
      timer = setTimeout(() => {
        observer.disconnect();
        // Safari has no requestIdleCallback; the timeout above already kept the first frames free.
        if (typeof window.requestIdleCallback === 'function') idle = window.requestIdleCallback(load, { timeout: 1000 });
        else load();
      }, DWELL);
    });
    observer.observe(el);
    return () => {
      cancelled = true;
      observer.disconnect();
      if (idle) window.cancelIdleCallback(idle);
      clearTimeout(timer);
    };
  }, [path, attempt]);

  const follow = (event: MouseEvent<HTMLAnchorElement>, source: string, target: OpenTarget) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
    event.preventDefault();
    onOpen(source, target);
  };

  const count = state.status === 'ready' ? state.total : null;

  return (
    <section ref={section} className="backlinks" aria-labelledby="backlinks-title">
      <h2 id="backlinks-title">
        Backlinks
        {count !== null && <span className="backlinks-count">{count}</span>}
      </h2>
      {state.status === 'ready' && state.total === 0 && <p className="backlinks-note">No backlinks found.</p>}
      {(state.status === 'waiting' || state.status === 'loading') && (
        <p className="backlinks-note" aria-busy="true">
          Finding links to this note...
        </p>
      )}
      {state.status === 'error' && (
        <div className="backlinks-note" role="alert">
          <span>Backlinks could not be loaded.</span>
          <button type="button" className="button" onClick={() => setAttempt((n) => n + 1)}>
            Try again
          </button>
        </div>
      )}
      {state.status === 'ready' && state.total > 0 && (
        <ul className="backlinks-list">
          {state.groups.map((entry) => {
            const folder = folderOf(entry.source);
            return (
              <li key={entry.source}>
                <a className="backlink-head" href={noteHref(entry.source)} onClick={(event) => follow(event, entry.source, undefined)}>
                  <span className="backlink-title">{baseName(entry.source)}</span>
                  {folder && <span className="backlink-path">{folder.split('/').join(' / ')}</span>}
                  {entry.rows.length > 1 && <span className="backlinks-count">{entry.rows.length}</span>}
                </a>
                {entry.rows.map((row, i) => {
                  const [context, cut] = trimMarkers(row.context);
                  const start = Math.max(0, row.highlight[0] - cut);
                  const end = Math.max(start, row.highlight[1] - cut);
                  // Rows come in source order, so a text link's ordinal among the note's links to
                  // this one finds it in the rendered note; a property link opens the note's top.
                  const nth = entry.rows.slice(0, i).filter((before) => !before.property).length;
                  const target: OpenTarget = row.property ? undefined : { linkTo: path, nth };
                  return (
                    <a
                      key={`${row.line}:${start}`}
                      className="backlink-context"
                      href={noteHref(entry.source)}
                      onClick={(event) => follow(event, entry.source, target)}
                    >
                      {context.slice(0, start)}
                      <mark>{linkLabel(context.slice(start, end))}</mark>
                      {context.slice(end)}
                    </a>
                  );
                })}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
