//! Vaults: open a folder of Markdown notes, read and write its files, save atomically, and
//! report changes made outside the app.
//!
//! The crate keeps Rune out and reaches the filesystem, the network and credentials through the
//! interfaces each platform provides, so it compiles for `wasm32-unknown-unknown`.

#[cfg(test)]
mod tests {
    /// Nothing is implemented yet; the test keeps `cargo test --workspace` covering this crate.
    #[test]
    fn crate_compiles() {}
}
