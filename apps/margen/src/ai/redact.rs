/// Scrubs exact secrets and common credential shapes before text crosses a log or UI boundary.
pub fn redacted(text: &str, secrets: &[&str]) -> String {
    let mut secrets: Vec<&str> = secrets
        .iter()
        .copied()
        .filter(|secret| !secret.is_empty())
        .collect();
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if let Some(secret) = secrets.iter().find(|secret| rest.starts_with(**secret)) {
            output.push_str("<redacted>");
            rest = &rest[secret.len()..];
            continue;
        }
        let boundary = output
            .chars()
            .next_back()
            .is_none_or(|previous| !token_char(previous));
        let bearer = boundary
            && rest
                .get(..6)
                .is_some_and(|head| head.eq_ignore_ascii_case("bearer"))
            && rest[6..].starts_with(char::is_whitespace);
        if bearer {
            let token = rest[6..].trim_start_matches([' ', '\t']);
            let len = token
                .bytes()
                .take_while(|&byte| {
                    token_char(char::from(byte)) || matches!(byte, b'+' | b'/' | b'=')
                })
                .count();
            if len > 0 {
                output.push_str("Bearer <redacted>");
                rest = &token[len..];
                continue;
            }
        }
        if boundary
            && ["eyJ", "sk-", "oa_"]
                .iter()
                .any(|prefix| rest.starts_with(prefix))
        {
            let len = rest
                .bytes()
                .take_while(|&byte| token_char(char::from(byte)) || byte == b'=')
                .count();
            output.push_str("<redacted>");
            rest = &rest[len..];
            continue;
        }
        output.push(first);
        rest = &rest[first.len_utf8()..];
    }
    output
}

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~')
}
