//! Media queries as `matchMedia` answers them (Media Queries 4, the parts
//! pages ask scripts about): media types, `not` and `only`, `and`, lists,
//! sizes and ratios in both the `min-`/`max-` and the range forms, and the
//! user preferences. A feature the engine does not know makes its query
//! false, as an unknown feature does in browsers.
//!
//! The answers describe what the engine is honestly: drawn on a screen at
//! the app's size and scale, with a mouse, in light colours, with motion.

/// What queries are answered against, in CSS pixels.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    pub width: f64,
    pub height: f64,
    /// Device pixels per CSS pixel.
    pub scale: f64,
}

/// Whether `query`, a comma-separated list, matches: any of its queries.
pub fn matches(query: &str, env: &Env) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    split_top(&q, ',')
        .iter()
        .any(|one| query_matches(one.trim(), env))
}

/// Split at `sep` outside parentheses.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if c == sep && depth == 0 => {
                out.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// The words and parenthesised groups of a query, in order.
fn tokens(s: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        if rest.starts_with('(') {
            let mut depth = 0;
            let mut end = None;
            for (i, c) in rest.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let end = end?;
            out.push(&rest[..=end]);
            rest = rest[end + 1..].trim_start();
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '(')
                .unwrap_or(rest.len());
            out.push(&rest[..end]);
            rest = rest[end..].trim_start();
        }
    }
    Some(out)
}

fn query_matches(q: &str, env: &Env) -> bool {
    let Some(mut t) = tokens(q) else {
        return false;
    };
    let mut negate = false;
    match t.first() {
        Some(&"not") if t.get(1).is_some_and(|x| !x.starts_with('(')) => {
            negate = true;
            t.remove(0);
        }
        Some(&"only") => {
            t.remove(0);
        }
        _ => {}
    }
    let Some(first) = t.first() else {
        return false;
    };
    let mut result = true;
    let mut rest = &t[..];
    if !first.starts_with('(') && *first != "not" {
        result = match *first {
            "all" | "screen" => true,
            "print" | "speech" | "tty" | "tv" | "projection" | "handheld" | "braille"
            | "embossed" | "aural" => false,
            _ => return false,
        };
        rest = &t[1..];
        if let Some((&"and", more)) = rest.split_first() {
            rest = more;
        } else if !rest.is_empty() {
            return false;
        }
    }
    if !rest.is_empty() {
        match condition(rest, env) {
            Some(c) => result = result && c,
            None => return false,
        }
    }
    result != negate
}

/// A media condition: `not (…)`, or groups joined by all `and` or all `or`.
fn condition(t: &[&str], env: &Env) -> Option<bool> {
    if let Some((&"not", rest)) = t.split_first() {
        return condition(rest, env).map(|c| !c);
    }
    let mut result = in_parens(t.first()?, env)?;
    let mut joiner = None;
    let mut i = 1;
    while i < t.len() {
        let op = t[i];
        if op != "and" && op != "or" || joiner.is_some_and(|j| j != op) {
            return None;
        }
        joiner = Some(op);
        let next = in_parens(t.get(i + 1)?, env)?;
        result = if op == "and" {
            result && next
        } else {
            result || next
        };
        i += 2;
    }
    Some(result)
}

fn in_parens(group: &str, env: &Env) -> Option<bool> {
    let inner = group.strip_prefix('(')?.strip_suffix(')')?.trim();
    if inner.starts_with('(') || inner.starts_with("not ") {
        return condition(&tokens(inner)?, env);
    }
    feature(inner, env)
}

/// A number with an optional unit, as a length in CSS pixels, a
/// resolution in dppx, or a plain number.
fn value(s: &str) -> Option<f64> {
    let s = s.trim();
    if let Some((a, b)) = s.split_once('/') {
        let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        return (b != 0.0).then(|| a / b);
    }
    let end = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(s.len());
    let n: f64 = s[..end].parse().ok()?;
    Some(match &s[end..] {
        "" | "px" | "dppx" | "x" => n,
        "em" | "rem" => n * 16.0,
        "dpi" => n / 96.0,
        "dpcm" => n * 2.54 / 96.0,
        "cm" => n * 96.0 / 2.54,
        "mm" => n * 96.0 / 25.4,
        "in" => n * 96.0,
        "pt" => n * 96.0 / 72.0,
        _ => return None,
    })
}

/// A numeric feature's value in this environment.
fn numeric(name: &str, env: &Env) -> Option<f64> {
    Some(match name {
        "width" | "device-width" => env.width,
        "height" | "device-height" => env.height,
        "aspect-ratio" | "device-aspect-ratio" => {
            if env.height > 0.0 {
                env.width / env.height
            } else {
                0.0
            }
        }
        "resolution" | "device-pixel-ratio" | "-webkit-device-pixel-ratio" => env.scale,
        "color" => 8.0,
        "color-index" | "monochrome" | "grid" => 0.0,
        _ => return None,
    })
}

/// A discrete feature's value.
fn keyword(name: &str, env: &Env) -> Option<&'static str> {
    Some(match name {
        "orientation" => {
            if env.height >= env.width {
                "portrait"
            } else {
                "landscape"
            }
        }
        "prefers-color-scheme" => "light",
        "prefers-reduced-motion"
        | "prefers-reduced-transparency"
        | "prefers-reduced-data"
        | "prefers-contrast" => "no-preference",
        "forced-colors" | "inverted-colors" => "none",
        "pointer" | "any-pointer" => "fine",
        "hover" | "any-hover" => "hover",
        "display-mode" => "browser",
        "color-gamut" => "srgb",
        "dynamic-range" | "video-dynamic-range" => "standard",
        "scripting" => "enabled",
        "update" => "fast",
        "overflow-block" => "scroll",
        "overflow-inline" => "scroll",
        "scan" => "progressive",
        _ => return None,
    })
}

fn compare(a: f64, op: &str, b: f64) -> Option<bool> {
    Some(match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        "=" => (a - b).abs() < 1e-9,
        _ => return None,
    })
}

fn feature(f: &str, env: &Env) -> Option<bool> {
    // `name: value`.
    if let Some((name, v)) = f.split_once(':') {
        let name = name.trim();
        let v = v.trim();
        for (prefix, op) in [
            ("min-", ">="),
            ("max-", "<="),
            ("-webkit-min-", ">="),
            ("-webkit-max-", "<="),
        ] {
            if let Some(base) = name.strip_prefix(prefix) {
                return compare(numeric(base, env)?, op, value(v)?);
            }
        }
        if let Some(n) = numeric(name, env) {
            return compare(n, "=", value(v)?);
        }
        return keyword(name, env).map(|k| k == v || (name == "color-gamut" && v == "srgb"));
    }
    // A range: `width >= 600px`, `400px < width <= 800px`.
    let ops = ["<=", ">=", "<", ">", "="];
    let mut parts = Vec::new();
    let mut rest = f;
    while let Some((i, op)) = ops
        .iter()
        .filter_map(|op| rest.find(op).map(|i| (i, *op)))
        .min_by_key(|(i, op)| (*i, std::cmp::Reverse(op.len())))
    {
        parts.push(rest[..i].trim());
        parts.push(op);
        rest = &rest[i + op.len()..];
    }
    parts.push(rest.trim());
    match parts.as_slice() {
        [name] => {
            // A boolean feature: true unless its value is zero or `none`.
            if let Some(n) = numeric(name, env) {
                Some(n != 0.0)
            } else {
                keyword(name, env).map(|k| k != "none" && k != "no-preference")
            }
        }
        [a, op, b] => {
            if let Some(n) = numeric(a, env) {
                compare(n, op, value(b)?)
            } else {
                compare(value(a)?, op, numeric(b, env)?)
            }
        }
        [a, op1, name, op2, b] => {
            let n = numeric(name, env)?;
            Some(compare(value(a)?, op1, n)? && compare(n, op2, value(b)?)?)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENV: Env = Env {
        width: 640.0,
        height: 360.0,
        scale: 2.0,
    };

    #[test]
    fn sizes_ratios_and_types() {
        assert!(matches("(min-width: 600px)", &ENV));
        assert!(!matches("(min-width: 641px)", &ENV));
        assert!(matches("screen and (max-width: 40em)", &ENV));
        assert!(!matches("print", &ENV));
        assert!(matches("not print", &ENV));
        assert!(matches("only screen and (orientation: landscape)", &ENV));
        assert!(matches("(min-aspect-ratio: 16/9)", &ENV));
        assert!(!matches("(min-aspect-ratio: 17/9)", &ENV));
        assert!(matches("(width >= 600px)", &ENV));
        assert!(matches("(400px < width <= 640px)", &ENV));
        assert!(matches("(-webkit-min-device-pixel-ratio: 1.5)", &ENV));
        assert!(matches("(min-resolution: 192dpi)", &ENV));
        assert!(matches("print, (max-height: 400px)", &ENV));
        assert!(matches("", &ENV));
    }

    #[test]
    fn preferences_and_unknowns() {
        assert!(matches("(prefers-color-scheme: light)", &ENV));
        assert!(!matches("(prefers-color-scheme: dark)", &ENV));
        assert!(matches("(prefers-reduced-motion: no-preference)", &ENV));
        assert!(!matches("(prefers-reduced-motion)", &ENV));
        assert!(matches("(pointer: fine) and (hover: hover)", &ENV));
        assert!(matches("(hover)", &ENV));
        assert!(!matches("(made-up-feature: 1)", &ENV));
        assert!(!matches("nonsense", &ENV));
        assert!(matches("not all and (monochrome)", &ENV));
        assert!(matches("(not (hover: none))", &ENV));
        assert!(matches("((hover: none) or (pointer: fine))", &ENV));
    }
}
