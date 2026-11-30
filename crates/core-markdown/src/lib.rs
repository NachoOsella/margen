//! Markdown: parse CommonMark and GFM plus Margen's extensions (wikilinks, tags, callouts and
//! cloze deletions) without depending on how a view renders them.
//!
//! Markdown source stays the only stored format; parsing produces syntax trees that callers own.

#[cfg(test)]
mod tests {
    /// Nothing is implemented yet; the test keeps `cargo test --workspace` covering this crate.
    #[test]
    fn crate_compiles() {}
}
