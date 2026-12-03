import { useEffect, useMemo, useState } from 'react';
import { baseName, folderOf } from './vault';
import { renderMarkdown } from './render';

type File = { text: string; sha: string };
type Vault = { repo: string; paths: string[]; branch: string };
type Repos = { repos: string[]; install: string };
class RequestError extends Error {
  constructor(readonly status: number, readonly reason: string) { super(reason); }
}

async function api<T>(route: string, params: Record<string, string> = {}, init: RequestInit = {}): Promise<T> {
  const reply = await fetch('/auth/github/' + route + '?' + new URLSearchParams(params), {
    ...init, credentials: 'same-origin', cache: 'no-store',
  });
  const value = await reply.json();
  if (!reply.ok) throw new RequestError(reply.status, value.error);
  return value as T;
}

function message(error: unknown, fallback: string) {
  if (error instanceof RequestError) {
    if (error.status === 401) return 'Your GitHub session expired. Reconnect in another tab to keep this page open.';
    if (error.reason === 'note_changed') return 'This note changed on GitHub. Copy your draft before reloading.';
    if (error.reason === 'refresh_in_progress') return 'GitHub is reconnecting. Try again in a moment.';
    if (error.reason === 'not_configured') return 'GitHub sign-in is not configured on this deployment.';
    if (error.reason === 'vault_too_large') return 'GitHub could not return the full file list for this vault.';
  }
  return fallback;
}

export default function GitHubVault() {
  const [repos, setRepos] = useState<Repos>();
  const [repo, setRepo] = useState('');
  const [vault, setVault] = useState<Vault>();
  const [signedOut, setSignedOut] = useState(false);
  const [busy, setBusy] = useState(true);
  const [problem, setProblem] = useState(() =>
    new URLSearchParams(location.search).has('auth') ? 'GitHub did not complete the connection.' : '');
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    const abort = new AbortController();
    api<Repos>('vaults', {}, { signal: abort.signal }).then((value) => {
      if (abort.signal.aborted) return;
      setRepos(value);
      setRepo(value.repos[0] ?? '');
      setSignedOut(false);
    }).catch((error) => {
      if (abort.signal.aborted) return;
      if (error instanceof RequestError && error.status === 401) setSignedOut(true);
      else setProblem(message(error, 'Could not load repositories from GitHub.'));
    }).finally(() => { if (!abort.signal.aborted) setBusy(false); });
    return () => abort.abort();
  }, [retry]);
  if (vault) return <VaultReader key={vault.repo} vault={vault} onClose={() => setVault(undefined)} />;
  return (
    <main className="github-vault">
      <a href="./">Sample vault</a>
      <h1>Connect with GitHub</h1>
      <p>Open a private Markdown vault you’ve granted Margen access to.</p>
      {problem && <p role="alert">{problem}</p>}
      {busy ? <p role="status">Loading…</p> : signedOut ? (
        <form action="/auth/github/start" method="post"><button type="submit" className="button">Authorize on GitHub</button></form>
      ) : repos ? (
        <>
          {repos.repos.length ? (
            <form onSubmit={async (event) => {
              event.preventDefault();
              setProblem('');
              setBusy(true);
              try {
                const files = await api<Omit<Vault, 'repo'>>('files', { repo });
                setVault({ repo, ...files });
              } catch (error) { setProblem(message(error, 'Could not open this vault.')); }
              finally { setBusy(false); }
            }}>
              <label htmlFor="github-vault-repo">Private repository</label>
              <select id="github-vault-repo" value={repo} onChange={(event) => setRepo(event.target.value)}>
                {repos.repos.map((name) => <option key={name}>{name}</option>)}
              </select>
              <button type="submit" className="button">Open vault</button>
            </form>
          ) : <p>No private repositories are authorized yet.</p>}
          <p><a href={repos.install} target="_blank" rel="noreferrer">Choose repositories on GitHub</a>
            {' · '}<button type="button" onClick={() => { setBusy(true); setProblem(''); setRetry(retry + 1); }}>Refresh list</button></p>
          <form method="post" action="/auth/github/logout"><button type="submit">Sign out</button></form>
        </>
      ) : <button type="button" onClick={() => { setBusy(true); setProblem(''); setRetry(retry + 1); }}>Retry</button>}
    </main>
  );
}

function VaultReader({ vault, onClose }: { vault: Vault; onClose: () => void }) {
  const { paths, repo, branch } = vault;
  const [path, setPath] = useState(() => paths.includes('Welcome.md') ? 'Welcome.md' : paths[0] ?? '');
  const [file, setFile] = useState<File>();
  const [draft, setDraft] = useState<string>();
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState('');
  const [filter, setFilter] = useState('');
  const [showFiles, setShowFiles] = useState(true);
  const [loadAttempt, setLoadAttempt] = useState(0);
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
    if (path) api<File>('note', { repo, path, branch }, { signal: abort.signal }).then((value) => {
      if (!abort.signal.aborted) setFile(value);
    }).catch((error) => {
      if (!abort.signal.aborted) setProblem(message(error, 'Could not open this note.'));
    });
    return () => abort.abort();
  }, [path, repo, branch, loadAttempt]);
  function open(name: string) {
    if (saving || draft !== undefined || !paths.includes(name)) return;
    setShowFiles(false);
    if (name !== path) { setFile(undefined); setProblem(''); setPath(name); }
  }
  async function save() {
    if (!file || draft === undefined || saving) return;
    setSaving(true);
    setProblem('');
    try {
      const { sha } = await api<Pick<File, 'sha'>>('note', { repo, path, branch }, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ sha: file.sha, text: draft }),
      });
      setFile({ sha, text: draft });
      setDraft(undefined);
    } catch (error) { setProblem(message(error, 'Could not save. Your draft is still here.')); }
    finally { setSaving(false); }
  }
  useEffect(() => {
    if (draft === undefined) return;
    const unload = (event: BeforeUnloadEvent) => { event.preventDefault(); };
    window.addEventListener('beforeunload', unload);
    return () => window.removeEventListener('beforeunload', unload);
  }, [draft]);
  return (
    <main className="github-vault">
      <header className="github-vault-bar">
        <button type="button" onClick={onClose} disabled={draft !== undefined}>Repositories</button>
        <span>{repo} · {branch}</span>
        <button type="button" aria-expanded={showFiles} onClick={() => setShowFiles(!showFiles)}>Files</button>
      </header>
      {showFiles && <section aria-label="Notes">
        <label htmlFor="github-vault-filter">Find a file</label>
        <input id="github-vault-filter" value={filter} onChange={(event) => setFilter(event.target.value)} />
        <ul className="github-vault-files">{matching.slice(0, 100).map((name) =>
          <li key={name}><button type="button" disabled={draft !== undefined} onClick={() => open(name)}>{name}</button></li>
        )}</ul>
        {matching.length > 100 && <p>{matching.length} matches. Type to narrow the list.</p>}
        {!matching.length && <p>No matching Markdown notes.</p>}
      </section>}
      {!path ? null : <article className="sheet" aria-busy={!file && !problem}>
        {(!rendered?.leadingTitle || draft !== undefined) && <h1>{baseName(path)}</h1>}
        {problem && <p role="alert">{problem} <a href="/?vault=github" target="_blank" rel="noreferrer">GitHub connection</a></p>}
        {!file && (problem ? <button type="button" onClick={() => { setProblem(''); setLoadAttempt(loadAttempt + 1); }}>Retry</button> : <p role="status">Loading note…</p>)}
        {draft !== undefined ? <>
          <textarea aria-label="Markdown" value={draft} readOnly={saving} onChange={(event) => setDraft(event.target.value)} />
          <div className="github-vault-bar">
            <button type="button" className="button" onClick={save} disabled={saving || draft === file?.text}>{saving ? 'Saving…' : 'Save to GitHub'}</button>
            <button type="button" disabled={saving} onClick={() => { setDraft(undefined); setProblem(''); }}>Discard draft</button>
          </div>
        </> : file && <>
          <button type="button" className="button" onClick={() => setDraft(file.text)}>Edit Markdown</button>
          <div className="prose" onClick={(event) => {
            const link = (event.target as HTMLElement).closest<HTMLAnchorElement>('a.internal');
            if (!link) return;
            event.preventDefault();
            const url = new URL(link.href);
            const target = url.searchParams.get('n');
            if (target) open(target);
          }} dangerouslySetInnerHTML={{ __html: rendered?.html ?? '' }} />
        </>}
      </article>}
    </main>
  );
}
