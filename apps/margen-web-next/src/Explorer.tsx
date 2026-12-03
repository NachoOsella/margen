import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react';
import { noteHref } from './route';
import { folderOf, loadNote, type TreeFolder } from './vault';

type Row = {
  path: string;
  name: string;
  depth: number;
  folder: boolean;
  expanded: boolean;
};

// Below this many visible rows every row is in the DOM, so find-in-page and the screen reader
// see the whole tree. Above it only the rows near the viewport are rendered.
const VIRTUALIZE_AFTER = 200;
const OVERSCAN = 8;

function flatten(folder: TreeFolder, open: Set<string>, depth: number, out: Row[]): Row[] {
  for (const child of folder.children) {
    if (child.kind === 'folder') {
      const expanded = open.has(child.path);
      out.push({ path: child.path, name: child.name, depth, folder: true, expanded });
      if (expanded) flatten(child, open, depth + 1, out);
    } else {
      out.push({ path: child.path, name: child.name, depth, folder: false, expanded: false });
    }
  }
  return out;
}

function rowKey(folder: boolean, path: string): string {
  return `${folder ? 'd' : 'f'}:${path}`;
}

function ancestors(path: string): string[] {
  const out: string[] = [];
  for (let dir = folderOf(path); dir; dir = folderOf(dir)) out.push(dir);
  return out;
}

/** A folder to expand and scroll to, such as one picked in the note's breadcrumb. */
export type Reveal = { path: string; nonce: number };

// Vertical rules that show which folder a row belongs to, as in the desktop sidebar.
function Guides({ depth }: { depth: number }) {
  if (!depth) return null;
  return (
    <span className="guides" aria-hidden="true">
      {Array.from({ length: depth }, (_, i) => (
        <span key={i} style={{ '--level': i } as CSSProperties} />
      ))}
    </span>
  );
}

type Props = {
  tree: TreeFolder;
  current: string | null;
  onOpen: (path: string) => void;
  reveal: Reveal | null;
  /** Row height in pixels; must match the `.row` height in styles.css for the layout in use. */
  rowHeight: number;
};

export const Explorer = memo(function Explorer({ tree, current, onOpen, reveal, rowHeight: ROW_HEIGHT }: Props) {
  const [open, setOpen] = useState<Set<string>>(() => new Set(current ? ancestors(current) : []));
  const rows = useMemo(() => flatten(tree, open, 0, []), [tree, open]);
  // The roving tab stop is tracked by row key, so it stays on the same row when folders above it
  // open or close.
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 800 });
  const pendingFocus = useRef(false);

  // Reveal the open note when it changes from outside the tree, such as a followed link.
  useEffect(() => {
    if (!current) return;
    setFocusKey(rowKey(false, current));
    setOpen((prev) => {
      const missing = ancestors(current).filter((dir) => !prev.has(dir));
      return missing.length ? new Set([...prev, ...missing]) : prev;
    });
  }, [current]);

  useEffect(() => {
    if (!reveal) return;
    setFocusKey(rowKey(true, reveal.path));
    setOpen((prev) => new Set([...prev, reveal.path, ...ancestors(reveal.path)]));
    pendingFocus.current = true;
  }, [reveal]);

  const virtual = rows.length > VIRTUALIZE_AFTER;
  const first = virtual ? Math.max(0, Math.floor(view.top / ROW_HEIGHT) - OVERSCAN) : 0;
  const last = virtual
    ? Math.min(rows.length, Math.ceil((view.top + view.height) / ROW_HEIGHT) + OVERSCAN)
    : rows.length;
  const index = Math.max(
    0,
    rows.findIndex((row) => rowKey(row.folder, row.path) === focusKey),
  );

  useEffect(() => {
    const el = scroller.current;
    if (!el || !virtual) return;
    let frame = 0;
    const measure = () => {
      frame = 0;
      setView({ top: el.scrollTop, height: el.clientHeight });
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(measure);
    };
    measure();
    el.addEventListener('scroll', schedule, { passive: true });
    const resize = new ResizeObserver(schedule);
    resize.observe(el);
    return () => {
      el.removeEventListener('scroll', schedule);
      resize.disconnect();
      if (frame) cancelAnimationFrame(frame);
    };
  }, [virtual]);

  // Keyboard focus moves by index; a virtualized row is scrolled into range before it is focused.
  useLayoutEffect(() => {
    if (!pendingFocus.current) return;
    const el = scroller.current;
    if (!el) return;
    if (virtual) {
      const top = index * ROW_HEIGHT;
      if (top < el.scrollTop) el.scrollTop = top;
      else if (top + ROW_HEIGHT > el.scrollTop + el.clientHeight) el.scrollTop = top + ROW_HEIGHT - el.clientHeight;
      if (index < first || index >= last) {
        setView({ top: el.scrollTop, height: el.clientHeight });
        return;
      }
    }
    pendingFocus.current = false;
    const row = el.querySelector<HTMLElement>(`[data-index="${index}"]`);
    row?.focus({ preventScroll: virtual });
  });

  const toggle = (path: string, expand?: boolean) => {
    setOpen((prev) => {
      const next = new Set(prev);
      const willOpen = expand ?? !next.has(path);
      if (willOpen) next.add(path);
      else next.delete(path);
      return next;
    });
  };

  const moveTo = (next: number) => {
    const row = rows[Math.max(0, Math.min(rows.length - 1, next))];
    if (!row) return;
    pendingFocus.current = true;
    setFocusKey(rowKey(row.folder, row.path));
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const row = rows[index];
    if (!row) return;
    switch (event.key) {
      case 'ArrowDown':
        moveTo(index + 1);
        break;
      case 'ArrowUp':
        moveTo(index - 1);
        break;
      case 'Home':
        moveTo(0);
        break;
      case 'End':
        moveTo(rows.length - 1);
        break;
      case 'ArrowRight':
        if (row.folder && !row.expanded) toggle(row.path, true);
        else if (row.folder) moveTo(index + 1);
        else return;
        break;
      case 'ArrowLeft':
        if (row.folder && row.expanded) toggle(row.path, false);
        else {
          const parent = folderOf(row.path);
          const parentIndex = parent ? rows.findIndex((r) => r.folder && r.path === parent) : -1;
          if (parentIndex < 0) return;
          moveTo(parentIndex);
        }
        break;
      default:
        return;
    }
    event.preventDefault();
  };

  const rendered = Array.from({ length: last - first }, (_, offset) => first + offset);
  // Keep the roving tab stop mounted while the panel is closed or scrolled away from it.
  if (virtual && index < first) rendered.unshift(index);
  else if (virtual && index >= last) rendered.push(index);
  return (
    <div className="explorer-scroll" ref={scroller}>
      <div
        role="tree"
        aria-label="Files"
        className="tree"
        onKeyDown={onKeyDown}
        style={virtual ? { height: rows.length * ROW_HEIGHT, position: 'relative' } : undefined}
      >
        {rendered.map((i) => {
          const row = rows[i];
          const style = {
            '--depth': row.depth,
            '--row-h': `${ROW_HEIGHT}px`,
            ...(virtual ? { position: 'absolute' as const, top: i * ROW_HEIGHT, left: 0, right: 0 } : null),
          };
          const common = {
            role: 'treeitem',
            'aria-level': row.depth + 1,
            'data-index': i,
            tabIndex: i === index ? 0 : -1,
            onFocus: () => setFocusKey(rowKey(row.folder, row.path)),
            style,
          };
          if (row.folder) {
            return (
              <button
                key={rowKey(true, row.path)}
                type="button"
                className="row folder"
                aria-expanded={row.expanded}
                onClick={() => toggle(row.path)}
                {...common}
              >
                <Guides depth={row.depth} />
                <svg className="chevron" viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M6 4l4 4-4 4" />
                </svg>
                <span className="row-label">{row.name}</span>
              </button>
            );
          }
          const selected = row.path === current;
          return (
            <a
              key={rowKey(false, row.path)}
              className="row note"
              href={noteHref(row.path)}
              aria-current={selected ? 'page' : undefined}
              aria-selected={selected}
              onPointerEnter={() => void loadNote(row.path).catch(() => {})}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
                event.preventDefault();
                onOpen(row.path);
              }}
              {...common}
            >
              <Guides depth={row.depth} />
              <span className="row-label">{row.name}</span>
            </a>
          );
        })}
      </div>
    </div>
  );
});
