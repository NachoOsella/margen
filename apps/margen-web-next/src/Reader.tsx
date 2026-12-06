import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { Property, RenderedNote } from './markdown';
import { noteHref } from './route';
import { baseName, loadNote, resolveNote } from './vault';

type State =
  | { status: 'loading'; path: string }
  | { status: 'ready'; path: string; note: RenderedNote }
  | { status: 'error'; path: string };

type LightboxState = {
  src: string;
  name: string;
  caption?: string;
  dims?: string;
};

type Props = {
  path: string;
  /** Called once the note is in the DOM, so the app can restore scroll or jump to an anchor. */
  onShown: (path: string) => void;
};

// Property values keep their Markdown source. A wikilink shows as the name it points to and opens
// that note through the same resolution as links in the text; one that resolves nowhere stays text.
function propertyValue(value: string): ReactNode[] {
  const out: ReactNode[] = [];
  const pattern = /\[\[([^\]|#]+)(?:#[^\]|]*)?(?:\|([^\]]+))?\]\]/g;
  let at = 0;
  for (let match = pattern.exec(value); match; match = pattern.exec(value)) {
    if (match.index > at) out.push(value.slice(at, match.index));
    const label = (match[2] ?? match[1]).trim();
    const path = resolveNote(match[1]);
    out.push(
      path ? (
        <a key={match.index} className="internal" href={noteHref(path)}>
          {label}
        </a>
      ) : (
        label
      ),
    );
    at = match.index + match[0].length;
  }
  if (at < value.length) out.push(value.slice(at));
  return out;
}

// A value wider than this takes the whole row on a phone instead of a strip beside its key.
const LONG_VALUE = 40;

/** `tags` read as pills, like tags in the text; other lists keep one item per entry. */
function PropertyValues({ property }: { property: Property }) {
  const { key, values, list } = property;
  if (!values.length) return <dd className="empty">Empty</dd>;
  const long = values.some((value) => value.length > LONG_VALUE) ? 'long' : undefined;
  if (!list) return <dd className={long}>{propertyValue(values[0])}</dd>;
  const tags = /^tags?$/i.test(key);
  return (
    <dd className={long}>
      <ul className="values">
        {values.map((value, i) => (
          <li key={i} className={tags ? 'tag' : undefined}>
            {tags ? value.replace(/^#/, '') : propertyValue(value)}
          </li>
        ))}
      </ul>
    </dd>
  );
}

// The parser is fetched in parallel with the first note instead of sitting in the startup bundle.
const markdown = import('./markdown');

export function Reader({ path, onShown }: Props) {
  const [state, setState] = useState<State>({ status: 'loading', path });
  const [lightbox, setLightbox] = useState<LightboxState | null>(null);
  const title = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    setLightbox(null);
  }, [path]);

  useEffect(() => {
    if (!lightbox) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setLightbox(null);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [lightbox]);

  const onProseClick = (event: React.MouseEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement | null;
    if (!target) return;

    const trigger = target.closest<HTMLButtonElement>('.image-trigger');
    if (trigger) {
      const src = trigger.dataset.lightboxSrc;
      if (src) {
        setLightbox({
          src,
          name: trigger.dataset.lightboxName || 'Image',
          caption: trigger.dataset.lightboxCaption || undefined,
        });
      }
      return;
    }

    const mermaidBtn = target.closest<HTMLButtonElement>('[data-mermaid-view]');
    if (mermaidBtn) {
      const card = mermaidBtn.closest<HTMLElement>('.mermaid-card');
      const view = mermaidBtn.dataset.mermaidView;
      if (card && view) {
        card.dataset.view = view;
        card.querySelectorAll<HTMLButtonElement>('[data-mermaid-view]').forEach((btn) => {
          btn.setAttribute('aria-selected', String(btn.dataset.mermaidView === view));
        });
      }
      return;
    }

    const adaptBtn = target.closest<HTMLButtonElement>('[data-pdf-adapt]');
    if (adaptBtn) {
      const card = adaptBtn.closest<HTMLElement>('.pdf-embed');
      if (card) {
        const next = card.dataset.adapted !== 'true';
        card.dataset.adapted = String(next);
        adaptBtn.setAttribute('aria-pressed', String(next));
      }
    }
  };

  useEffect(() => {
    let cancelled = false;
    setState((prev) => (prev.path === path ? prev : { status: 'loading', path }));
    Promise.all([loadNote(path), markdown])
      .then(([source, { renderNote }]) => {
        if (!cancelled) setState({ status: 'ready', path, note: renderNote(path, source) });
      })
      .catch(() => {
        if (!cancelled) setState({ status: 'error', path });
      });
    return () => {
      cancelled = true;
    };
  }, [path]);

  useEffect(() => {
    if (state.status === 'loading' || state.path !== path) return;
    document.title = `${baseName(path)} - Margen`;
    onShown(path);
  }, [state, path, onShown]);

  const ready = state.status === 'ready' && state.path === path ? state.note : null;
  const failed = state.status === 'error' && state.path === path;

  return (
    <article className="sheet" aria-busy={!ready && !failed}>
      <header className="sheet-head">
        {!ready?.leadingTitle && (
          <h1 className="note-title" ref={title} tabIndex={-1} data-note-title>
            {baseName(path)}
          </h1>
        )}
        {ready && ready.properties.length > 0 && (
          <dl className="properties">
            {ready.properties.map((property, i) => (
              <div key={`${i}:${property.key}`}>
                <dt>{property.key}</dt>
                <PropertyValues property={property} />
              </div>
            ))}
          </dl>
        )}
      </header>
      {failed ? (
        <div className="notice" role="alert">
          <p>This note could not be opened.</p>
          <button type="button" className="button" onClick={() => window.location.reload()}>
            Try again
          </button>
        </div>
      ) : ready && !ready.html.trim() ? (
        <p key={state.path} className="prose empty-note">
          {ready.properties.length ? 'This note has no text.' : 'This note is empty.'}
        </p>
      ) : ready ? (
        <div
          key={state.path}
          className={ready.leadingTitle ? 'prose has-title' : 'prose'}
          onClick={onProseClick}
          // Generated by `renderNote`, which escapes note text and raw HTML.
          dangerouslySetInnerHTML={{ __html: ready.html }}
        />
      ) : (
        <div className="prose placeholder" aria-hidden="true">
          <span />
          <span />
          <span />
        </div>
      )}
      {lightbox && (
        <div
          className="lightbox-overlay"
          role="dialog"
          aria-modal="true"
          aria-label={lightbox.name}
          onClick={() => setLightbox(null)}
        >
          <div className="lightbox-dialog" onClick={(event) => event.stopPropagation()}>
            <div className="lightbox-head">
              <span className="lightbox-name">{lightbox.name}</span>
              {lightbox.dims && <span className="lightbox-dims">{lightbox.dims}</span>}
              <a
                className="lightbox-action"
                href={lightbox.src}
                target="_blank"
                rel="noopener noreferrer"
              >
                Open
              </a>
              <button
                type="button"
                className="lightbox-close"
                aria-label="Close image preview"
                onClick={() => setLightbox(null)}
              >
                ×
              </button>
            </div>
            <div className="lightbox-stage">
              <img
                src={lightbox.src}
                alt={lightbox.caption || lightbox.name}
                onLoad={(event) => {
                  const img = event.currentTarget;
                  if (img.naturalWidth && img.naturalHeight) {
                    setLightbox((prev) =>
                      prev ? { ...prev, dims: `${img.naturalWidth} × ${img.naturalHeight}` } : prev,
                    );
                  }
                }}
              />
            </div>
            {lightbox.caption && <div className="lightbox-caption">{lightbox.caption}</div>}
          </div>
        </div>
      )}
    </article>
  );
}
