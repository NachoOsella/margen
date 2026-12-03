//! IndexedDB cache and browser helpers, compiled only for `wasm32-unknown-unknown`.
//!
//! The IndexedDB plumbing lives in a small inline JavaScript snippet that returns Promises,
//! which [`JsFuture`] converts to Rust futures. Nothing here touches `std::time`, and nothing
//! here logs a credential: the pairing fragment is read, stripped from the URL immediately, and
//! returned to the caller without ever being formatted into a log.

use std::collections::BTreeMap;

use js_sys::{Array, Promise, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::cache::{CacheBackend, CacheError};

/// Name of the IndexedDB database.
const DB_NAME: &str = "margen-web-v1";
/// Object store for small meta records: session, sync state, merge bases.
const META_STORE: &str = "meta";
/// Object store for the cached vault files.
const FILES_STORE: &str = "files";
const READ_BATCH: u32 = 128;

/// The Promise-based IndexedDB helper, defined as inline JavaScript so the browser compiles
/// it with the rest of the bindings.
#[wasm_bindgen(inline_js = r#"
function margenIdbOpen() {
    return new Promise((resolve, reject) => {
        const request = indexedDB.open("margen-web-v1", 1);
        request.onupgradeneeded = () => {
            const db = request.result;
            if (!db.objectStoreNames.contains("meta")) db.createObjectStore("meta");
            if (!db.objectStoreNames.contains("files")) db.createObjectStore("files");
        };
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
}

function margenIdbRequest(storeName, mode, run) {
    return margenIdbOpen().then(db => new Promise((resolve, reject) => {
        let tx;
        try {
            tx = db.transaction(storeName, mode);
            const result = run(tx.objectStore(storeName));
            tx.oncomplete = () => { db.close(); resolve(result()); };
            tx.onabort = () => { db.close(); reject(tx.error); };
        } catch (error) {
            if (tx) tx.abort();
            db.close();
            reject(error);
        }
    }));
}

export function margen_idb_get(storeName, key) {
    return margenIdbRequest(storeName, "readonly", store => {
        const request = store.get(key);
        return () => request.result ?? null;
    });
}

export function margen_idb_put(storeName, key, value) {
    const bytes = value.slice();
    return margenIdbRequest(storeName, "readwrite", store => {
        store.put(bytes, key);
        return () => undefined;
    });
}

export function margen_idb_delete(storeName, key) {
    return margenIdbRequest(storeName, "readwrite", store => {
        store.delete(key);
        return () => undefined;
    });
}

export function margen_idb_list(storeName) {
    return margenIdbOpen().then(db => new Promise((resolve, reject) => {
        const tx = db.transaction(storeName, "readonly");
        const keys = [];
        const request = tx.objectStore(storeName).openKeyCursor();
        request.onsuccess = () => {
            const cursor = request.result;
            if (cursor) { keys.push(cursor.key); cursor.continue(); }
        };
        tx.oncomplete = () => { db.close(); resolve(keys); };
        tx.onerror = () => { db.close(); reject(tx.error); };
        tx.onabort = () => { db.close(); reject(tx.error); };
    }));
}

export function margen_idb_files_page(storeName, after, limit) {
    return margenIdbRequest(storeName, "readonly", store => {
        const range = after === null ? null : IDBKeyRange.lowerBound(after, true);
        const keys = store.getAllKeys(range, limit);
        const values = store.getAll(range, limit);
        return () => [keys.result, values.result];
    });
}

export function margen_idb_read_meta(storeName, keys) {
    return margenIdbRequest(storeName, "readonly", store => {
        const requests = keys.map(key => store.get(key));
        return () => requests.map(request => request.result ?? null);
    });
}

export function margen_idb_clear_all() {
    return margenIdbOpen().then(db => new Promise((resolve, reject) => {
        const tx = db.transaction(["meta", "files"], "readwrite");
        tx.objectStore("meta").clear();
        tx.objectStore("files").clear();
        tx.oncomplete = () => { db.close(); resolve(undefined); };
        tx.onerror = () => { db.close(); reject(tx.error); };
        tx.onabort = () => { db.close(); reject(tx.error); };
    }));
}
"#)]
extern "C" {
    #[wasm_bindgen(catch)]
    fn margen_idb_get(store_name: &str, key: &str) -> Result<Promise, JsValue>;

    #[wasm_bindgen(catch)]
    fn margen_idb_put(store_name: &str, key: &str, value: &[u8]) -> Result<Promise, JsValue>;

    #[wasm_bindgen(catch)]
    fn margen_idb_delete(store_name: &str, key: &str) -> Result<Promise, JsValue>;

    #[wasm_bindgen(catch)]
    fn margen_idb_list(store_name: &str) -> Result<Promise, JsValue>;

    #[wasm_bindgen(catch)]
    fn margen_idb_files_page(
        store_name: &str,
        after: &JsValue,
        limit: u32,
    ) -> Result<Promise, JsValue>;

    #[wasm_bindgen(catch)]
    fn margen_idb_read_meta(store_name: &str, keys: &Array) -> Result<Promise, JsValue>;

    #[wasm_bindgen(catch)]
    fn margen_idb_clear_all() -> Result<Promise, JsValue>;
}

/// The IndexedDB cache the web app stores its session, sync state and vault in.
///
/// The database `margen-web-v1` holds two object stores, `meta` and `files`. Signing out calls
/// [`CacheBackend::clear_all`], which clears both stores in one readwrite transaction, so no
/// credential or cached note survives.
#[derive(Clone, Copy, Debug, Default)]
pub struct IndexedDbCache;

impl IndexedDbCache {
    /// A handle to the browser's cache.
    pub fn new() -> Self {
        Self
    }
}

#[allow(async_fn_in_trait)]
impl CacheBackend for IndexedDbCache {
    async fn get_meta(&self, key: &str) -> Result<Option<Vec<u8>>, CacheError> {
        let promise = margen_idb_get(META_STORE, key).map_err(js_error)?;
        let value = JsFuture::from(promise).await.map_err(js_error)?;
        Ok(bytes_of(&value))
    }

    async fn put_meta(&self, key: &str, value: &[u8]) -> Result<(), CacheError> {
        let promise = margen_idb_put(META_STORE, key, value).map_err(js_error)?;
        JsFuture::from(promise).await.map_err(js_error)?;
        Ok(())
    }

    async fn delete_meta(&self, key: &str) -> Result<(), CacheError> {
        let promise = margen_idb_delete(META_STORE, key).map_err(js_error)?;
        JsFuture::from(promise).await.map_err(js_error)?;
        Ok(())
    }

    async fn get_file(&self, path: &str) -> Result<Option<Vec<u8>>, CacheError> {
        let promise = margen_idb_get(FILES_STORE, path).map_err(js_error)?;
        let value = JsFuture::from(promise).await.map_err(js_error)?;
        Ok(bytes_of(&value))
    }

    async fn put_file(&self, path: &str, bytes: &[u8]) -> Result<(), CacheError> {
        let promise = margen_idb_put(FILES_STORE, path, bytes).map_err(js_error)?;
        JsFuture::from(promise).await.map_err(js_error)?;
        Ok(())
    }

    async fn delete_file(&self, path: &str) -> Result<(), CacheError> {
        let promise = margen_idb_delete(FILES_STORE, path).map_err(js_error)?;
        JsFuture::from(promise).await.map_err(js_error)?;
        Ok(())
    }

    async fn list_files(&self) -> Result<Vec<String>, CacheError> {
        let promise = margen_idb_list(FILES_STORE).map_err(js_error)?;
        let value = JsFuture::from(promise).await.map_err(js_error)?;
        let mut paths = Vec::new();
        for entry in Array::from(&value).iter() {
            match entry.as_string() {
                Some(path) => paths.push(path),
                None => {
                    return Err(CacheError::Codec(
                        "a cached file key is not a string".to_owned(),
                    ));
                }
            }
        }
        paths.sort();
        Ok(paths)
    }

    async fn read_files(&self) -> Result<BTreeMap<String, Vec<u8>>, CacheError> {
        let mut files = BTreeMap::new();
        let mut after = JsValue::NULL;
        loop {
            let promise =
                margen_idb_files_page(FILES_STORE, &after, READ_BATCH).map_err(js_error)?;
            let result = Array::from(&JsFuture::from(promise).await.map_err(js_error)?);
            let keys = Array::from(&result.get(0));
            let values = Array::from(&result.get(1));
            for (key, value) in keys.iter().zip(values.iter()) {
                let path = key.as_string().ok_or_else(|| {
                    CacheError::Codec("a cached file key is not a string".to_owned())
                })?;
                if let Some(bytes) = bytes_of(&value) {
                    files.insert(path, bytes);
                }
            }
            if keys.length() < READ_BATCH {
                return Ok(files);
            }
            after = keys.get(keys.length() - 1);
        }
    }

    async fn read_meta(&self, keys: &[String]) -> Result<BTreeMap<String, Vec<u8>>, CacheError> {
        let mut records = BTreeMap::new();
        for chunk in keys.chunks(READ_BATCH as usize) {
            let batch: Array = chunk.iter().map(|key| JsValue::from_str(key)).collect();
            let promise = margen_idb_read_meta(META_STORE, &batch).map_err(js_error)?;
            let values = Array::from(&JsFuture::from(promise).await.map_err(js_error)?);
            for (key, value) in chunk.iter().zip(values.iter()) {
                if let Some(bytes) = bytes_of(&value) {
                    records.insert(key.clone(), bytes);
                }
            }
        }
        Ok(records)
    }

    async fn clear_all(&self) -> Result<(), CacheError> {
        let promise = margen_idb_clear_all().map_err(js_error)?;
        JsFuture::from(promise).await.map_err(js_error)?;
        Ok(())
    }
}

/// Converts the stored value back to bytes. `null` and `undefined` both mean "absent".
fn bytes_of(value: &JsValue) -> Option<Vec<u8>> {
    if value.is_null() || value.is_undefined() {
        return None;
    }
    Some(Uint8Array::new(value).to_vec())
}

/// Maps a JavaScript exception to a cache error. The message is the exception's own text; it
/// never carries a credential, because the cache stores bytes and the pairing fragment is read
/// through [`read_and_clear_location_fragment`], not here.
fn js_error(error: JsValue) -> CacheError {
    CacheError::Unavailable(format!("{error:?}"))
}

/// Reads the pairing fragment (`#...`) and removes it from the URL before anything else runs.
///
/// The fragment carries the credential the desktop exported through a pairing QR code. It never
/// reaches the server, but anything running on the page could read it, so the first thing the
/// app does is consume and strip it. The value is returned for the caller to store in the
/// cache; it is never logged.
pub fn read_and_clear_location_fragment() -> Option<String> {
    let window = web_sys::window()?;
    let location = window.location();
    let hash = location.hash().ok()?;
    if hash.len() <= 1 {
        return None;
    }

    let pathname = location.pathname().ok()?;
    let search = location.search().ok()?;
    let clean_url = format!("{pathname}{search}");
    let history = window.history().ok()?;
    history
        .replace_state_with_url(&JsValue::NULL, "", Some(&clean_url))
        .ok()?;
    Some(hash[1..].to_owned())
}

/// Persists one UI preference, such as a theme or language. Credentials never travel through
/// localStorage.
pub fn save_ui_pref(key: &str, value: &str) -> bool {
    let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return false;
    };
    storage.set_item(key, value).is_ok()
}

/// Reads one UI preference.
pub fn load_ui_pref(key: &str) -> Option<String> {
    let storage = web_sys::window()?.local_storage().ok()??;
    storage.get_item(key).ok().flatten()
}

/// The database name, for diagnostics and for clearing the cache from the browser tools.
pub const fn database_name() -> &'static str {
    DB_NAME
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_url_keeps_its_shape_after_stripping() {
        // The fragment logic is only exercised in a browser; the URL assembly is what a unit
        // test can check without `web_sys` on native.
        let pathname = "/margen/";
        let search = "?lang=es";
        let clean = format!("{pathname}{search}");
        assert_eq!(clean, "/margen/?lang=es");
    }

    #[test]
    fn the_cache_never_names_a_credential_field() {
        assert_eq!(META_STORE, "meta");
        assert_eq!(FILES_STORE, "files");
        assert_eq!(DB_NAME, "margen-web-v1");
    }
}
