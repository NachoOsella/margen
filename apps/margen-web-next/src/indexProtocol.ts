// Messages between the UI and the index worker. Results mirror core-index types; text ranges are
// UTF-16 offsets so they slice JavaScript strings directly.

export type QuickRow = { path: string; title: string };

export type BacklinkRow = {
  source: string;
  line: number;
  context: string;
  highlight: [number, number];
  /** The link is in the frontmatter, shown as a property rather than in the text. */
  property: boolean;
};

export type SearchSnippet = { line: number; text: string; ranges: [number, number][] };
export type SearchHit = { path: string; title: string; snippets: SearchSnippet[] };
export type SearchResult = { status: 'ok'; hits: SearchHit[] } | { status: 'invalid'; message: string };

export type IndexRequest =
  | { id: number; kind: 'quick'; query: string; limit: number }
  | { id: number; kind: 'backlinks'; path: string }
  | { id: number; kind: 'search'; query: string; limit: number };

export type IndexResponse =
  | { id: number; kind: 'quick'; rows: QuickRow[] }
  | { id: number; kind: 'backlinks'; rows: BacklinkRow[] }
  | { id: number; kind: 'search'; result: SearchResult }
  | { id: number; kind: 'error'; message: string };
