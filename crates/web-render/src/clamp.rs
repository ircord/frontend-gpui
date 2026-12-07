//! `-webkit-line-clamp`, which Stylo parses only in Firefox's build and Blitz
//! does not lay out.
//!
//! The engine reads the page's stylesheets for `-webkit-line-clamp: N` (and
//! `line-clamp: N`) declarations and answers each with a rule of its own
//! user-agent stylesheet, `max-height: calc(N * 1lh)`, under the same
//! selector and media condition. With the `overflow: hidden` such rules
//! always come with, the box shows its first N lines. The page's DOM and
//! CSSOM do not see it: a user-agent sheet is the engine's own defaults, below
//! any author `max-height`. The ellipsis at the end of the last line is not
//! drawn.

/// The user-agent rules for every clamp in `sheets`, or an empty string.
pub(crate) fn rules_for(sheets: &[&str]) -> String {
    let mut out = String::new();
    for sheet in sheets {
        let blocks = parse_blocks(&strip_comments(sheet));
        write_rules(&blocks, &mut out);
    }
    out
}

enum Block {
    Style { selector: String, body: String },
    Group { prelude: String, blocks: Vec<Block> },
}

fn write_rules(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match block {
            Block::Style { selector, body } => {
                if let Some(lines) = clamp_lines(body) {
                    out.push_str(selector.trim());
                    out.push_str(&format!("{{max-height:calc({lines} * 1lh)}}\n"));
                }
            }
            Block::Group { prelude, blocks } => {
                let mut inner = String::new();
                write_rules(blocks, &mut inner);
                if !inner.is_empty() {
                    out.push_str(prelude.trim());
                    out.push_str("{\n");
                    out.push_str(&inner);
                    out.push_str("}\n");
                }
            }
        }
    }
}

/// N from the last `-webkit-line-clamp: N` or `line-clamp: N` in a
/// declaration block; `None` when absent or `none`.
fn clamp_lines(body: &str) -> Option<u32> {
    let mut lines = None;
    for declaration in body.split(';') {
        let Some((name, value)) = declaration.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        if name != "-webkit-line-clamp" && name != "line-clamp" {
            continue;
        }
        let value = value.trim().trim_end_matches("!important").trim();
        lines = match value.parse::<u32>() {
            Ok(n) if n > 0 => Some(n),
            _ => None,
        };
    }
    lines
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        match rest[start + 2..].find("*/") {
            Some(end) => rest = &rest[start + 2 + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Splits a stylesheet into rules. Group rules that can hold style rules
/// (`@media`, `@supports`, `@layer`, `@container`) are kept with their
/// prelude; other at-rules are skipped. Strings are respected.
fn parse_blocks(css: &str) -> Vec<Block> {
    let mut chars = css.char_indices().peekable();
    parse_list(css, &mut chars)
}

type Chars<'a> = std::iter::Peekable<std::str::CharIndices<'a>>;

fn parse_list(css: &str, chars: &mut Chars) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut prelude_start = None;
    while let Some(&(at, c)) = chars.peek() {
        match c {
            '}' => {
                chars.next();
                return blocks;
            }
            ';' => {
                // A statement at-rule such as `@import …;`.
                chars.next();
                prelude_start = None;
            }
            '{' => {
                chars.next();
                let start = prelude_start.unwrap_or(at);
                let prelude = css[start..at].trim().to_owned();
                prelude_start = None;
                let lowered = prelude.to_ascii_lowercase();
                if lowered.starts_with("@media")
                    || lowered.starts_with("@supports")
                    || lowered.starts_with("@layer")
                    || lowered.starts_with("@container")
                {
                    let inner = parse_list(css, chars);
                    blocks.push(Block::Group {
                        prelude,
                        blocks: inner,
                    });
                } else {
                    let body_start = chars.peek().map_or(css.len(), |&(i, _)| i);
                    let body_end = skip_block(chars).unwrap_or(css.len());
                    if !prelude.starts_with('@') {
                        blocks.push(Block::Style {
                            selector: prelude,
                            body: css[body_start..body_end].to_owned(),
                        });
                    }
                }
            }
            '"' | '\'' => {
                prelude_start.get_or_insert(at);
                chars.next();
                skip_string(chars, c);
            }
            _ => {
                if !c.is_whitespace() {
                    prelude_start.get_or_insert(at);
                }
                chars.next();
            }
        }
    }
    blocks
}

/// Skips to the `}` that closes the block just opened; returns its position.
fn skip_block(chars: &mut Chars) -> Option<usize> {
    let mut depth = 0;
    while let Some((at, c)) = chars.next() {
        match c {
            '{' => depth += 1,
            '}' if depth == 0 => return Some(at),
            '}' => depth -= 1,
            '"' | '\'' => skip_string(chars, c),
            _ => {}
        }
    }
    None
}

fn skip_string(chars: &mut Chars, quote: char) {
    while let Some((_, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            c if c == quote => return,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rules_for;

    #[test]
    fn a_clamped_rule_becomes_a_max_height() {
        let css = ".a{color:red}.title,.b>span{display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}";
        assert_eq!(
            rules_for(&[css]),
            ".title,.b>span{max-height:calc(2 * 1lh)}\n"
        );
    }

    #[test]
    fn media_conditions_are_kept() {
        let css = "@media (min-width:400px){.t{-webkit-line-clamp:3}.u{color:blue}}@font-face{font-family:x;src:url(\"a}b\")}.v{line-clamp:1}";
        assert_eq!(
            rules_for(&[css]),
            "@media (min-width:400px){\n.t{max-height:calc(3 * 1lh)}\n}\n.v{max-height:calc(1 * 1lh)}\n"
        );
    }

    #[test]
    fn none_and_comments_are_ignored() {
        let css = "/* .x{-webkit-line-clamp:2} */.y{-webkit-line-clamp:none}.z{content:\"{\";-webkit-line-clamp:4}";
        assert_eq!(rules_for(&[css]), ".z{max-height:calc(4 * 1lh)}\n");
    }
}
