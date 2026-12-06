// The synthetic vault is read from the repository fixture at build time. Each note becomes
// its own lazy chunk, so the startup bundle only carries the list of paths.
const loaders = import.meta.glob<string>(
  ['../../../fixtures/sample-vault/**/*.md', '!**/.trash/**', '!**/.app/**'],
  { query: '?raw', import: 'default' },
);

// Image URLs are plain strings; the files themselves are fetched only when a note embeds them.
const imageUrls = import.meta.glob<string>(
  ['../../../fixtures/sample-vault/**/*.{png,jpg,jpeg,gif,webp,svg}', '!**/.trash/**', '!**/.app/**'],
  { query: '?url', import: 'default', eager: true },
);

const pdfUrls = import.meta.glob<string>(
  ['../../../fixtures/sample-vault/**/*.pdf', '!**/.trash/**', '!**/.app/**'],
  { query: '?url', import: 'default', eager: true },
);

const ROOT = '../../../fixtures/sample-vault/';

function vaultPath(key: string): string {
  return key.slice(ROOT.length);
}

export const DEFAULT_NOTE = 'Welcome.md';

const noteLoaders = new Map<string, () => Promise<string>>();
for (const [key, load] of Object.entries(loaders)) noteLoaders.set(vaultPath(key), load);

const images = new Map<string, string>();
for (const [key, url] of Object.entries(imageUrls)) images.set(vaultPath(key), url);

const pdfs = new Map<string, string>();
for (const [key, url] of Object.entries(pdfUrls)) pdfs.set(vaultPath(key), url);

export const notePaths: string[] = [...noteLoaders.keys()];

export function hasNote(path: string): boolean {
  return noteLoaders.has(path);
}

export function loadNote(path: string): Promise<string> {
  const load = noteLoaders.get(path);
  if (!load) return Promise.reject(new Error(`Note not found: ${path}`));
  return load();
}

export function baseName(path: string): string {
  const name = path.slice(path.lastIndexOf('/') + 1);
  return name.replace(/\.md$/i, '');
}

export function folderOf(path: string): string {
  const slash = path.lastIndexOf('/');
  return slash < 0 ? '' : path.slice(0, slash);
}

// Obsidian-style resolution: an exact vault path first, then the note or file whose name
// matches, preferring the shortest path when several share it.
function buildNameIndex(paths: Iterable<string>, stripExtension: boolean): Map<string, string> {
  const index = new Map<string, string>();
  const sorted = [...paths].sort((a, b) => a.length - b.length || a.localeCompare(b));
  for (const path of sorted) {
    const name = path.slice(path.lastIndexOf('/') + 1);
    const key = (stripExtension ? name.replace(/\.md$/i, '') : name).toLowerCase();
    if (!index.has(key)) index.set(key, path);
  }
  return index;
}

const notesByName = buildNameIndex(notePaths, true);
const imagesByName = buildNameIndex(images.keys(), false);
const pdfsByName = buildNameIndex(pdfs.keys(), false);

export function resolveNote(target: string): string | undefined {
  const clean = target.trim().replace(/^\/+/, '');
  if (!clean) return undefined;
  const withExt = /\.md$/i.test(clean) ? clean : `${clean}.md`;
  if (noteLoaders.has(withExt)) return withExt;
  const lower = withExt.toLowerCase();
  for (const path of notePaths) if (path.toLowerCase() === lower) return path;
  if (clean.includes('/')) return undefined;
  return notesByName.get(clean.replace(/\.md$/i, '').toLowerCase());
}

export function resolveImage(target: string): string | undefined {
  const clean = target.trim().replace(/^\/+/, '');
  const direct = images.get(clean);
  if (direct) return direct;
  const path = imagesByName.get(clean.slice(clean.lastIndexOf('/') + 1).toLowerCase());
  return path ? images.get(path) : undefined;
}

export function resolvePdf(target: string): string | undefined {
  const clean = target.trim().replace(/^\/+/, '');
  const direct = pdfs.get(clean);
  if (direct) return direct;
  const path = pdfsByName.get(clean.slice(clean.lastIndexOf('/') + 1).toLowerCase());
  return path ? pdfs.get(path) : undefined;
}

export type TreeFolder = {
  kind: 'folder';
  name: string;
  path: string;
  children: TreeNode[];
};

export type TreeNote = {
  kind: 'note';
  name: string;
  path: string;
};

export type TreeNode = TreeFolder | TreeNote;

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

function sortTree(folder: TreeFolder): void {
  folder.children.sort((a, b) =>
    a.kind === b.kind ? collator.compare(a.name, b.name) : a.kind === 'folder' ? -1 : 1,
  );
  for (const child of folder.children) if (child.kind === 'folder') sortTree(child);
}

export function buildTree(paths: string[]): TreeFolder {
  const root: TreeFolder = { kind: 'folder', name: '', path: '', children: [] };
  const folders = new Map<string, TreeFolder>([['', root]]);
  const folderFor = (path: string): TreeFolder => {
    const existing = folders.get(path);
    if (existing) return existing;
    const parent = folderFor(folderOf(path));
    const folder: TreeFolder = { kind: 'folder', name: baseName(path), path, children: [] };
    parent.children.push(folder);
    folders.set(path, folder);
    return folder;
  };
  for (const path of paths) {
    folderFor(folderOf(path)).children.push({ kind: 'note', name: baseName(path), path });
  }
  sortTree(root);
  return root;
}
