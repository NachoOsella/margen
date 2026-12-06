// The reader's entry to the renderer: notes resolve their links and images in the bundled vault.
import { renderMarkdown, type RenderedNote } from './render';
import { noteHref } from './route';
import { folderOf, resolveImage, resolveNote, resolvePdf } from './vault';

export type { Property, RenderedNote } from './render';

const links = { folderOf, resolveNote, resolveImage, resolvePdf, noteHref };

export function renderNote(path: string, source: string): RenderedNote {
  return renderMarkdown(path, source, links);
}
