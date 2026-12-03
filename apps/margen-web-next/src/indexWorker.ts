// Runs the desktop index (core-index, compiled to WebAssembly) off the UI thread. The worker is
// started only when a view first needs it: the quick switcher, search or backlinks. It then
// loads every note chunk once and answers queries from the same index the desktop app uses.
import init, { VaultIndex } from './index-wasm/margen_web_next_index';
import { loadNote, notePaths } from './vault';
import type { IndexRequest, IndexResponse } from './indexProtocol';

const LOAD_BATCH = 16;
let ready: Promise<VaultIndex> | undefined;

async function buildIndex(): Promise<VaultIndex> {
  await init();
  const index = new VaultIndex();
  try {
    for (let i = 0; i < notePaths.length; i += LOAD_BATCH) {
      const paths = notePaths.slice(i, i + LOAD_BATCH);
      const sources = await Promise.all(paths.map(loadNote));
      for (const [offset, path] of paths.entries()) index.add(path, sources[offset]);
    }
    return index;
  } catch (error) {
    index.free();
    throw error;
  }
}

function getIndex(): Promise<VaultIndex> {
  if (!ready) {
    ready = buildIndex();
    // Prewarming can fail before there is a request. Let the next request retry.
    void ready.catch(() => { ready = undefined; });
  }
  return ready;
}

void getIndex();

self.onmessage = async (event: MessageEvent<IndexRequest>) => {
  const request = event.data;
  let response: IndexResponse;
  try {
    const index = await getIndex();
    switch (request.kind) {
      case 'quick':
        response = { id: request.id, kind: 'quick', rows: JSON.parse(index.quick(request.query, request.limit)) };
        break;
      case 'backlinks':
        response = { id: request.id, kind: 'backlinks', rows: JSON.parse(index.backlinks(request.path)) };
        break;
      case 'search':
        response = { id: request.id, kind: 'search', result: JSON.parse(index.search(request.query, request.limit)) };
        break;
    }
  } catch (error) {
    response = { id: request.id, kind: 'error', message: String(error) };
  }
  self.postMessage(response);
};
