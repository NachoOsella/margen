use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    Type,
    String,
    Number,
    Comment,
    Function,
    Operator,
    Macro,
    Punctuation,
    Property,
    Tag,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeToken {
    pub kind: TokenKind,
    pub range: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    Python,
    Js,
    C,
    Go,
    Sql,
    Shell,
    Json,
    Toml,
    Yaml,
    Html,
    Css,
    Markdown,
    Generic,
}

impl Language {
    fn from_name(name: Option<&str>) -> Self {
        match name
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "rs" | "rust" => Self::Rust,
            "py" | "python" => Self::Python,
            "js" | "ts" | "jsx" | "tsx" | "javascript" | "typescript" => Self::Js,
            "c" | "cpp" | "cc" | "cxx" | "h" | "hpp" => Self::C,
            "go" => Self::Go,
            "sql" => Self::Sql,
            "sh" | "bash" | "zsh" | "shell" => Self::Shell,
            "json" => Self::Json,
            "toml" => Self::Toml,
            "yaml" | "yml" => Self::Yaml,
            "html" | "xml" | "svg" => Self::Html,
            "css" => Self::Css,
            "md" | "markdown" => Self::Markdown,
            _ => Self::Generic,
        }
    }

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::Rust => (
                "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while",
                "bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize Option Result String Vec Box",
            ),
            Self::Python => (
                "and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return True try while with yield",
                "bool bytes dict float int list object set str tuple",
            ),
            Self::Js => (
                "as async await break case catch class const continue debugger declare default delete do else enum export extends false finally for from function if implements import in instanceof interface let new null of private protected public readonly return static super switch this throw true try type typeof undefined var void while with yield",
                "any bigint boolean never number object string symbol unknown Array Map Set Promise Date",
            ),
            Self::C => (
                "alignas alignof asm auto break case catch class const constexpr continue default delete do else enum extern false for friend goto if inline namespace new noexcept nullptr operator private protected public register restrict return sizeof static struct switch template this throw true try typedef typename union using virtual volatile while",
                "bool char double float int long short signed unsigned void size_t string",
            ),
            Self::Go => (
                "break case chan const continue default defer else fallthrough false for func go goto if import interface map nil package range return select struct switch true type var",
                "any bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr",
            ),
            Self::Sql => (
                "add all alter and as asc between by case create cross default delete desc distinct drop else end exists false from full group having in index inner insert into is join left like limit not null offset on or order outer primary references right select set table then true union unique update values view when where with",
                "bigint blob boolean char date decimal double float int integer numeric real smallint text time timestamp varchar",
            ),
            Self::Shell => (
                "case do done elif else esac export fi for function if in local readonly return select then time until while",
                "",
            ),
            Self::Json => ("false null true", ""),
            Self::Toml => ("false true", ""),
            Self::Yaml => ("false False FALSE null Null NULL true True TRUE yes no", ""),
            _ => ("", ""),
        }
    }

    fn line_comment(self, rest: &str) -> bool {
        (matches!(
            self,
            Self::Rust | Self::Js | Self::C | Self::Go | Self::Generic
        ) && rest.starts_with("//"))
            || (matches!(
                self,
                Self::Python | Self::Shell | Self::Toml | Self::Yaml | Self::Generic
            ) && rest.starts_with('#'))
            || (self == Self::Sql && rest.starts_with("--"))
    }

    fn block_comment(self, rest: &str) -> Option<usize> {
        let (open, close) = if matches!(self, Self::Html | Self::Markdown) {
            ("<!--", "-->")
        } else if matches!(
            self,
            Self::Rust | Self::Js | Self::C | Self::Go | Self::Sql | Self::Css
        ) {
            ("/*", "*/")
        } else {
            return None;
        };
        let inner = rest.strip_prefix(open)?;
        if self == Self::Rust {
            let mut depth = 1;
            let mut offset = open.len();
            let mut scan = inner;
            while let Some(at) = scan.find(['/', '*']) {
                let tail = &scan[at..];
                let consumed = if tail.starts_with(open) {
                    depth += 1;
                    open.len()
                } else if tail.starts_with(close) {
                    depth -= 1;
                    if depth == 0 {
                        return Some(offset + at + close.len());
                    }
                    close.len()
                } else {
                    1
                };
                offset += at + consumed;
                scan = &tail[consumed..];
            }
            return Some(rest.len());
        }
        Some(
            inner
                .find(close)
                .map_or(rest.len(), |at| open.len() + at + close.len()),
        )
    }
}

/// Lex common code syntax for display. Ranges cover the entire source, in order, including trivia.
pub fn highlight_code(lang: Option<&str>, source: &str) -> Vec<CodeToken> {
    let language = Language::from_name(lang);
    let mut tokens: Vec<CodeToken> = Vec::new();
    let mut start = 0;
    let mut markup = Markup::Text;
    let mut css_block = false;
    while start < source.len() {
        let rest = &source[start..];
        let (kind, len) = token(language, rest, &mut markup, &mut css_block);
        let end = start + len;
        if let Some(previous) = tokens.last_mut()
            && previous.kind == TokenKind::Plain
            && kind == TokenKind::Plain
        {
            previous.range.end = end;
        } else {
            tokens.push(CodeToken {
                kind,
                range: start..end,
            });
        }
        start = end;
    }
    tokens
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Markup {
    Text,
    Name,
    Attributes,
}

fn token(
    language: Language,
    rest: &str,
    markup: &mut Markup,
    css_block: &mut bool,
) -> (TokenKind, usize) {
    use TokenKind::*;

    let ch = rest
        .chars()
        .next()
        .expect("the lexer only visits non-empty slices");
    if let Some(len) = language.block_comment(rest) {
        return (Comment, len);
    }
    if language.line_comment(rest) {
        return (Comment, rest.find(['\r', '\n']).unwrap_or(rest.len()));
    }
    if language == Language::Html {
        return markup_token(rest, ch, markup);
    }
    if ch.is_whitespace() {
        return (Plain, until(rest, |ch| !ch.is_whitespace()));
    }
    if let Some(len) = string_len(language, rest, ch) {
        let property = language == Language::Json && rest[len..].trim_start().starts_with(':');
        return (if property { Property } else { String }, len);
    }
    if ch.is_ascii_digit() {
        return (Number, number_len(rest));
    }
    if language == Language::C && ch == '#' {
        let len = until(rest, |ch| ch == '\n' || ch == '\r');
        return (Macro, len);
    }
    if language == Language::Css {
        match ch {
            '{' => *css_block = true,
            '}' => *css_block = false,
            '@' => {
                return (
                    Keyword,
                    1 + until(&rest[1..], |ch| !(identifier(ch) || ch == '-')),
                );
            }
            _ => {}
        }
    }
    if language == Language::Shell && ch == '$' {
        let name = &rest[1..];
        if let Some(len) = name.strip_prefix('{').and_then(|body| body.find('}')) {
            return (Property, len + 3);
        }
        return (Property, 1 + until(name, |ch| !identifier(ch)));
    }
    if language == Language::Markdown && matches!(ch, '#' | '*' | '_') {
        return (Punctuation, until(rest, |next| next != ch));
    }
    if ch.is_alphabetic() || ch == '_' || (ch == '-' && language == Language::Css) {
        let hyphenated = matches!(language, Language::Css | Language::Toml | Language::Yaml);
        let len = until(rest, |ch| !(identifier(ch) || hyphenated && ch == '-'));
        let word = &rest[..len];
        let after = rest[len..].trim_start();
        let (keywords, types) = language.words();
        let same = |candidate: &str| {
            if language == Language::Sql {
                candidate.eq_ignore_ascii_case(word)
            } else {
                candidate == word
            }
        };
        let kind = if keywords.split_ascii_whitespace().any(same) {
            Keyword
        } else if types.split_ascii_whitespace().any(same) {
            Type
        } else if language == Language::Rust && after.starts_with('!') && !after.starts_with("!=") {
            Macro
        } else if (language == Language::Toml && after.starts_with('='))
            || (language == Language::Yaml || language == Language::Css && *css_block)
                && after.starts_with(':')
        {
            Property
        } else if language == Language::Css && !*css_block {
            Tag
        } else if matches!(
            language,
            Language::Rust
                | Language::Python
                | Language::Js
                | Language::C
                | Language::Go
                | Language::Sql
                | Language::Css
        ) && after.starts_with('(')
        {
            Function
        } else {
            Plain
        };
        return (kind, len);
    }
    let kind = match ch {
        '+' | '-' | '*' | '/' | '%' | '=' | '!' | '<' | '>' | '&' | '|' | '^' | '~' | '?' => {
            Operator
        }
        '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':' | ';' | '.' => Punctuation,
        _ => Plain,
    };
    (kind, ch.len_utf8())
}

fn markup_token(rest: &str, ch: char, state: &mut Markup) -> (TokenKind, usize) {
    use TokenKind::*;

    match (*state, ch) {
        (Markup::Text, '<')
            if rest[1..]
                .starts_with(|ch: char| ch.is_alphabetic() || matches!(ch, '/' | '!' | '?')) =>
        {
            *state = Markup::Name;
            let len = if rest[1..].starts_with(['/', '!', '?']) {
                2
            } else {
                1
            };
            (Punctuation, len)
        }
        (Markup::Text, _) => (Plain, ch.len_utf8()),
        (_, '>') => {
            *state = Markup::Text;
            (Punctuation, 1)
        }
        (_, '"' | '\'') => (String, quoted(rest, &rest[..1], false)),
        (_, '=' | '/' | '?') => (Punctuation, 1),
        (_, ch) if identifier(ch) || matches!(ch, '-' | ':') => {
            let kind = if *state == Markup::Name {
                Tag
            } else {
                Property
            };
            *state = Markup::Attributes;
            (
                kind,
                until(rest, |ch| {
                    !(identifier(ch) || matches!(ch, '-' | ':' | '.'))
                }),
            )
        }
        _ => (Plain, ch.len_utf8()),
    }
}

fn string_len(language: Language, rest: &str, ch: char) -> Option<usize> {
    if language == Language::Markdown && ch == '`' {
        let opening = until(rest, |ch| ch != '`');
        let mut offset = opening;
        while let Some(at) = rest[offset..].find('`') {
            offset += at;
            let run = until(&rest[offset..], |ch| ch != '`');
            offset += run;
            if run == opening {
                return Some(offset);
            }
        }
        return Some(rest.len());
    }
    if language == Language::Rust {
        let raw = rest.strip_prefix("br").or_else(|| rest.strip_prefix('r'));
        if let Some(raw) = raw {
            let hashes = raw.bytes().take_while(|byte| *byte == b'#').count();
            if let Some(inner) = raw[hashes..].strip_prefix('"') {
                let len = rest.len() - inner.len();
                let close = &raw[..hashes];
                return Some(
                    inner
                        .match_indices('"')
                        .find_map(|(at, _)| {
                            inner[at + 1..]
                                .starts_with(close)
                                .then_some(len + at + 1 + hashes)
                        })
                        .unwrap_or(rest.len()),
                );
            }
        }
        // Rust lifetimes are not single-quoted strings. A character literal closes after one
        // character (or an escape), while a lifetime may run into a later quoted token.
        if ch == '\'' {
            let inner = &rest[1..];
            let next = inner.chars().next()?;
            if next != '\\'
                && (next.is_alphabetic() || next == '_')
                && !inner[next.len_utf8()..].starts_with('\'')
            {
                return None;
            }
        }
    }
    let delimiter = match ch {
        '"' | '\''
            if matches!(language, Language::Python | Language::Toml)
                && rest
                    .as_bytes()
                    .get(0..3)
                    .is_some_and(|bytes| bytes.iter().all(|byte| *byte == ch as u8)) =>
        {
            &rest[..3]
        }
        '"' => "\"",
        '\'' if language != Language::Json => "'",
        '`' if matches!(language, Language::Js | Language::Go | Language::Shell) => "`",
        _ => return None,
    };
    let escapes = !matches!(
        (language, ch),
        (Language::Go, '`') | (Language::Shell | Language::Toml | Language::Sql, '\'')
    );
    Some(quoted(rest, delimiter, escapes))
}

fn quoted(rest: &str, delimiter: &str, escapes: bool) -> usize {
    let mut offset = delimiter.len();
    let mut chars = rest[offset..].chars();
    while let Some(ch) = chars.next() {
        if rest[offset..].starts_with(delimiter) {
            return offset + delimiter.len();
        }
        offset += ch.len_utf8();
        if ch == '\\'
            && escapes
            && let Some(escaped) = chars.next()
        {
            offset += escaped.len_utf8();
        }
    }
    rest.len()
}

fn number_len(rest: &str) -> usize {
    let bytes = rest.as_bytes();
    let radix = match bytes.get(0..2) {
        Some(b"0x" | b"0X") => 16,
        Some(b"0o" | b"0O") => 8,
        Some(b"0b" | b"0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        return 2 + bytes[2..]
            .iter()
            .take_while(|&&byte| byte == b'_' || char::from(byte).is_digit(radix))
            .count();
    }
    let digits = |bytes: &[u8]| {
        bytes
            .iter()
            .take_while(|byte| byte.is_ascii_digit() || **byte == b'_')
            .count()
    };
    let mut len = digits(bytes);
    if bytes.get(len) == Some(&b'.') && bytes.get(len + 1).is_some_and(u8::is_ascii_digit) {
        len += 1 + digits(&bytes[len + 1..]);
    }
    if matches!(bytes.get(len), Some(b'e' | b'E')) {
        let exponent = len + 1 + usize::from(matches!(bytes.get(len + 1), Some(b'+' | b'-')));
        if bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
            len = exponent + digits(&bytes[exponent..]);
        }
    }
    len
}

fn identifier(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn until(text: &str, predicate: impl FnMut(char) -> bool) -> usize {
    text.find(predicate).unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_coverage(lang: Option<&str>, source: &str) -> Vec<CodeToken> {
        let tokens = highlight_code(lang, source);
        assert_eq!(tokens.is_empty(), source.is_empty());
        let mut end = 0;
        for token in &tokens {
            assert_eq!(token.range.start, end);
            assert!(!token.range.is_empty());
            assert!(source.get(token.range.clone()).is_some());
            end = token.range.end;
        }
        assert_eq!(end, source.len());
        tokens
    }

    fn styled<'a>(lang: Option<&str>, source: &'a str) -> Vec<(TokenKind, &'a str)> {
        assert_coverage(lang, source)
            .into_iter()
            .filter(|token| token.kind != TokenKind::Plain)
            .map(|token| (token.kind, &source[token.range]))
            .collect()
    }

    #[test]
    fn highlights_common_language_constructs() {
        use TokenKind::*;
        for (lang, source, expected) in [
            (
                "RS",
                "fn café() -> u8 { println!(\"hi\"); 0xff }",
                &[
                    (Keyword, "fn"),
                    (Function, "café"),
                    (Type, "u8"),
                    (Macro, "println"),
                    (String, "\"hi\""),
                    (Number, "0xff"),
                ][..],
            ),
            (
                "PY",
                "def greet():\n return '''hé\n界''' # hello",
                &[
                    (Keyword, "def"),
                    (Function, "greet"),
                    (String, "'''hé\n界'''"),
                    (Comment, "# hello"),
                ],
            ),
            (
                "tsx",
                "const label: string = `界`; // ok",
                &[
                    (Keyword, "const"),
                    (Type, "string"),
                    (String, "`界`"),
                    (Comment, "// ok"),
                ],
            ),
            (
                "hpp",
                "#include <vector>\nint main()",
                &[
                    (Macro, "#include <vector>"),
                    (Type, "int"),
                    (Function, "main"),
                ],
            ),
            (
                "go",
                "func main() { /* hi */ }",
                &[(Keyword, "func"), (Comment, "/* hi */")],
            ),
            (
                "sql",
                "SeLeCt 1.2e-3 -- ok",
                &[(Keyword, "SeLeCt"), (Number, "1.2e-3"), (Comment, "-- ok")],
            ),
            (
                "zsh",
                "if echo \"$HOME\"; then cd ${path}; fi",
                &[(Keyword, "if"), (Property, "${path}")],
            ),
            (
                "json",
                r#"{"answer": true}"#,
                &[(Property, "\"answer\""), (Keyword, "true")],
            ),
            (
                "toml",
                "logical-key = false",
                &[(Property, "logical-key"), (Keyword, "false")],
            ),
            (
                "yml",
                "hello: 4 # comment",
                &[(Property, "hello"), (Number, "4"), (Comment, "# comment")],
            ),
            (
                "svg",
                "<svg viewBox='0 0 10 10'><!-- ok --></svg>",
                &[
                    (Tag, "svg"),
                    (Property, "viewBox"),
                    (String, "'0 0 10 10'"),
                    (Comment, "<!-- ok -->"),
                ],
            ),
            (
                "css",
                "div { font-weight: 400; /* hi */ }",
                &[
                    (Tag, "div"),
                    (Property, "font-weight"),
                    (Number, "400"),
                    (Comment, "/* hi */"),
                ],
            ),
            (
                "md",
                "## heading `code` <!--note-->",
                &[
                    (Punctuation, "##"),
                    (String, "`code`"),
                    (Comment, "<!--note-->"),
                ],
            ),
            (
                "other",
                "hello '界' 2 // ok\n# done",
                &[
                    (String, "'界'"),
                    (Number, "2"),
                    (Comment, "// ok"),
                    (Comment, "# done"),
                ],
            ),
        ] {
            let tokens = styled(Some(lang), source);
            for expected in expected {
                assert!(
                    tokens.contains(expected),
                    "{lang}: {expected:?} missing from {tokens:?}"
                );
            }
        }
    }

    #[test]
    fn covers_unicode_and_unclosed_literals() {
        use TokenKind::*;
        for (lang, source, expected) in [
            (None, "界 \"unclosed\\🧪", (String, "\"unclosed\\🧪")),
            (Some("rust"), "'a, r##\"é\"#🧪", (String, "r##\"é\"#🧪")),
            (
                Some("rust"),
                "/* nested /* comment */ 界",
                (Comment, "/* nested /* comment */ 界"),
            ),
            (Some("typescript"), "`a\\é", (String, "`a\\é")),
            (Some("python"), "x = '''é", (String, "'''é")),
            (Some("html"), "é <!--界", (Comment, "<!--界")),
            (
                Some("markdown"),
                "``a ``` b`` trailing",
                (String, "``a ``` b``"),
            ),
        ] {
            assert!(styled(lang, source).contains(&expected));
        }
        for lang in [None, Some("Markdown"), Some("JSON"), Some("HTML")] {
            for source in ["", "🧪résumé_σ\r\n  ", "<🧪 ** ", "'字' \"\\🧪\" 0xé"] {
                assert_coverage(lang, source);
            }
        }
    }
}
