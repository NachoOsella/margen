// Regression tests for the reader's pure text helpers. Run with `npm test` (Node 22.18 or newer,
// which strips TypeScript types without a build step).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { backlinkParts, clipSnippet, pickBlock, plainInline, readableSnippet } from '../src/text.ts';

const marked = (text: string, ranges: [number, number][]) => ranges.map(([s, e]) => text.slice(s, e));

test('a snippet keeps its match within the lead, with offsets that still slice it', () => {
  const text = `${'word '.repeat(40)}plain Markdown, so the vault stays readable`;
  const start = text.indexOf('Markdown');
  const clipped = clipSnippet(text, [[start, start + 8]]);
  assert.ok(clipped.text.startsWith('...'));
  assert.ok(clipped.ranges[0][0] <= 32 + 3);
  assert.deepEqual(marked(clipped.text, clipped.ranges), ['Markdown']);
});

test('a short lead leaves the snippet as it is', () => {
  const text = 'Every file is plain Markdown';
  assert.deepEqual(clipSnippet(text, [[20, 28]]), { text, ranges: [[20, 28]] });
});

test('clipping never splits a surrogate pair or an accent from its letter', () => {
  const text = `${'\u{1D11E}'.repeat(30)}match`;
  const start = text.indexOf('match');
  const clipped = clipSnippet(text, [[start, start + 5]], 9);
  assert.equal(marked(clipped.text, clipped.ranges)[0], 'match');
  assert.ok(clipped.text.isWellFormed());
  const decomposed = `${'a'.repeat(40)}e\u0301\u0301 target`;
  const at = decomposed.indexOf('target');
  const cut = clipSnippet(decomposed, [[at, at + 6]], 9);
  assert.ok(!/^\.\.\.\p{M}/u.test(cut.text));
  assert.equal(marked(cut.text, cut.ranges)[0], 'target');
});

test('ranges before the cut are dropped and later ones shift with the text', () => {
  const text = `${'x'.repeat(50)} alpha ${'y'.repeat(10)} beta`;
  const a = text.indexOf('alpha');
  const b = text.indexOf('beta');
  const clipped = clipSnippet(text, [[a, a + 5], [b, b + 4]], 10);
  assert.deepEqual(marked(clipped.text, clipped.ranges), ['alpha', 'beta']);
});

test('a search hit lands on the block that shares its line, not the first with the word', () => {
  const blocks = [
    'The trade was slow in the first year.',
    'angle The generation of note apps traded privacy. In 2026 that trade is no longer necessary.',
  ];
  const context = 'angle: The generation of note apps traded privacy. In 2026 that trade is no longer necessary.';
  assert.equal(pickBlock(blocks, 'trade', context), 1);
  assert.equal(pickBlock(blocks, 'trade'), 0);
  assert.equal(pickBlock(blocks, 'absent', context), -1);
});

test('backlink context reads as text and keeps the link as its label', () => {
  assert.deepEqual(
    backlinkParts('| 2026-08-01 | Archived [[two]] | rows removed from [[active-projects]] |', [52, 71], false),
    ['2026-08-01 · Archived two · rows removed from ', 'active-projects', ''],
  );
  assert.deepEqual(backlinkParts('  - "[[Pitches]]"', [5, 16], true), ['', 'Pitches', '']);
  assert.deepEqual(backlinkParts('- Link the note from [[index/active-projects|the active list]]', [21, 62], false), [
    'Link the note from ',
    'the active list',
    '',
  ]);
  assert.equal(plainInline('**bold** and `code` and [label](https://x.test)'), 'bold and code and label');
});

test('a search snippet reads as text and keeps its match', () => {
  const text = '- The ~~old~~ **frontmatter** is the `source` of [[Notes/Truth|truth]]';
  const start = text.indexOf('frontmatter');
  const readable = readableSnippet(text, [[start, start + 11]]);
  assert.equal(readable.text, 'The old frontmatter is the source of truth');
  assert.deepEqual(marked(readable.text, readable.ranges), ['frontmatter']);
});

test('a snippet range inside a heading marker or past the end is clamped', () => {
  const text = '## Frontmatter keys';
  const readable = readableSnippet(text, [[3, 14], [40, 50]]);
  assert.equal(readable.text, 'Frontmatter keys');
  assert.deepEqual(marked(readable.text, readable.ranges), ['Frontmatter']);
});

test('a tight lead keeps the match near the start of a one-line snippet', () => {
  const text = `${'Markdown is the source of truth and '.repeat(3)}frontmatter holds the properties`;
  const start = text.indexOf('frontmatter');
  const clipped = clipSnippet(text, [[start, start + 11]], 14);
  assert.ok(clipped.ranges[0][0] <= 14 + 3, `match at ${clipped.ranges[0][0]}`);
  assert.deepEqual(marked(clipped.text, clipped.ranges), ['frontmatter']);
});
