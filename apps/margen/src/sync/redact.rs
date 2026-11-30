//! Error text that never carries a credential.
//!
//! GitHub errors, transport errors and file-system errors can quote a request or a file's
//! contents. Every message the panel shows passes through [`redacted`] first, so a token, a
//! device code or a pairing secret that leaked into someone else's text is replaced before it is
//! painted or written anywhere.

/// What a secret becomes in a message.
pub const PLACEHOLDER: &str = "<redacted>";

/// Shortest secret worth replacing. Shorter strings are more likely to appear as ordinary text
/// ("a", "on") than to be a credential, and replacing them would garble the message.
const MIN_SECRET: usize = 6;

/// Replaces every secret in `message` with [`PLACEHOLDER`].
///
/// Empty and very short secrets are ignored. The replacement is applied to the whole message,
/// including text that came from a remote server or an operating-system error.
///
/// Anything shaped like a GitHub token is replaced too, so a token the panel never held (a
/// malformed line in the credential file, a rotated token quoted by the server) cannot paint.
pub fn redacted(message: impl Into<String>, secrets: &[&str]) -> String {
    let mut message = mask_token_shapes(&message.into());
    for secret in secrets {
        if secret.len() < MIN_SECRET {
            continue;
        }
        if message.contains(secret) {
            message = message.replace(secret, PLACEHOLDER);
        }
    }
    message
}

/// GitHub's documented token prefixes: OAuth, personal, user-to-server, server-to-server,
/// refresh, and fine-grained personal access tokens.
const TOKEN_PREFIXES: [&str; 6] = ["gho_", "ghp_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// Fewest characters after the prefix that make a string a token and not a word.
const MIN_TOKEN_BODY: usize = 8;

fn mask_token_shapes(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while !rest.is_empty() {
        let hit = TOKEN_PREFIXES
            .iter()
            .filter(|prefix| rest.starts_with(**prefix))
            .map(|prefix| prefix.len())
            .max();
        let boundary = out
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
        if let Some(prefix) = hit.filter(|_| boundary) {
            let body = rest[prefix..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len() - prefix);
            if body >= MIN_TOKEN_BODY {
                out.push_str(PLACEHOLDER);
                rest = &rest[prefix + body..];
                continue;
            }
        }
        let width = rest.chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..width]);
        rest = &rest[width..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_in_a_message_is_replaced() {
        let message = "request failed with Authorization: Bearer gho_secret_value";
        let cleaned = redacted(message, &["gho_secret_value"]);
        assert_eq!(
            cleaned,
            "request failed with Authorization: Bearer <redacted>"
        );
        assert!(!cleaned.contains("gho_secret_value"));
    }

    #[test]
    fn every_occurrence_and_every_secret_is_replaced() {
        let cleaned = redacted(
            "gho_secret_value twice: gho_secret_value, and device 4f9a2b",
            &["gho_secret_value", "4f9a2b"],
        );
        assert_eq!(
            cleaned,
            "<redacted> twice: <redacted>, and device <redacted>"
        );
    }

    #[test]
    fn a_token_shaped_string_is_replaced_without_knowing_it() {
        for token in [
            "gho_16C7e42F292c6912E7710c838347Ae178B4a",
            "ghp_abcdefghijklmnop1234",
            "github_pat_11ABCDEFG0abcdefghij_klmnop",
        ] {
            let cleaned = redacted(format!("bad line: token = {token}, retry"), &[]);
            assert_eq!(cleaned, "bad line: token = <redacted>, retry");
        }
        assert_eq!(
            redacted("ghost_town and gho_ short", &[]),
            "ghost_town and gho_ short"
        );
    }

    #[test]
    fn a_message_without_secrets_is_unchanged() {
        assert_eq!(
            redacted("the branch moved while pushing", &["gho_secret_value"]),
            "the branch moved while pushing"
        );
    }

    #[test]
    fn short_and_empty_secrets_do_not_mangle_the_text() {
        assert_eq!(
            redacted("la nota se guardó", &["", "a", "nota"]),
            "la nota se guardó"
        );
    }

    #[test]
    fn a_secret_at_the_edge_of_a_message_is_replaced() {
        assert_eq!(
            redacted("gho_secret_value", &["gho_secret_value"]),
            PLACEHOLDER
        );
    }
}
