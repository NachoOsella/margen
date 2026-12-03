import type { BacklinkRow, IndexRequest, IndexResponse, QuickRow, SearchResult } from './indexProtocol';

// Distributive Omit, so each request kind keeps its own fields.
type Request = IndexRequest extends infer R ? (R extends IndexRequest ? Omit<R, 'id'> : never) : never;

let worker: Worker | null = null;
let nextId = 1;
// Set once the worker has answered a request, which it does only after building the index.
let warm = false;
const pending = new Map<number, { resolve: (value: IndexResponse) => void; reject: (error: Error) => void }>();

function start(): Worker {
  if (worker) return worker;
  worker = new Worker(new URL('./indexWorker.ts', import.meta.url), { type: 'module' });
  worker.onmessage = (event: MessageEvent<IndexResponse>) => {
    const entry = pending.get(event.data.id);
    if (!entry) return;
    pending.delete(event.data.id);
    if (event.data.kind === 'error') entry.reject(new Error(event.data.message));
    else {
      warm = true;
      entry.resolve(event.data);
    }
  };
  worker.onerror = (event) => {
    // A worker that fails to start rejects everything waiting, and the next request starts over.
    for (const entry of pending.values()) entry.reject(new Error(event.message || 'The index could not start.'));
    pending.clear();
    worker?.terminate();
    worker = null;
    warm = false;
  };
  return worker;
}

function ask(request: Request): Promise<IndexResponse> {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    start().postMessage({ ...request, id } as IndexRequest);
    pending.set(id, { resolve, reject });
  });
}

/** `Index::quick_switch`: notes by title, alias or path, best first. */
export async function quickSwitch(query: string, limit: number): Promise<QuickRow[]> {
  const response = await ask({ kind: 'quick', query, limit });
  return response.kind === 'quick' ? response.rows : [];
}

/** `Index::backlinks`: every link to `path`, ordered by source and position. */
export async function backlinks(path: string): Promise<BacklinkRow[]> {
  const response = await ask({ kind: 'backlinks', path });
  return response.kind === 'backlinks' ? response.rows : [];
}

/** `Index::search`, with the desktop's query syntax. */
export async function search(query: string, limit: number): Promise<SearchResult> {
  const response = await ask({ kind: 'search', query, limit });
  return response.kind === 'search' ? response.result : { status: 'ok', hits: [] };
}

/** Whether the index is built, so a request answers in a few milliseconds. */
export function indexWarm(): boolean {
  return warm;
}

/** Starts the worker ahead of a likely request, such as a pointer resting on a trigger. */
export function warmIndex(): void {
  try {
    start();
  } catch {
    // The actual request will surface a worker startup failure in its view.
  }
}
