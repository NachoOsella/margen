//! Wikilink syntax shared by the inline parser and the frontmatter scanner.

/// Split a wikilink destination into target and heading.
///
/// A pipe escaped for a table cell (`[[note\|alias]]`) leaves its backslash on the target, so it is
/// trimmed here.
pub(crate) fn split_destination(destination: &str) -> (String, Option<String>) {
    let destination = destination.trim().trim_end_matches('\\');
    match destination.split_once('#') {
        Some((target, heading)) => {
            let heading = heading.trim();
            (
                target.trim().to_string(),
                (!heading.is_empty()).then(|| heading.to_string()),
            )
        }
        None => (destination.to_string(), None),
    }
}

/// Split the raw text between `[[` and `]]` into target, heading and alias.
///
/// The inline parser gets the destination and display text from `pulldown-cmark` instead; this is
/// for frontmatter values, which are plain text at this point.
pub(crate) fn split_inner(inner: &str) -> (String, Option<String>, Option<String>) {
    let (destination, alias) = match inner.split_once('|') {
        Some((destination, alias)) => (destination, Some(alias.trim())),
        None => (inner, None),
    };
    let (target, heading) = split_destination(destination);
    let alias = alias.filter(|alias| !alias.is_empty()).map(str::to_string);
    (target, heading, alias)
}
