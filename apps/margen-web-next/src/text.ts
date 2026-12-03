// Pure text helpers for search snippets, landing on a match and backlink context. They take
// UTF-16 offsets, as the index worker reports them, and never import from the DOM or the vault, so
// `node --test` can run them directly.

export type Range16 = [number, number];

const ELLIPSIS = '...';

/**
 * Keeps at most `lead` characters before the first highlighted range, so a clamped snippet always
 * shows its match. The cut moves forward to a word start when one is near, and never splits a
 * surrogate pair or leaves a combining mark without its base letter.
 */
export function clipSnippet(text: string, ranges: Range16[], lead = 32): { text: string; ranges: Range16[] } {
  const first = ranges[0]?.[0];
  if (first === undefined || first <= lead + ELLIPSIS.length) return { text, ranges };
  let cut = first - lead;
  const gap = text.slice(cut, first).search(/\s\S/);
  if (gap >= 0 && gap < lead / 2) cut += gap + 1;
  const code = text.charCodeAt(cut);
  if (code >= 0xdc00 && code <= 0xdfff) cut += 1;
  while (cut < first && /\p{M}/u.test(text[cut])) cut += 1;
  const shift = ELLIPSIS.length - cut;
  return {
    text: ELLIPSIS + text.slice(cut),
    ranges: ranges.filter(([, end]) => end > cut).map(([start, end]) => [Math.max(start, cut) + shift, end + shift]),
  };
}

function words(text: string): Set<string> {
  return new Set(text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []);
}

/**
 * Picks the block a search hit should land on: only blocks that hold the matched text are
 * candidates; among them, the one sharing the most words with the snippet's line wins, and the
 * first one in reading order on a tie. Returns -1 when no block holds the match.
 */
export function pickBlock(blocks: string[], match: string, context = '', others: string[] = []): number {
  const needle = match.toLowerCase();
  if (!needle) return -1;
  const near = words(context);
  const extra = others.map((other) => other.toLowerCase()).filter((other) => other && other !== needle);
  let best = -1;
  let bestScore = -1;
  blocks.forEach((block, i) => {
    const lower = block.toLowerCase();
    if (!lower.includes(needle)) return;
    let score = 0;
    for (const word of words(lower)) if (near.has(word)) score += 1;
    for (const other of extra) if (lower.includes(other)) score += 2;
    if (score > bestScore) {
      best = i;
      bestScore = score;
    }
  });
  return best;
}

/** The context is the Markdown line; list, task, quote and heading markers are dropped for reading. */
export function trimMarkers(text: string): [string, number] {
  const marker = /^(?:\s*(?:[-*+]|\d+[.)])\s+(?:\[.\]\s+)?|\s*>\s*|\s*#{1,6}\s+)/.exec(text);
  return marker ? [text.slice(marker[0].length), marker[0].length] : [text, 0];
}

/** A wikilink reads as its label, or the note name it points to, the way it renders. */
export function linkLabel(raw: string): string {
  const match = /^!?\[\[([^\]|]*)(?:\|([^\]]*))?\]\]$/.exec(raw);
  if (!match) return raw;
  return (match[2] ?? match[1].replace(/#.*$/, '').replace(/^.*\//, '')).trim() || raw;
}

/**
 * Markdown source shown as reading text: wikilinks and links as their labels, emphasis, code and
 * highlight markers dropped, table pipes as separators. It runs on each side of a highlighted link
 * separately, so the link's own range never moves.
 */
export function plainInline(text: string): string {
  return text
    .replace(/!?\[\[([^\]\n]*)\]\]/g, (raw) => linkLabel(raw))
    .replace(/!?\[([^\]\n]*)\]\([^)\n]*\)/g, '$1')
    .replace(/(\*\*|__|~~|==|`)/g, '')
    .replace(/(^|\s)\*(?=\S)|(?<=\S)\*(?=\s|$)/g, '$1')
    .replace(/\s*\|\s*/g, ' · ');
}

/**
 * A search snippet as reading text, the way backlinks show their line: list, quote and heading
 * markers dropped and the text around each match cleaned with `plainInline`. The matched text is
 * kept as it is and its offsets move with the cleaned text, so the highlight still slices it.
 */
export function readableSnippet(text: string, ranges: Range16[]): { text: string; ranges: Range16[] } {
  const [body, cut] = trimMarkers(text);
  const clean = (part: string) => plainInline(part).replace(/\[\[|\]\]/g, '');
  let out = '';
  let at = 0;
  const moved: Range16[] = [];
  for (const [rawStart, rawEnd] of ranges) {
    const start = Math.max(rawStart - cut, at);
    const end = Math.min(rawEnd - cut, body.length);
    if (end <= start) continue;
    out += clean(body.slice(at, start));
    moved.push([out.length, out.length + end - start]);
    out += body.slice(start, end);
    at = end;
  }
  out += clean(body.slice(at));
  return { text: out, ranges: moved };
}

/**
 * A backlink's line as three readable parts: before the link, the link's label and after it.
 * Table rows lose their outer pipes, frontmatter values their quotes.
 */
export function backlinkParts(line: string, highlight: Range16, property: boolean): [string, string, string] {
  let [context, cut] = trimMarkers(line);
  let start = Math.max(0, highlight[0] - cut);
  let end = Math.max(start, highlight[1] - cut);
  // Outer table pipes and surrounding quotes only frame the line.
  const lead = /^\s*\|?\s*["']?/.exec(context)?.[0].length ?? 0;
  if (lead && lead <= start) {
    context = context.slice(lead);
    start -= lead;
    end -= lead;
  }
  const tail = /\s*["']?\s*\|?\s*$/.exec(context.slice(end))?.[0].length ?? 0;
  if (tail) context = context.slice(0, context.length - tail);
  let before = plainInline(context.slice(0, start));
  const after = plainInline(context.slice(end));
  if (property) before = before.replace(/^([^:]+):\s*$/, '$1: ');
  return [before.replace(/^\s*·\s*/, ''), linkLabel(context.slice(start, end)), after.replace(/\s*·\s*$/, '')];
}
