// The Markdown renderer on synthetic notes: escaping, the bounded underline and frontmatter lists.
// Run with `npm test`.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { renderMarkdown, stripFrontmatter, type Links } from '../src/render.ts';

const links: Links = {
  folderOf: (path) => (path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : ''),
  resolveNote: (target) => (target === 'Other' || target === 'Other.md' ? 'Other.md' : undefined),
  resolveImage: () => undefined,
  noteHref: (path) => `?n=${encodeURIComponent(path)}`,
};
const html = (source: string) => renderMarkdown('Test.md', source, links).html.trim();

test('headings with numeric suffixes do not share anchors with repeated headings', () => {
  const ids = (source: string) => [...html(source).matchAll(/<h2 id="([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(ids('## Plan\n## Plan-1\n## Plan\n## Plan'), ['plan', 'plan-1', 'plan-2', 'plan-3']);
  assert.deepEqual(ids('## Plan\n## Plan\n## Plan-1'), ['plan', 'plan-1', 'plan-1-1']);
});

test('<u> renders as an underline, with Markdown inside it', () => {
  assert.equal(html('A <u>plain</u> word.'), '<p>A <u>plain</u> word.</p>');
  assert.equal(html('<u>Starts</u> the line.'), '<p><u>Starts</u> the line.</p>');
  assert.equal(html('<u>**bold** and [[Other]]</u>'), '<p><u><strong>bold</strong> and <a class="internal" href="?n=Other.md">Other</a></u></p>');
});

test('only the exact tag pair is an underline; any other HTML stays text', () => {
  assert.equal(html('<u class="x">styled</u>'), '<p>&lt;u class=&quot;x&quot;&gt;styled&lt;/u&gt;</p>');
  assert.equal(html('<u onclick="alert(1)">x</u>'), '<p>&lt;u onclick=&quot;alert(1)&quot;&gt;x&lt;/u&gt;</p>');
  assert.equal(html('<U>upper</U>'), '<p>&lt;U&gt;upper&lt;/U&gt;</p>');
  assert.equal(html('<u>never closed'), '<p>&lt;u&gt;never closed</p>');
  assert.equal(html('<u> spaced </u>'), '<p>&lt;u&gt; spaced &lt;/u&gt;</p>');
  // An underline does not span lines.
  assert.equal(html('<u>one\ntwo</u>'), '<p>&lt;u&gt;one<br>two&lt;/u&gt;</p>');
  // A tag alone on its line is an HTML block, still shown as text.
  assert.equal(html('<u>\ntext\n</u>'), '&lt;u&gt;\ntext\n&lt;/u&gt;');
});

test('HTML inside an underline is escaped, never run', () => {
  const out = html('<u><script>alert(1)</script> <img src=x onerror=alert(1)></u>');
  assert.equal(out, '<p><u>&lt;script&gt;alert(1)&lt;/script&gt; &lt;img src=x onerror=alert(1)&gt;</u></p>');
  assert.ok(!/<script|<img/.test(out));
});

test('raw HTML blocks and inline tags stay text', () => {
  assert.equal(html('<script>alert(1)</script>'), '&lt;script&gt;alert(1)&lt;/script&gt;');
  assert.equal(html('<div onclick="x">block</div>'), '&lt;div onclick=&quot;x&quot;&gt;block&lt;/div&gt;');
  assert.equal(html('a <b>bold</b> <iframe src="x"></iframe>'), '<p>a &lt;b&gt;bold&lt;/b&gt; &lt;iframe src=&quot;x&quot;&gt;&lt;/iframe&gt;</p>');
});

test('<u> inside code stays literal', () => {
  assert.equal(html('`<u>x</u>`'), '<p><code>&lt;u&gt;x&lt;/u&gt;</code></p>');
  assert.equal(html('a `<u>x</u>` b <u>y</u>'), '<p>a <code>&lt;u&gt;x&lt;/u&gt;</code> b <u>y</u></p>');
  assert.equal(html('```\n<u>x</u>\n```'), '<pre tabindex="0" aria-label="Code"><code>&lt;u&gt;x&lt;/u&gt;</code></pre>');
  assert.equal(html('    <u>indented</u>'), '<pre tabindex="0" aria-label="Code"><code>&lt;u&gt;indented&lt;/u&gt;</code></pre>');
});

test('the Markdown source is not changed by rendering', () => {
  const source = '---\ntags: [a]\n---\n<u>x</u> <script>y</script>\n';
  const copy = source.slice();
  renderMarkdown('Test.md', source, links);
  assert.equal(source, copy);
});

test('frontmatter keeps lists apart from scalars', () => {
  const { properties, body } = stripFrontmatter(
    [
      '---',
      'title: "A title, with a comma"',
      'tags:',
      '  - reading',
      "  - 'web/reader'",
      'aliases: [One, "Two, three"]',
      'empty:',
      'links: [[Other]]',
      'status: draft',
      '---',
      'Body',
    ].join('\n'),
  );
  assert.equal(body, 'Body');
  assert.deepEqual(properties, [
    { key: 'title', values: ['A title, with a comma'], list: false },
    { key: 'tags', values: ['reading', 'web/reader'], list: true },
    { key: 'aliases', values: ['One', 'Two, three'], list: true },
    { key: 'empty', values: [], list: false },
    // A wikilink is a value, not a flow list.
    { key: 'links', values: ['[[Other]]'], list: false },
    { key: 'status', values: ['draft'], list: false },
  ]);
});

test('a note without frontmatter has no properties', () => {
  assert.deepEqual(stripFrontmatter('# Title\n\ntext'), { body: '# Title\n\ntext', properties: [] });
});

test('flow lists: quoted items, empty lists, and lines that are not lists', () => {
  const { properties } = stripFrontmatter('---\na: []\nb: ["x" y]\nc: [ "p, q" , r ]\nd: [a, [b]]\n---\n');
  assert.deepEqual(properties, [
    { key: 'a', values: [], list: true },
    { key: 'b', values: ['["x" y]'], list: false },
    { key: 'c', values: ['p, q', 'r'], list: true },
    { key: 'd', values: ['[a, [b]]'], list: false },
  ]);
});

test('a long unclosed flow list is read in linear time', () => {
  const started = performance.now();
  const { properties } = stripFrontmatter(`---\nk: [${'a ,'.repeat(50_000)}${' '.repeat(50_000)}\n---\n`);
  assert.equal(properties[0].list, false);
  assert.ok(performance.now() - started < 500);
});

test('mermaid fences render Obsidian-style SVG cards with Diagram/Source toggle', () => {
  const flow = html('```mermaid\nflowchart LR\n  A[Start] --> B{Check}\n  B -->|Yes| C((Done))\n```');
  assert.match(flow, /class="mermaid-card" data-view="diagram"/);
  assert.match(flow, /<svg class="mg-svg"/);
  assert.match(flow, /data-mermaid-view="source"/);
  assert.match(flow, /Start/);
  assert.match(flow, /Yes/);

  const seq = html('```mermaid\nsequenceDiagram\n  participant U as User\n  participant M as Margen\n  U->>M: Open\n  Note over M: Gruvbox\n  M-->>U: Rendered\n```');
  assert.match(seq, /Sequence diagram/);
  assert.match(seq, /class="mg-actor"/);
  assert.match(seq, /class="mg-note"/);
  assert.equal((seq.match(/class="mg-actor"/g) ?? []).length, 2);

  const pie = html('```mermaid\npie title Share\n  "Notes" : 70\n  "PDF" : 30\n```');
  assert.match(pie, /Pie chart/);
  assert.match(pie, /70%/);
});

test('image embeds support Obsidian dimensions, captions, and lightbox metadata', () => {
  const mediaLinks: Links = {
    ...links,
    resolveImage: (target) => (target.endsWith('.png') ? `/assets/${target}` : undefined),
    resolvePdf: (target) => (target.endsWith('.pdf') ? `/assets/${target}` : undefined),
  };
  const sized = renderMarkdown('Test.md', '![[diagram.png|420x240]]', mediaLinks).html;
  assert.match(sized, /style="width:420px;height:240px"/);
  assert.match(sized, /data-lightbox-src="\/assets\/diagram\.png"/);
  assert.ok(!sized.includes('<figcaption>'));

  const captioned = renderMarkdown('Test.md', '![[diagram.png|Architecture overview]]', mediaLinks).html;
  assert.match(captioned, /<figcaption>Architecture overview<\/figcaption>/);

  const pdf = renderMarkdown('Test.md', '![[paper.pdf#page=2]]', mediaLinks).html;
  assert.match(pdf, /class="pdf-embed" data-adapted="true"/);
  assert.match(pdf, /p\. 2/);
  assert.match(pdf, /data-pdf-adapt/);
});
