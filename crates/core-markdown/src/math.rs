/// Format a subset of LaTeX math as Unicode text. Unsupported commands remain as written.
pub fn format_math(source: &str) -> String {
    format(source, 0)
}

fn format(mut source: &str, depth: usize) -> String {
    // Deeply nested or malformed user input must not exhaust the stack.
    if depth >= 64 {
        return source.to_owned();
    }
    let mut out = String::with_capacity(source.len());
    while !source.is_empty() {
        out.push_str(&atom(&mut source, depth));
    }
    out
}

fn atom(source: &mut &str, depth: usize) -> String {
    let Some(ch) = source.chars().next() else {
        return String::new();
    };
    *source = &source[ch.len_utf8()..];
    match ch {
        '\\' => command(source, depth),
        '^' | '_' if depth < 64 && !source.is_empty() => {
            let value = if source.starts_with('{') {
                let Some(inner) = group(source, '{', '}') else {
                    return ch.to_string();
                };
                format(inner, depth + 1)
            } else {
                atom(source, depth + 1)
            };
            script(&value, ch == '^').unwrap_or_else(|| format!("{ch}({value})"))
        }
        _ => ch.to_string(),
    }
}

fn command(source: &mut &str, depth: usize) -> String {
    let len = source.bytes().take_while(u8::is_ascii_alphabetic).count();
    if len == 0 {
        let Some(ch) = source.chars().next() else {
            return "\\".to_owned();
        };
        *source = &source[ch.len_utf8()..];
        return match ch {
            '\\' => "\n".to_owned(),
            ',' | ';' | ':' | ' ' => " ".to_owned(),
            '!' => String::new(),
            '{' | '}' | '_' | '^' | '$' | '%' | '#' | '&' => ch.to_string(),
            _ => format!("\\{ch}"),
        };
    }
    let name = &source[..len];
    *source = &source[len..];
    if let Some(symbol) = symbol(name) {
        return symbol.to_owned();
    }
    // Commit to consuming arguments only once every required group is present.
    if depth < 64 {
        let mut args = *source;
        if let Some(value) = arguments(name, &mut args, depth + 1) {
            *source = args;
            return value;
        }
    }
    format!("\\{name}")
}

fn arguments(name: &str, args: &mut &str, depth: usize) -> Option<String> {
    *args = args.trim_start();
    match name {
        "frac" => {
            let top = group(args, '{', '}')?;
            *args = args.trim_start();
            let bottom = group(args, '{', '}')?;
            let (top, bottom) = (format(top, depth), format(bottom, depth));
            Some(if simple(&top) && simple(&bottom) {
                format!("{top}/{bottom}")
            } else {
                format!("({top}) / ({bottom})")
            })
        }
        "sqrt" => {
            let degree = if args.starts_with('[') {
                let degree = group(args, '[', ']')?;
                *args = args.trim_start();
                Some(degree)
            } else {
                None
            };
            let value = format(group(args, '{', '}')?, depth);
            Some(match degree {
                Some(degree) => {
                    let degree = format(degree, depth);
                    match script(&degree, true) {
                        Some(raised) => format!("{raised}√({value})"),
                        None => format!("root({degree}, {value})"),
                    }
                }
                None if simple(&value) => format!("√{value}"),
                None => format!("√({value})"),
            })
        }
        "text" | "mathrm" | "mathbf" | "mathit" | "mathcal" | "operatorname" => {
            Some(format(group(args, '{', '}')?, depth))
        }
        "mathbb" => {
            let value = format(group(args, '{', '}')?, depth);
            Some(match value.as_str() {
                "R" => "ℝ".into(),
                "N" => "ℕ".into(),
                "Z" => "ℤ".into(),
                "Q" => "ℚ".into(),
                "C" => "ℂ".into(),
                "P" => "ℙ".into(),
                "E" => "𝔼".into(),
                _ => value,
            })
        }
        _ => None,
    }
}

fn group<'a>(source: &mut &'a str, open: char, close: char) -> Option<&'a str> {
    let content = source.strip_prefix(open)?;
    let mut nesting = 1;
    let mut braces = 0usize;
    let mut escaped = false;
    for (at, ch) in content.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if open == '[' && ch == '{' {
            braces += 1;
        } else if open == '[' && ch == '}' {
            braces = braces.saturating_sub(1);
        } else if braces == 0 && ch == open {
            nesting += 1;
        } else if braces == 0 && ch == close {
            nesting -= 1;
            if nesting == 0 {
                *source = &content[at + ch.len_utf8()..];
                return Some(&content[..at]);
            }
        }
    }
    None
}

fn simple(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|ch| !ch.is_whitespace()) && chars.next().is_none()
}

fn script(value: &str, raised: bool) -> Option<String> {
    const BASE: &str = "0123456789+-=()";
    let (input, output) = if raised {
        (
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRTUVWβγδθφχ",
            "ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖ𐞥ʳˢᵗᵘᵛʷˣʸᶻᴬᴮꟲᴰᴱꟳᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾꟴᴿᵀᵁⱽᵂᵝᵞᵟᶿᵠᵡ",
        )
    } else {
        ("aehijklmnoprstuvxβγρφχ", "ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓᵦᵧᵨᵩᵪ")
    };
    if value.is_empty() {
        return None;
    }
    let base_output = if raised {
        "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾"
    } else {
        "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎"
    };
    value
        .chars()
        .map(|ch| {
            BASE.chars()
                .chain(input.chars())
                .zip(base_output.chars().chain(output.chars()))
                .find_map(|(plain, styled)| (plain == ch).then_some(styled))
        })
        .collect()
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ϵ",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "omicron" => "ο",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Alpha" => "Α",
        "Beta" => "Β",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Epsilon" => "Ε",
        "Zeta" => "Ζ",
        "Eta" => "Η",
        "Theta" => "Θ",
        "Iota" => "Ι",
        "Kappa" => "Κ",
        "Lambda" => "Λ",
        "Mu" => "Μ",
        "Nu" => "Ν",
        "Xi" => "Ξ",
        "Omicron" => "Ο",
        "Pi" => "Π",
        "Rho" => "Ρ",
        "Sigma" => "Σ",
        "Tau" => "Τ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Chi" => "Χ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "varepsilon" => "ε",
        "varphi" => "φ",
        "vartheta" => "ϑ",
        "varrho" => "ϱ",
        "varsigma" => "ς",
        "neq" => "≠",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" => "⇔",
        "mapsto" => "↦",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "land" => "∧",
        "lor" => "∨",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "infty" => "∞",
        "nabla" => "∇",
        "partial" => "∂",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "deg" => "°",
        "angle" => "∠",
        "perp" => "⊥",
        "parallel" => "∥",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "•",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "quad" | "qquad" => " ",
        "left" | "right" => "",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_symbols_and_unwraps_styles() {
        assert_eq!(
            format_math(r"\alpha\Gamma\omega\varepsilon\varphi\vartheta\varrho\varsigma"),
            "αΓωεφϑϱς"
        );
        assert_eq!(
            format_math(r"\forall x\in\mathbb{R}\quad x\geq 0\Rightarrow\sqrt{x}\in\mathbb{R}"),
            "∀ x∈ℝ  x≥ 0⇒√x∈ℝ"
        );
        assert_eq!(
            format_math(
                r"\left(\text{résumé}\,\mathbf{界}\;\operatorname{sin}\right)\\\mathcal{A}"
            ),
            "(résumé 界 sin)\nA"
        );
    }

    #[test]
    fn formats_nested_fractions_and_roots() {
        assert_eq!(
            format_math(r"\frac{a}{b} + \frac{\frac{a}{b}}{\sqrt{x+y}}"),
            "a/b + (a/b) / (√(x+y))"
        );
        assert_eq!(
            format_math(r"\sqrt[n]{x} \sqrt[12]{\frac{a}{b}} \sqrt[界]{x+y}"),
            "ⁿ√(x) ¹²√(a/b) root(界, x+y)"
        );
    }

    #[test]
    fn formats_scripts_only_when_the_whole_script_maps() {
        assert_eq!(format_math(r"x^2_i + y^{n+1}_{(a-2)}"), "x²ᵢ + yⁿ⁺¹₍ₐ₋₂₎");
        assert_eq!(
            format_math(r"x^{2界}_{iQ} x^{a b} x^\lambda"),
            "x^(2界)_(iQ) x^(a b) x^(λ)"
        );
        assert_eq!(format_math("α + π + 數學 = é"), "α + π + 數學 = é");
    }

    #[test]
    fn malformed_or_unknown_syntax_does_not_eat_text() {
        for source in [
            r"\frac{a}{b",
            r"\sqrt[n{x}",
            r"x^{12",
            r"\unknown{é}",
            "x_",
            "\\",
        ] {
            assert_eq!(format_math(source), source);
        }
        let deep = format!("{}x{}", r"\text{".repeat(512), "}".repeat(512));
        assert!(format_math(&deep).contains('x'));
    }
}
