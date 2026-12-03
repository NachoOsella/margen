import { Marked, type Tokens, type TokenizerAndRendererExtension } from 'marked';
import markedFootnote from 'marked-footnote';
import { folderOf, resolveImage, resolveNote } from './vault';
import { noteHref } from './route';

export type RenderedNote = {
  html: string;
  /** The first heading when the note opens with an `# H1`, so the view does not repeat a title. */
  leadingTitle: boolean;
  properties: [string, string][];
};

const ESCAPES: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
};

export function escapeHtml(text: string): string {
  return text.replace(/[&<>"']/g, (ch) => ESCAPES[ch]);
}

/** Heading anchors follow the GitHub style so `[[Note#Heading]]` maps to a native `#heading` anchor. */
export function slugify(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/\s+/g, '-');
}

function stripFrontmatter(source: string): { body: string; properties: [string, string][] } {
  const match = /^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(source);
  if (!match) return { body: source, properties: [] };
  // Only the flat `key: value` and `key:\n  - item` shapes the fixture uses are shown. Anything
  // else stays out of the view but is never altered, since the file is not written back.
  const properties: [string, string][] = [];
  let current: [string, string[]] | undefined;
  const flush = () => {
    if (current) properties.push([current[0], current[1].join(', ')]);
    current = undefined;
  };
  for (const line of match[1].split(/\r?\n/)) {
    const item = /^\s+-\s*(.*)$/.exec(line);
    if (item && current) {
      current[1].push(unquote(item[1]));
      continue;
    }
    const pair = /^([^\s:#][^:]*):\s*(.*)$/.exec(line);
    if (pair) {
      flush();
      current = [pair[1].trim(), pair[2] ? [unquote(pair[2])] : []];
    }
  }
  flush();
  return { body: source.slice(match[0].length), properties };
}

function unquote(value: string): string {
  const trimmed = value.trim();
  return /^(["']).*\1$/.test(trimmed) ? trimmed.slice(1, -1) : trimmed;
}

type WikiToken = Tokens.Generic & { target: string; heading: string; label: string; embed: boolean };

function createParser(notePath: string) {
  const folder = folderOf(notePath);
  const slugCounts = new Map<string, number>();

  const uniqueSlug = (text: string) => {
    const base = slugify(text) || 'section';
    const seen = slugCounts.get(base) ?? 0;
    slugCounts.set(base, seen + 1);
    return seen ? `${base}-${seen}` : base;
  };

  const wikilink: TokenizerAndRendererExtension = {
    name: 'wikilink',
    level: 'inline',
    start: (src) => src.match(/!?\[\[/)?.index,
    tokenizer(src) {
      const match = /^(!?)\[\[([^\]\n|#]*)(?:#([^\]\n|]*))?(?:\|([^\]\n]*))?\]\]/.exec(src);
      if (!match) return undefined;
      return {
        type: 'wikilink',
        raw: match[0],
        embed: match[1] === '!',
        target: match[2].trim(),
        heading: (match[3] ?? '').trim(),
        label: (match[4] ?? '').trim(),
      } satisfies WikiToken;
    },
    renderer(token) {
      const { target, heading, label, embed } = token as WikiToken;
      if (embed) {
        const url = resolveImage(target);
        if (url) {
          const alt = escapeHtml(label || target);
          return `<img src="${escapeHtml(url)}" alt="${alt}" loading="lazy" decoding="async">`;
        }
      }
      const text = escapeHtml(label || (heading && !target ? heading : target || heading));
      const anchor = heading ? `#${encodeURIComponent(slugify(heading))}` : '';
      if (!target) return `<a href="${anchor || '#'}">${text}</a>`;
      const path = resolveNote(target);
      if (!path) return `<span class="unresolved" title="Note not found">${text}</span>`;
      return `<a class="internal" href="${escapeHtml(noteHref(path) + anchor)}">${text}</a>`;
    },
  };

  const highlight: TokenizerAndRendererExtension = {
    name: 'highlight',
    level: 'inline',
    start: (src) => src.indexOf('==') >= 0 ? src.indexOf('==') : undefined,
    tokenizer(src) {
      const match = /^==(?=\S)([^\n]*?\S)==/.exec(src);
      if (!match) return undefined;
      return { type: 'highlight', raw: match[0], tokens: this.lexer.inlineTokens(match[1]) };
    },
    renderer(token) {
      return `<mark>${this.parser.parseInline(token.tokens ?? [])}</mark>`;
    },
  };

  // Math is shown as its TeX source. Typesetting would pull a large dependency into the
  // reader; tokenizing it here still keeps `_` and `*` inside formulas from turning into emphasis.
  const blockMath: TokenizerAndRendererExtension = {
    name: 'blockMath',
    level: 'block',
    start: (src) => src.match(/^ {0,3}\$\$/m)?.index,
    tokenizer(src) {
      const match = /^ {0,3}\$\$([\s\S]+?)\$\$[ \t]*(?:\n|$)/.exec(src);
      if (!match) return undefined;
      return { type: 'blockMath', raw: match[0], text: match[1].trim() };
    },
    renderer(token) {
      return `<pre class="math" tabindex="0" aria-label="Formula"><code>${escapeHtml(token.text)}</code></pre>\n`;
    },
  };

  const inlineMath: TokenizerAndRendererExtension = {
    name: 'inlineMath',
    level: 'inline',
    start: (src) => (src.indexOf('$') >= 0 ? src.indexOf('$') : undefined),
    tokenizer(src) {
      const match = /^\$\$([^$]+?)\$\$|^\$(?=\S)([^$\n]*?\S)\$(?!\d)/.exec(src);
      if (!match) return undefined;
      return { type: 'inlineMath', raw: match[0], text: match[1] ?? match[2] };
    },
    renderer(token) {
      return `<code class="math">${escapeHtml(token.text)}</code>`;
    },
  };

  const tag: TokenizerAndRendererExtension = {
    name: 'tag',
    level: 'inline',
    start(src) {
      const match = /(?:^|\s)#[\p{L}\p{N}_/-]*[\p{L}_/-]/u.exec(src);
      if (!match) return undefined;
      return match.index + match[0].indexOf('#');
    },
    tokenizer(src) {
      const match = /^#([\p{L}\p{N}_/-]*[\p{L}_/-][\p{L}\p{N}_/-]*)/u.exec(src);
      if (!match) return undefined;
      return { type: 'tag', raw: match[0], text: match[1] };
    },
    renderer(token) {
      return `<span class="tag">#${escapeHtml(token.text)}</span>`;
    },
  };

  const callout: TokenizerAndRendererExtension = {
    name: 'callout',
    level: 'block',
    start: (src) => src.match(/^ {0,3}> ?\[!/m)?.index,
    tokenizer(src) {
      const match = /^ {0,3}> ?\[!([\w-]+)\]([+-]?)[ \t]*([^\n]*)\n?((?: {0,3}>[^\n]*(?:\n|$))*)/.exec(src);
      if (!match) return undefined;
      const body = match[4].replace(/^ {0,3}> ?/gm, '');
      return {
        type: 'callout',
        raw: match[0],
        kind: match[1].toLowerCase(),
        fold: match[2],
        titleTokens: this.lexer.inlineTokens(match[3] || match[1].charAt(0).toUpperCase() + match[1].slice(1)),
        tokens: this.lexer.blockTokens(body),
      };
    },
    renderer(token) {
      const kind = escapeHtml(token.kind);
      const title = this.parser.parseInline(token.titleTokens);
      const body = this.parser.parse(token.tokens ?? []);
      if (token.fold) {
        const open = token.fold === '+' ? ' open' : '';
        return `<details class="callout" data-callout="${kind}"${open}><summary>${title}</summary><div class="callout-body">${body}</div></details>\n`;
      }
      return `<aside class="callout" data-callout="${kind}"><p class="callout-title">${title}</p><div class="callout-body">${body}</div></aside>\n`;
    },
  };

  const marked = new Marked(
    // Single newlines are line breaks, as in Obsidian's reading view with strict line breaks off.
    { gfm: true, breaks: true },
    markedFootnote({ description: 'Footnotes', backRefLabel: 'Back to reference {0}' }),
    {
      extensions: [blockMath, callout, wikilink, highlight, inlineMath, tag],
      renderer: {
        heading({ tokens, depth }) {
          const inner = this.parser.parseInline(tokens);
          const plain = this.parser.parseInline(tokens, this.parser.textRenderer);
          return `<h${depth} id="${escapeHtml(uniqueSlug(plain))}">${inner}</h${depth}>\n`;
        },
        link({ href, title, tokens }) {
          const inner = this.parser.parseInline(tokens);
          const titleAttr = title ? ` title="${escapeHtml(title)}"` : '';
          if (/^(?:https?:\/\/|mailto:)/i.test(href)) {
            return `<a href="${escapeHtml(href)}"${titleAttr} target="_blank" rel="noopener noreferrer">${inner}</a>`;
          }
          if (href.startsWith('#')) return `<a href="${escapeHtml(href)}"${titleAttr}>${inner}</a>`;
          const [rawPath, hash = ''] = href.split('#', 2);
          let decoded = rawPath;
          try {
            decoded = decodeURI(rawPath);
          } catch {
            // Keep the raw path when it is not valid percent-encoding.
          }
          const relative = folder ? `${folder}/${decoded}` : decoded;
          const path = resolveNote(normalize(relative)) ?? resolveNote(decoded);
          if (!path) return `<span class="unresolved" title="Note not found">${inner}</span>`;
          const anchor = hash ? `#${encodeURIComponent(slugify(decodeFragment(hash)))}` : '';
          return `<a class="internal" href="${escapeHtml(noteHref(path) + anchor)}"${titleAttr}>${inner}</a>`;
        },
        image({ href, title, text }) {
          const url = resolveImage(href);
          if (!url) return escapeHtml(text);
          const titleAttr = title ? ` title="${escapeHtml(title)}"` : '';
          return `<img src="${escapeHtml(url)}" alt="${escapeHtml(text)}"${titleAttr} loading="lazy" decoding="async">`;
        },
        code({ text, lang }) {
          const language = (lang ?? '').split(/\s/)[0];
          const label = language ? `Code: ${escapeHtml(language)}` : 'Code';
          const cls = language ? ` class="language-${escapeHtml(language)}"` : '';
          return `<pre tabindex="0" aria-label="${label}"><code${cls}>${escapeHtml(text.replace(/\n$/, ''))}</code></pre>\n`;
        },
        table(token) {
          const head = token.header
            .map((cell, i) => `<th${align(token.align[i])}>${this.parser.parseInline(cell.tokens)}</th>`)
            .join('');
          const rows = token.rows
            .map(
              (row) =>
                `<tr>${row.map((cell, i) => `<td${align(token.align[i])}>${this.parser.parseInline(cell.tokens)}</td>`).join('')}</tr>`,
            )
            .join('\n');
          return `<div class="table-scroll" tabindex="0" role="region" aria-label="Table"><table><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table></div>\n`;
        },
        // Raw HTML in notes is shown as text: the reader does not run markup from a vault.
        html({ text }) {
          return escapeHtml(text);
        },
      },
    },
  );
  return marked;
}

function decodeFragment(fragment: string): string {
  try {
    return decodeURIComponent(fragment);
  } catch {
    return fragment;
  }
}

function align(value: 'center' | 'left' | 'right' | null): string {
  return value ? ` style="text-align:${value}"` : '';
}

function normalize(path: string): string {
  const parts: string[] = [];
  for (const part of path.split('/')) {
    if (part === '..') parts.pop();
    else if (part && part !== '.') parts.push(part);
  }
  return parts.join('/');
}

export function renderNote(path: string, source: string): RenderedNote {
  const { body, properties } = stripFrontmatter(source);
  const html = createParser(path).parse(body, { async: false });
  return { html, leadingTitle: /^\s*#[ \t]+\S/.test(body), properties };
}
