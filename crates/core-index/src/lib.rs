//! Indexes: backlinks, tags, quick-switcher file matching and full-text search.
//!
//! Every index is derived from the vault's Markdown and can be rebuilt, so indexing never
//! becomes the source of truth and runs off the rendering path.

#[cfg(test)]
mod tests {
    /// Nothing is implemented yet; the test keeps `cargo test --workspace` covering this crate.
    #[test]
    fn crate_compiles() {}
}
