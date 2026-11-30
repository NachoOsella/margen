/// Formats the commit message for one sync batch.
///
/// The PRD's form is `sync: 12 notes · notebook · 2026-11-29 19:50`: the number of notes in the
/// batch, the device name, and local time. One note uses the singular. `device` and `timestamp`
/// are inserted as given; the caller decides where the device name and clock come from.
///
/// ```
/// use core_sync::commit_message;
///
/// assert_eq!(
///     commit_message(12, "notebook", "2026-11-29 19:50"),
///     "sync: 12 notes · notebook · 2026-11-29 19:50"
/// );
/// assert_eq!(
///     commit_message(1, "phone", "2026-11-29 19:50"),
///     "sync: 1 note · phone · 2026-11-29 19:50"
/// );
/// ```
pub fn commit_message(notes: usize, device: &str, timestamp: &str) -> String {
    let noun = if notes == 1 { "note" } else { "notes" };
    format!("sync: {notes} {noun} · {device} · {timestamp}")
}
