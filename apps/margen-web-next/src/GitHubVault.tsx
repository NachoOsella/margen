import { useEffect, useMemo, useState } from 'react';
import { baseName, folderOf } from './vault';
import { renderMarkdown } from './render';

type File = { text: string; sha: string };
type Vault = { repo: string; paths: string[]; branch: string };
type Repos = { repos: string[]; install: string };
type Problem = { text: string; kind: 'auth' | 'conflict' | 'other' };

class RequestError extends Error {
  constructor(readonly status: number, readonly reason: string) { super(reason); }
}

async function api<T>(route: string, params: Record<string, string> = {}, init: RequestInit = {}): Promise<T> {
  const query = new URLSearchParams(params).toString();
  const reply = await fetch('/auth/github/' + route + (query ? '?' + query : ''), {
    ...init, credentials: 'same-origin', cache: 'no-store',
  });
  let value: unknown;
  try {
    value = await reply.json();
  } catch {
    throw new RequestError(reply.status, 'github_unavailable');
  }
  if (!reply.ok) {
    const reason = typeof value === 'object' && value !== null && 'error' in value && typeof value.error === 'string'
      ? value.error
      : 'github_unavailable';
    throw new RequestError(reply.status, reason);
  }
  return value as T;
}

function describeError(error: unknown, fallback: string): Problem {
  if (error instanceof RequestError) {
    if (error.status === 401) {
      return { kind: 'auth', text: 'Your GitHub session expired. Reconnect in another tab to keep this page open.' };
    }
    if (error.reason === 'note_changed') {
      return { kind: 'conflict', text: 'This note changed on GitHub. Copy your draft before reloading.' };
    }
    if (error.reason === 'note_not_found') {
      return { kind: 'other', text: 'This note is no longer on GitHub.' };
    }
    if (error.reason === 'note_too_large') {
      return { kind: 'other', text: 'This note exceeds the 512 KB web edit limit. Your draft is still here.' };
    }
    if (error.reason === 'unsupported_note') {
      return { kind: 'other', text: 'This note cannot be opened here (only UTF-8 Markdown files up to 512 KB are supported).' };
    }
    if (error.reason === 'vault_unavailable') {
      return { kind: 'other', text: 'This private repository is no longer available to Margen.' };
    }
    if (error.reason === 'refresh_in_progress') {
      return { kind: 'other', text: 'GitHub is reconnecting. Try again in a moment.' };
    }
    if (error.reason === 'not_configured') {
      return { kind: 'other', text: 'GitHub sign-in is not configured on this deployment.' };
    }
    if (error.reason === 'vault_too_large') {
      return { kind: 'other', text: 'GitHub could not return the full file list for this vault.' };
    }
    if (error.reason === 'too_many_repositories' || error.reason === 'too_many_installations') {
      return { kind: 'other', text: 'Too many repositories are authorized. Limit the GitHub App installation to your vault repository.' };
    }
  }
  return { kind: 'other', text: fallback };
}

export default function GitHubVault() {
  const [repos, setRepos] = useState<Repos>();
  const [repo, setRepo] = useState('');
  const [vault, setVault] = useState<Vault>();
  const [signedOut, setSignedOut] = useState(false);
  const [busy, setBusy] = useState(true);
  const [problem, setProblem] = useState<Problem | null>(() => {
    const url = new URL(window.location.href);
    if (!url.searchParams.has('auth')) return null;
    url.searchParams.delete('auth');
    window.history.replaceState(window.history.state, '', url);
    return { kind: 'other', text: 'GitHub did not complete the connection.' };
  });
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    const abort = new AbortController();
    api<Repos>('vaults', {}, { signal: abort.signal }).then((value) => {
      if (abort.signal.aborted) return;
      setRepos(value);
      setRepo((current) => (current && value.repos.includes(current) ? current : value.repos[0] ?? ''));
      setSignedOut(false);
    }).catch((error) => {
      if (abort.signal.aborted) return;
      if (error instanceof RequestError && error.status === 401) setSignedOut(true);
      else setProblem(describeError(error, 'Could not load repositories from GitHub.'));
    }).finally(() => { if (!abort.signal.aborted) setBusy(false); });
    return () => abort.abort();
  }, [retry]);

  if (vault) return <VaultReader key={vault.repo} vault={vault} onClose={() => setVault(undefined)} />;
  return (
    <main className="github-vault">
      <a href="./">Sample vault</a>
      <h1>Connect with GitHub</h1>
      <p>Open a private Markdown vault you’ve granted Margen access to.</p>
      {problem && <p role="alert">{problem.text}</p>}
      {busy ? <p role="status">Loading…</p> : signedOut ? (
        <form action="/auth/github/start" method="post">
          <button type="submit" className="button">Authorize on GitHub</button>
        </form>
      ) : repos ? (
        <>
          {repos.repos.length ? (
            <form onSubmit={async (event) => {
              event.preventDefault();
              setProblem(null);
              setBusy(true);
              try {
                const files = await api<Omit<Vault, 'repo'>>('files', { repo });
                setVault({ repo, ...files });
              } catch (error) { setProblem(describeError(error, 'Could not open this vault.')); }
              finally { setBusy(false); }
            }}>
              <label htmlFor="github-vault-repo">Private repository</label>
              <select id="github-vault-repo" value={repo} onChange={(event) => setRepo(event.target.value)}>
                {repos.repos.map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
              <button type="submit" className="button">Open vault</button>
            </form>
          ) : <p>No private repositories are authorized yet.</p>}
          <div className="github-vault-bar">
            <a href={repos.install} target="_blank" rel="noreferrer">Choose repositories on GitHub</a>
            <button type="button" className="button" onClick={() => { setBusy(true); setProblem(null); setRetry((n) => n + 1); }}>
              Refresh list
            </button>
            <form method="post" action="/auth/github/logout">
              <button type="submit" className="button">Sign out</button>
            </form>
          </div>
        </>
      ) : (
        <button type="button" className="button" onClick={() => { setBusy(true); setProblem(null); setRetry((n) => n + 1); }}>
          Retry
        </button>
      )}
    </main>
  );
}

function VaultReader({ vault, onClose }: { vault: Vault; onClose: () => void }) {
  const { paths, repo, branch } = vault;
  const [path, setPath] = useState(() => paths.includes('Welcome.md') ? 'Welcome.md' : paths[0] ?? '');
  const [file, setFile] = useState<File>();
  const [draft, setDraft] = useState<string>();
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [status, setStatus] = useState('');
  const [filter, setFilter] = useState('');
  const [showFiles, setShowFiles] = useState(true);
  const [loadAttempt, setLoadAttempt] = useState(0);

  const dirty = draft !== undefined && draft !== file?.text;

  const resolveNote = useMemo(() => {
    const exact = new Map(paths.map((name) => [name.toLowerCase(), name]));
    const names = new Map<string, string>();
    for (const name of [...paths].sort((a, b) => a.length - b.length || a.localeCompare(b))) {
      const key = baseName(name).toLowerCase();
      if (!names.has(key)) names.set(key, name);
    }
    return (target: string) => {
      const clean = target.trim().replace(/^\/+/, '').toLowerCase();
      return exact.get(clean.endsWith('.md') ? clean : clean + '.md') ??
        (!clean.includes('/') ? names.get(clean.replace(/\.md$/, '')) : undefined);
    };
  }, [paths]);

  const rendered = useMemo(() => file ? renderMarkdown(path, file.text, {
    folderOf, resolveNote, resolveImage: () => undefined,
    noteHref: (name) => '?vault=github&n=' + encodeURIComponent(name),
  }) : undefined, [file, path, resolveNote]);

  const matching = useMemo(() => {
    const query = filter.trim().toLowerCase();
    return paths.filter((name) => name.toLowerCase().includes(query));
  }, [paths, filter]);

  useEffect(() => {
    const abort = new AbortController();
    if (path) {
      api<File>('note', { repo, path, branch }, { signal: abort.signal }).then((value) => {
        if (!abort.signal.aborted) {
          setFile(value);
          setProblem(null);
        }
      }).catch((error) => {
        if (!abort.signal.aborted) setProblem(describeError(error, 'Could not open this note.'));
      });
    }
    return () => abort.abort();
  }, [path, repo, branch, loadAttempt]);

  function open(name: string) {
    if (saving || draft !== undefined || !paths.includes(name)) return;
    setShowFiles(false);
    setStatus('');
    if (name !== path) {
      setFile(undefined);
      setProblem(null);
      setPath(name);
    }
  }

  function reloadNote() {
    if (saving) return;
    setDraft(undefined);
    setFile(undefined);
    setProblem(null);
    setStatus('');
    setLoadAttempt((n) => n + 1);
  }

  async function save() {
    if (!file || draft === undefined || saving) return;
    setSaving(true);
    setProblem(null);
    setStatus('');
    try {
      const { sha } = await api<Pick<File, 'sha'>>('note', { repo, path, branch }, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ sha: file.sha, text: draft }),
      });
      setFile({ sha, text: draft });
      setDraft(undefined);
      setStatus('Saved to GitHub.');
    } catch (error) {
      setProblem(describeError(error, 'Could not save. Your draft is still here.'));
    } finally {
      setSaving(false);
    }
  }

  useEffect(() => {
    if (!dirty) return;
    const unload = (event: BeforeUnloadEvent) => { event.preventDefault(); };
    window.addEventListener('beforeunload', unload);
    return () => window.removeEventListener('beforeunload', unload);
  }, [dirty]);

  return (
    <main className="github-vault">
      <header className="github-vault-bar">
        <button type="button" className="button" onClick={onClose} disabled={draft !== undefined}>Repositories</button>
        <span className="github-vault-target">{repo} · {branch}</span>
        <button type="button" className="button" aria-expanded={showFiles} onClick={() => setShowFiles(!showFiles)}>Files</button>
      </header>
      {showFiles && <section aria-label="Notes">
        <label htmlFor="github-vault-filter">Find a file</label>
        <input id="github-vault-filter" value={filter} onChange={(event) => setFilter(event.target.value)} />
        <ul className="github-vault-files">{matching.slice(0, 100).map((name) =>
          <li key={name}>
            <button type="button" disabled={draft !== undefined} aria-current={name === path ? 'page' : undefined} onClick={() => open(name)}>
              {name}
            </button>
          </li>
        )}</ul>
        {matching.length > 100 && <p>{matching.length} matches. Type to narrow the list.</p>}
        {!matching.length && <p>{paths.length ? 'No matching Markdown notes.' : 'This repository has no Markdown notes yet.'}</p>}
      </section>}
      {!path ? null : <article className="sheet" aria-busy={!file && !problem}>
        {(!rendered?.leadingTitle || draft !== undefined) && <h1>{baseName(path)}</h1>}
        {status && <p role="status">{status}</p>}
        {problem && (
          <p role="alert">
            {problem.text}
            {problem.kind === 'auth' && (
              <> <a href="./?vault=github" target="_blank" rel="noreferrer">Reconnect on GitHub</a></>
            )}
          </p>
        )}
        {!file && (problem
          ? <button type="button" className="button" onClick={reloadNote}>Retry</button>
          : <p role="status">Loading note…</p>)}
        {draft !== undefined ? <>
          <textarea
            aria-label="Markdown"
            value={draft}
            readOnly={saving}
            onChange={(event) => setDraft(event.target.value)}
          />
          <div className="github-vault-bar">
            <button type="button" className="button" onClick={save} disabled={saving || !dirty}>
              {saving ? 'Saving…' : 'Save to GitHub'}
            </button>
            {problem?.kind === 'conflict' && (
              <button type="button" className="button" disabled={saving} onClick={reloadNote}>
                Discard draft and reload
              </button>
            )}
            <button type="button" className="button" disabled={saving} onClick={() => { setDraft(undefined); setProblem(null); }}>
              Discard draft
            </button>
          </div>
        </> : file && <>
          <div className="github-vault-bar">
            <button type="button" className="button" onClick={() => { setStatus(''); setProblem(null); setDraft(file.text); }}>
              Edit Markdown
            </button>
            <button type="button" className="button" onClick={reloadNote}>
              Reload
            </button>
          </div>
          <div
            className={rendered?.leadingTitle ? 'prose has-title' : 'prose'}
            onClick={(event) => {
              if (!(event.target instanceof Element)) return;
              const link = event.target.closest<HTMLAnchorElement>('a.internal');
              if (!link) return;
              event.preventDefault();
              const url = new URL(link.href);
              const target = url.searchParams.get('n');
              if (target) open(target);
            }}
            dangerouslySetInnerHTML={{ __html: rendered?.html ?? '' }}
          />
        </>}
      </article>}
    </main>
  );
}
