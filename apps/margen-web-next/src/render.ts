// The Markdown renderer. It takes the vault lookups as arguments and imports nothing that needs
// the bundler, so `node --test` runs it on synthetic notes (tests/render.test.ts).
import { Marked, type Tokens, type TokenizerAndRendererExtension } from 'marked';
import markedFootnote from 'marked-footnote';
import { renderMermaidSvg } from './mermaid.ts';

/** A frontmatter property: a scalar keeps one value, a YAML list keeps each item. */
export type Property = { key: string; values: string[]; list: boolean };

export type RenderedNote = {
  html: string;
  /** The first heading when the note opens with an `# H1`, so the view does not repeat a title. */
  leadingTitle: boolean;
  properties: Property[];
};

/** How a note's links and embeds resolve; the reader passes the bundled vault's lookups. */
export type Links = {
  folderOf: (path: string) => string;
  resolveNote: (target: string) => string | undefined;
  resolveImage: (target: string) => string | undefined;
  resolvePdf?: (target: string) => string | undefined;
  noteHref: (path: string) => string;
};

function parseImagePipe(raw: string, fileName: string): { width?: number; height?: number; caption?: string } {
  const trimmed = raw.trim();
  if (!trimmed) return {};
  const dim = /^(\d+(?:\.\d+)?)(?:\s*[xX]\s*(\d+(?:\.\d+)?))?$/.exec(trimmed);
  if (dim) {
    const width = Number(dim[1]);
    const height = dim[2] ? Number(dim[2]) : undefined;
    if (width >= 1) return { width, height: height && height >= 1 ? height : undefined };
  }
  if (trimmed.toLowerCase() === fileName.toLowerCase()) return {};
  return { caption: trimmed };
}

function renderImageFigure(url: string, target: string, rawPipe: string, title?: string | null): string {
  const fileName = target.slice(target.lastIndexOf('/') + 1);
  const { width, height, caption } = parseImagePipe(rawPipe, fileName);
  const alt = escapeHtml(caption || fileName);
  const titleAttr = title ? ` title="${escapeHtml(title)}"` : '';
  const styleParts: string[] = [];
  if (width) styleParts.push(`width:${width}px`);
  if (height) styleParts.push(`height:${height}px`);
  const styleAttr = styleParts.length ? ` style="${styleParts.join(';')}"` : '';
  const captionAttr = caption ? ` data-lightbox-caption="${escapeHtml(caption)}"` : '';
  const figcap = caption ? `<figcaption>${escapeHtml(caption)}</figcaption>` : '';
  return `<figure class="image-embed"><button type="button" class="image-trigger" data-lightbox-src="${escapeHtml(url)}" data-lightbox-name="${escapeHtml(fileName)}"${captionAttr} aria-label="Zoom ${alt}"><img src="${escapeHtml(url)}" alt="${alt}"${titleAttr}${styleAttr} loading="lazy" decoding="async"></button>${figcap}</figure>`;
}

function renderPdfCard(url: string, target: string, heading: string): string {
  const fileName = target.slice(target.lastIndexOf('/') + 1);
  const pageMatch = /^page\s*=\s*(\d+)$/i.exec(heading.trim());
  const page = pageMatch ? Number(pageMatch[1]) : undefined;
  const pageHash = page ? `#page=${page}&toolbar=0` : '#toolbar=0';
  const pageBadge = page ? `<span class="pdf-page-badge">p. ${page}</span>` : '';
  return (
    `<figure class="pdf-embed" data-adapted="true">` +
    `<div class="pdf-embed-head">` +
    `<span class="pdf-badge" aria-hidden="true">PDF</span>` +
    `<span class="pdf-name">${escapeHtml(fileName)}</span>` +
    pageBadge +
    `<button type="button" class="pdf-adapt-btn" data-pdf-adapt aria-pressed="true" title="Adapt to theme">Theme</button>` +
    `<a class="pdf-open-link" href="${escapeHtml(url)}" target="_blank" rel="noopener noreferrer">Open</a>` +
    `</div>` +
    `<div class="pdf-stage"><iframe class="pdf-frame" src="${escapeHtml(url + pageHash)}" title="${escapeHtml(fileName)}" loading="lazy"></iframe></div>` +
    `</figure>`
  );
}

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

/**
 * The items of a one-line flow list, `[a, "b, c"]`: plain or quoted items without nested
 * brackets. Anything else returns null and stays a scalar. One pass, so a long line stays cheap.
 */
function flowList(raw: string): string[] | null {
  if (raw.length < 2 || raw[0] !== '[' || raw[raw.length - 1] !== ']') return null;
  const end = raw.length - 1;
  const items: string[] = [];
  let item = '';
  let quoted = false;
  for (let i = 1; i < end; i += 1) {
    const ch = raw[i];
    if (ch === ',') {
      items.push(quoted ? item : item.trim());
      item = '';
      quoted = false;
    } else if (quoted) {
      // Only spaces may follow a quoted item before the next comma.
      if (ch !== ' ' && ch !== '\t') return null;
    } else if (ch === '"' || ch === "'") {
      const close = raw.indexOf(ch, i + 1);
      if (item.trim() || close < 0 || close >= end) return null;
      item = raw.slice(i + 1, close);
      quoted = true;
      i = close;
    } else if (ch === '[' || ch === ']') {
      return null;
    } else {
      item += ch;
    }
  }
  items.push(quoted ? item : item.trim());
  return items.filter(Boolean);
}

export function stripFrontmatter(source: string): { body: string; properties: Property[] } {
  const match = /^---\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(source);
  if (!match) return { body: source, properties: [] };
  // Only the flat `key: value`, `key: [a, b]` and `key:\n  - item` shapes are shown. Anything
  // else stays out of the view but is never altered, since the file is not written back.
  const properties: Property[] = [];
  let current: Property | undefined;
  const flush = () => {
    if (current) properties.push(current);
    current = undefined;
  };
  for (const line of match[1].split(/\r?\n/)) {
    const item = /^\s+-\s*(.*)$/.exec(line);
    if (item && current && (current.list || !current.values.length)) {
      current.list = true;
      const value = unquote(item[1]);
      if (value) current.values.push(value);
      continue;
    }
    const pair = /^([^\s:#][^:]*):\s*(.*)$/.exec(line);
    if (pair) {
      flush();
      const raw = pair[2].trim();
      const flow = flowList(raw);
      current = flow
        ? { key: pair[1].trim(), values: flow, list: true }
        : { key: pair[1].trim(), values: raw ? [unquote(raw)] : [], list: false };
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

/**
 * `<u>text</u>`, the underline Obsidian reads from HTML, as a bounded inline token: the exact
 * lowercase tags with no attributes, closed on the same line. The renderer writes its own tags and
 * escapes everything else, so any other raw HTML, including `<u>` with attributes, stays text.
 */
export const underline: TokenizerAndRendererExtension = {
  name: 'underline',
  level: 'inline',
  start: (src) => (src.indexOf('<u>') >= 0 ? src.indexOf('<u>') : undefined),
  tokenizer(src) {
    const match = /^<u>(?=\S)([^\n]*?\S)<\/u>/.exec(src);
    if (!match) return undefined;
    return { type: 'underline', raw: match[0], tokens: this.lexer.inlineTokens(match[1]) };
  },
  renderer(token) {
    return `<u>${this.parser.parseInline(token.tokens ?? [])}</u>`;
  },
};

function createParser(notePath: string, { folderOf, resolveNote, resolveImage, resolvePdf, noteHref }: Links) {
  const folder = folderOf(notePath);
  // Every assigned slug is a key, including generated ones. The value tracks the next suffix.
  const slugs = new Map<string, number>();

  const uniqueSlug = (text: string) => {
    const base = slugify(text) || 'section';
    const next = slugs.get(base);
    if (next === undefined) {
      slugs.set(base, 1);
      return base;
    }
    let suffix = next;
    let candidate = `${base}-${suffix}`;
    while (slugs.has(candidate)) candidate = `${base}-${++suffix}`;
    slugs.set(base, suffix + 1);
    slugs.set(candidate, 1);
    return candidate;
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
          return renderImageFigure(url, target, label);
        }
        if (/\.pdf$/i.test(target) && resolvePdf) {
          const pdfUrl = resolvePdf(target);
          if (pdfUrl) return renderPdfCard(pdfUrl, target, heading);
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
      extensions: [blockMath, callout, wikilink, highlight, underline, inlineMath, tag],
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
          return renderImageFigure(url, href, text, title);
        },
        code({ text, lang }) {
          const language = (lang ?? '').split(/\s/)[0];
          const trimmed = text.replace(/\n$/, '');
          if (language.toLowerCase() === 'mermaid') {
            const rendered = renderMermaidSvg(trimmed);
            if (rendered) {
              return (
                `<div class="mermaid-card" data-view="diagram">` +
                `<div class="mermaid-head">` +
                `<span class="mermaid-tag">Mermaid</span>` +
                `<span class="mermaid-kind">${escapeHtml(rendered.kind)}</span>` +
                `<div class="mermaid-toggle" role="tablist" aria-label="Mermaid view">` +
                `<button type="button" class="mermaid-tab" data-mermaid-view="diagram" aria-selected="true">Diagram</button>` +
                `<button type="button" class="mermaid-tab" data-mermaid-view="source" aria-selected="false">Source</button>` +
                `</div></div>` +
                `<div class="mermaid-stage">${rendered.svg}</div>` +
                `<pre class="mermaid-source" tabindex="0" aria-label="Code: mermaid"><code class="language-mermaid">${escapeHtml(trimmed)}</code></pre>` +
                `</div>\n`
              );
            }
          }
          const label = language ? `Code: ${escapeHtml(language)}` : 'Code';
          const cls = language ? ` class="language-${escapeHtml(language)}"` : '';
          return `<pre tabindex="0" aria-label="${label}"><code${cls}>${escapeHtml(trimmed)}</code></pre>\n`;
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

export function renderMarkdown(path: string, source: string, links: Links): RenderedNote {
  const { body, properties } = stripFrontmatter(source);
  const html = createParser(path, links).parse(body, { async: false });
  return { html, leadingTitle: /^\s*#[ \t]+\S/.test(body), properties };
}
