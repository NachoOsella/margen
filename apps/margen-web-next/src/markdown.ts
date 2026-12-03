// The reader's entry to the renderer: notes resolve their links and images in the bundled vault.
import { renderMarkdown, type RenderedNote } from './render';
import { noteHref } from './route';
import { folderOf, resolveImage, resolveNote } from './vault';

export type { Property, RenderedNote } from './render';

const links = { folderOf, resolveNote, resolveImage, noteHref };

export function renderNote(path: string, source: string): RenderedNote {
  return renderMarkdown(path, source, links);
}
