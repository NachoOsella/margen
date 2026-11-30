/// The outcome of a line-based three-way merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeResult {
    /// Both sides' changes fit together. The text is what both sides should end up with.
    Merged(String),
    /// The changes overlap. The caller must keep both versions instead of choosing one.
    Conflict,
}

/// Merges `ours` and `theirs` over their common `base`, line by line.
///
/// The base is the last synced version, so a side that did not change contributes the base's
/// lines and the other side's edit survives. Edits to different lines combine. An edit to the
/// same line, and adjacent edits that a line-based diff3 cannot separate, return
/// [`MergeResult::Conflict`]; the caller saves a conflict copy rather than forcing conflict
/// markers into a note.
///
/// Line endings and a missing final newline are part of the compared text.
///
/// ```
/// use core_sync::{merge3, MergeResult};
///
/// let base = "one\ntwo\nthree\nfour\nfive\n";
/// let ours = "one\nTWO\nthree\nfour\nfive\n";
/// let theirs = "one\ntwo\nthree\nFOUR\nfive\n";
///
/// match merge3(base, ours, theirs) {
///     MergeResult::Merged(text) => assert_eq!(text, "one\nTWO\nthree\nFOUR\nfive\n"),
///     MergeResult::Conflict => panic!("the edits are on different lines"),
/// }
/// ```
pub fn merge3(base: &str, ours: &str, theirs: &str) -> MergeResult {
    // These hold for a three-way merge and avoid invoking the diff for the common cases. They
    // also keep the result independent of whether the implementation treats a missing final
    // newline as a line of its own.
    if ours == theirs {
        return MergeResult::Merged(ours.to_owned());
    }
    if ours == base {
        return MergeResult::Merged(theirs.to_owned());
    }
    if theirs == base {
        return MergeResult::Merged(ours.to_owned());
    }

    match diffy::merge(base, ours, theirs) {
        Ok(merged) => MergeResult::Merged(merged),
        Err(_) => MergeResult::Conflict,
    }
}
