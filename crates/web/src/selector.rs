//! CSS selectors for scripts: `querySelector`, `matches` and `closest`.
//!
//! Selectors Level 4 as far as a page without layout can answer: type,
//! universal, id, class and attribute selectors (with `*|` and `|`
//! namespace prefixes), the four combinators, selector lists, `:not()`,
//! forgiving `:is()` and `:where()`, `:has()`, the structural
//! pseudo-classes (with `of S`), `:scope`, and the element states the
//! engine tracks: focus, hover, the pressed element and checkedness. State
//! the engine does not have (visited links, form validity…) matches
//! nothing; a pseudo-element makes its selector match nothing, as in a
//! browser's `querySelector`. Anything else is a syntax error, which the
//! bindings throw as `SyntaxError`.
//!
//! Parsing and matching recurse over the selector's nesting, so both are
//! bounded: past [`MAX_NESTING`] functional pseudo-classes or
//! [`MAX_COMPOUNDS`] compounds a selector is refused as a syntax error
//! rather than allowed to exhaust the stack.

use crate::dom::{Dom, NodeData, NodeId, ns};

/// The deepest nesting of `:not()`, `:is()`, `:where()`, `:has()` and
/// `:nth-*(… of S)` a selector may have.
pub const MAX_NESTING: usize = 64;

/// The most compounds (parts between combinators) a selector may have.
pub const MAX_COMPOUNDS: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct SelectorList(Vec<Complex>);

/// Compounds joined by combinators, left to right.
#[derive(Clone, Debug, PartialEq)]
struct Complex {
    first: Compound,
    rest: Vec<(Combinator, Compound)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Compound {
    simple: Vec<Simple>,
    /// Has a pseudo-element: matches no element.
    pseudo_element: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Simple {
    Type(String),
    /// `|name` or `|*`: an element in no namespace.
    NoNamespace,
    Id(String),
    Class(String),
    Attr {
        name: String,
        /// `[*|name]`: in any namespace; otherwise only in none.
        any_namespace: bool,
        test: Option<(AttrOp, String)>,
        case_insensitive: bool,
    },
    Not(SelectorList),
    Is(SelectorList),
    /// Relative selectors, each starting with [`Simple::Anchor`].
    Has(SelectorList),
    /// The element `:has()` is being tested on; never parsed.
    Anchor,
    /// `:nth-child(an+b of S)` and friends.
    Nth {
        a: i64,
        b: i64,
        from_end: bool,
        of_type: bool,
        of: Option<SelectorList>,
    },
    OnlyChild,
    OnlyOfType,
    Empty,
    Root,
    Scope,
    Link,
    Checked,
    Disabled,
    Enabled,
    Defined,
    Hover,
    Active,
    Focus,
    FocusWithin,
    FocusVisible,
    /// A state the engine never has (`:visited`, `:invalid`…).
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttrOp {
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SyntaxError;

/// The element states selectors can ask about, as the page has them now.
#[derive(Clone, Copy, Default)]
pub struct State<'a> {
    /// `document.activeElement`, unless that is the body.
    pub focused: Option<NodeId>,
    /// The focus came from the keyboard or script, not a pointer press.
    pub focus_visible: bool,
    /// The element under the pointer.
    pub hovered: Option<NodeId>,
    /// The element a pressed button went down on.
    pub active: Option<NodeId>,
    /// An input's checkedness, where script or the person changed it.
    pub checked: Option<&'a dyn Fn(NodeId) -> Option<bool>>,
}

/// What one match is made against.
struct Ctx<'a, 'b> {
    dom: &'a Dom,
    scope: Option<NodeId>,
    anchor: Option<NodeId>,
    state: &'a State<'b>,
}

impl SelectorList {
    pub fn parse(text: &str) -> Result<Self, SyntaxError> {
        let mut p = Parser {
            chars: without_comments(text),
            at: 0,
            depth: 0,
            in_has: false,
            compounds: 0,
        };
        let list = p.list(false, false)?;
        p.space();
        if p.at != p.chars.len() {
            return Err(SyntaxError);
        }
        Ok(list)
    }

    /// Whether element `el` matches, with `scope` as `:scope`.
    pub fn matches(&self, dom: &Dom, el: NodeId, scope: Option<NodeId>, state: &State<'_>) -> bool {
        let cx = Ctx {
            dom,
            scope,
            anchor: None,
            state,
        };
        self.matches_in(&cx, el)
    }

    fn matches_in(&self, cx: &Ctx<'_, '_>, el: NodeId) -> bool {
        self.0.iter().any(|c| complex_matches(cx, c, el))
    }

    /// The elements under `root` (not `root` itself) that match, in tree
    /// order; `root` is `:scope`.
    pub fn query_all(&self, dom: &Dom, root: NodeId, state: &State<'_>) -> Vec<NodeId> {
        let scope = scope_of(dom, root);
        dom.descendants(root)
            .skip(1)
            .filter(|&n| is_element(dom, n) && self.matches(dom, n, scope, state))
            .collect()
    }

    pub fn query_first(&self, dom: &Dom, root: NodeId, state: &State<'_>) -> Option<NodeId> {
        let scope = scope_of(dom, root);
        dom.descendants(root)
            .skip(1)
            .find(|&n| is_element(dom, n) && self.matches(dom, n, scope, state))
    }
}

/// `:scope` for a query from `root`: the element itself, or a document's
/// root element.
fn scope_of(dom: &Dom, root: NodeId) -> Option<NodeId> {
    match dom.node(root).data {
        NodeData::Element(_) => Some(root),
        NodeData::Document(_) => dom.document_element(root),
        _ => None,
    }
}

fn is_element(dom: &Dom, n: NodeId) -> bool {
    matches!(dom.node(n).data, NodeData::Element(_))
}

/// The selector's characters with CSS comments taken out (not inside
/// strings).
fn without_comments(text: &str) -> Vec<char> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    let mut quote = None;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) => {
                if c == '\\' && i + 1 < chars.len() {
                    out.push(c);
                    i += 1;
                } else if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '\\' && i + 1 < chars.len() => {
                out.push(c);
                i += 1;
            }
            None if c == '/' && chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
                continue;
            }
            None => {}
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    /// Functional pseudo-classes open around the current position.
    depth: usize,
    /// Inside `:has()`, where another `:has()` is not allowed.
    in_has: bool,
    /// Compounds parsed so far.
    compounds: usize,
}

/// The pseudo-elements a selector may name; vendor ones go by prefix.
const PSEUDO_ELEMENTS: &[&str] = &[
    "before",
    "after",
    "first-line",
    "first-letter",
    "marker",
    "placeholder",
    "selection",
    "backdrop",
    "file-selector-button",
    "cue",
    "cue-region",
    "grammar-error",
    "spelling-error",
    "target-text",
    "highlight",
    "part",
    "slotted",
    "view-transition",
    "view-transition-group",
    "view-transition-image-pair",
    "view-transition-old",
    "view-transition-new",
    "details-content",
    "picker",
    "scroll-marker",
    "scroll-marker-group",
    "column",
];

/// The pseudo-classes allowed after a pseudo-element.
const USER_ACTION: &[&str] = &["hover", "active", "focus", "focus-visible", "focus-within"];

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.at + n).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    /// Skip white space; true if there was some.
    fn space(&mut self) -> bool {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'))
        {
            self.at += 1;
        }
        self.at > start
    }

    /// Run `f` one nesting level deeper, refusing past [`MAX_NESTING`].
    fn nested<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, SyntaxError>,
    ) -> Result<T, SyntaxError> {
        if self.depth >= MAX_NESTING {
            return Err(SyntaxError);
        }
        self.depth += 1;
        let out = f(self);
        self.depth -= 1;
        out
    }

    /// A selector list, up to the end or (inside a function) a `)`. A
    /// forgiving list (`:is()`, `:where()`) drops the selectors it cannot
    /// parse instead of failing.
    fn list(&mut self, nested: bool, forgiving: bool) -> Result<SelectorList, SyntaxError> {
        let mut out = Vec::new();
        loop {
            self.space();
            let start = self.at;
            match self.complex() {
                Ok(c) => out.push(c),
                Err(e) if !forgiving => return Err(e),
                Err(_) => {
                    self.at = start;
                    self.skip_to_list_end()?;
                }
            }
            self.space();
            if self.eat(',') {
                continue;
            }
            match self.peek() {
                None => break,
                Some(')') if nested => break,
                _ if forgiving => self.skip_to_list_end()?,
                _ => return Err(SyntaxError),
            }
            if self.eat(',') {
                continue;
            }
            break;
        }
        Ok(SelectorList(out))
    }

    /// Skip to the next `,` or `)` outside brackets, not eating it.
    fn skip_to_list_end(&mut self) -> Result<(), SyntaxError> {
        let mut depth = 0usize;
        let mut quote = None;
        while let Some(c) = self.peek() {
            match (quote, c) {
                (Some(_), '\\') => self.at += 1,
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '\\') => self.at += 1,
                (None, '(' | '[') => depth += 1,
                (None, ')' | ']') if depth > 0 => depth -= 1,
                (None, ')') => return Ok(()),
                (None, ',') if depth == 0 => return Ok(()),
                _ => {}
            }
            self.at += 1;
        }
        Ok(())
    }

    fn combinator(&mut self) -> Option<Combinator> {
        let had_space = self.space();
        let c = match self.peek() {
            Some('>') => Combinator::Child,
            Some('+') => Combinator::NextSibling,
            Some('~') => Combinator::SubsequentSibling,
            Some(c) if had_space && c != ',' && c != ')' => return Some(Combinator::Descendant),
            _ => return None,
        };
        self.at += 1;
        self.space();
        Some(c)
    }

    /// A leading combinator, as `:has()` allows.
    fn leading_combinator(&mut self) -> Combinator {
        let c = match self.peek() {
            Some('>') => Combinator::Child,
            Some('+') => Combinator::NextSibling,
            Some('~') => Combinator::SubsequentSibling,
            _ => return Combinator::Descendant,
        };
        self.at += 1;
        self.space();
        c
    }

    fn complex(&mut self) -> Result<Complex, SyntaxError> {
        let first = self.compound()?;
        let mut rest = Vec::new();
        while let Some(c) = self.combinator() {
            rest.push((c, self.compound()?));
        }
        Ok(Complex { first, rest })
    }

    fn compound(&mut self) -> Result<Compound, SyntaxError> {
        self.compounds += 1;
        if self.compounds > MAX_COMPOUNDS {
            return Err(SyntaxError);
        }
        let mut out = Compound::default();
        let start = self.at;
        // A type or universal selector may only come first, with an
        // optional `*|` (any namespace) or `|` (no namespace) before it.
        let no_namespace = if self.peek() == Some('|') && self.peek_at(1) != Some('=') {
            self.at += 1;
            true
        } else if self.peek() == Some('*')
            && self.peek_at(1) == Some('|')
            && self.peek_at(2) != Some('=')
        {
            self.at += 2;
            false
        } else {
            false
        };
        let prefixed = self.at > start;
        if self.eat('*') {
            if self.peek() == Some('|') && self.peek_at(1) != Some('=') {
                return Err(SyntaxError);
            }
        } else if self.starts_ident() {
            let name = self.ident()?;
            if self.peek() == Some('|') && self.peek_at(1) != Some('=') {
                // A namespace prefix: none is declared for script.
                return Err(SyntaxError);
            }
            out.simple.push(Simple::Type(name));
        } else if prefixed {
            return Err(SyntaxError);
        }
        if no_namespace {
            out.simple.push(Simple::NoNamespace);
        }
        let mut any = self.at > start;
        loop {
            match self.peek() {
                _ if out.pseudo_element && self.peek() != Some(':') => break,
                Some('#') if !out.pseudo_element => {
                    self.at += 1;
                    // An ID is a hash that starts an identifier.
                    out.simple.push(Simple::Id(self.ident()?));
                }
                Some('.') if !out.pseudo_element => {
                    self.at += 1;
                    out.simple.push(Simple::Class(self.ident()?));
                }
                Some('[') if !out.pseudo_element => {
                    self.at += 1;
                    out.simple.push(self.attribute()?);
                }
                Some(':') if self.peek_at(1) == Some(':') => {
                    if out.pseudo_element {
                        return Err(SyntaxError);
                    }
                    self.at += 2;
                    self.pseudo_element()?;
                    out.pseudo_element = true;
                }
                Some(':') => {
                    self.at += 1;
                    if out.pseudo_element {
                        let name = self.ident()?.to_ascii_lowercase();
                        if !USER_ACTION.contains(&name.as_str()) {
                            return Err(SyntaxError);
                        }
                    } else if let Some(legacy) = self.legacy_pseudo_element() {
                        self.at = legacy;
                        out.pseudo_element = true;
                    } else {
                        out.simple.push(self.pseudo_class()?);
                    }
                }
                _ => break,
            }
            any = true;
        }
        if !any {
            return Err(SyntaxError);
        }
        Ok(out)
    }

    /// After `::`: a known pseudo-element (or a vendor one), with its
    /// arguments skipped.
    fn pseudo_element(&mut self) -> Result<(), SyntaxError> {
        let name = self.ident()?.to_ascii_lowercase();
        if !(PSEUDO_ELEMENTS.contains(&name.as_str()) || name.starts_with("-webkit-")) {
            return Err(SyntaxError);
        }
        if self.eat('(') {
            self.skip_block()?;
        }
        Ok(())
    }

    /// `:before`, `:after`, `:first-line` and `:first-letter` are
    /// pseudo-elements too; where one starts here, the position after it.
    fn legacy_pseudo_element(&self) -> Option<usize> {
        for name in ["before", "after", "first-line", "first-letter"] {
            let end = self.at + name.len();
            let matches = self.chars.get(self.at..end).is_some_and(|s| {
                s.iter()
                    .zip(name.chars())
                    .all(|(a, b)| a.to_ascii_lowercase() == b)
            });
            let ends = self.chars.get(end).is_none_or(|c| {
                !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '(')
            });
            if matches && ends {
                return Some(end);
            }
        }
        None
    }

    fn attribute(&mut self) -> Result<Simple, SyntaxError> {
        self.space();
        let mut any_namespace = false;
        if self.peek() == Some('*') && self.peek_at(1) == Some('|') {
            self.at += 2;
            any_namespace = true;
        } else if self.peek() == Some('|') && self.peek_at(1) != Some('=') {
            self.at += 1;
        }
        let name = self.ident()?;
        if self.peek() == Some('|') && self.peek_at(1) != Some('=') {
            return Err(SyntaxError);
        }
        self.space();
        let op = match (self.peek(), self.peek_at(1)) {
            (Some(']'), _) => {
                self.at += 1;
                return Ok(Simple::Attr {
                    name,
                    any_namespace,
                    test: None,
                    case_insensitive: false,
                });
            }
            (Some('='), _) => {
                self.at += 1;
                AttrOp::Equals
            }
            (Some(c), Some('=')) => {
                self.at += 2;
                match c {
                    '~' => AttrOp::Includes,
                    '|' => AttrOp::DashMatch,
                    '^' => AttrOp::Prefix,
                    '$' => AttrOp::Suffix,
                    '*' => AttrOp::Substring,
                    _ => return Err(SyntaxError),
                }
            }
            _ => return Err(SyntaxError),
        };
        self.space();
        let value = match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.at += 1;
                self.string(q)?
            }
            _ => self.ident()?,
        };
        self.space();
        let mut case_insensitive = false;
        if let Some(f) = self.peek().filter(|c| c.is_ascii_alphabetic()) {
            match f.to_ascii_lowercase() {
                'i' => case_insensitive = true,
                's' => {}
                _ => return Err(SyntaxError),
            }
            self.at += 1;
            self.space();
        }
        if !self.eat(']') {
            return Err(SyntaxError);
        }
        Ok(Simple::Attr {
            name,
            any_namespace,
            test: Some((op, value)),
            case_insensitive,
        })
    }

    fn pseudo_class(&mut self) -> Result<Simple, SyntaxError> {
        let name = self.ident()?.to_ascii_lowercase();
        if self.eat('(') {
            self.space();
            let out = self.nested(|p| p.functional(&name))?;
            self.space();
            if !self.eat(')') {
                return Err(SyntaxError);
            }
            return Ok(out);
        }
        Ok(match name.as_str() {
            "first-child" => nth(0, 1, false, false),
            "last-child" => nth(0, 1, true, false),
            "first-of-type" => nth(0, 1, false, true),
            "last-of-type" => nth(0, 1, true, true),
            "only-child" => Simple::OnlyChild,
            "only-of-type" => Simple::OnlyOfType,
            "empty" => Simple::Empty,
            "root" => Simple::Root,
            "scope" => Simple::Scope,
            "link" | "any-link" => Simple::Link,
            "checked" => Simple::Checked,
            "disabled" => Simple::Disabled,
            "enabled" => Simple::Enabled,
            "defined" => Simple::Defined,
            "hover" => Simple::Hover,
            "active" => Simple::Active,
            "focus" => Simple::Focus,
            "focus-within" => Simple::FocusWithin,
            "focus-visible" => Simple::FocusVisible,
            "visited" | "target" | "fullscreen" | "modal" | "popover-open" | "playing"
            | "paused" | "picture-in-picture" | "placeholder-shown" | "autofill"
            | "indeterminate" | "default" | "required" | "optional" | "valid" | "invalid"
            | "read-only" | "read-write" | "user-invalid" | "user-valid" | "in-range"
            | "out-of-range" | "target-within" | "local-link" | "open" | "closed" => Simple::Never,
            _ => return Err(SyntaxError),
        })
    }

    /// A functional pseudo-class's argument, after `name(`.
    fn functional(&mut self, name: &str) -> Result<Simple, SyntaxError> {
        Ok(match name {
            "not" => Simple::Not(self.list(true, false)?),
            "is" | "where" | "matches" | "-webkit-any" => Simple::Is(self.list(true, true)?),
            "has" => {
                if self.in_has {
                    return Err(SyntaxError);
                }
                self.in_has = true;
                let list = self.relative_list();
                self.in_has = false;
                Simple::Has(list?)
            }
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                let of_type = name.ends_with("of-type");
                let (a, b, of) = self.an_plus_b(!of_type)?;
                Simple::Nth {
                    a,
                    b,
                    from_end: name.contains("last"),
                    of_type,
                    of,
                }
            }
            "lang" | "dir" => {
                self.skip_block_inner()?;
                Simple::Never
            }
            _ => return Err(SyntaxError),
        })
    }

    /// `:has()`'s relative selectors, each turned into a complex selector
    /// that starts at the anchor: `> p span` becomes `<anchor> > p span`.
    fn relative_list(&mut self) -> Result<SelectorList, SyntaxError> {
        let mut out = Vec::new();
        loop {
            self.space();
            let comb = self.leading_combinator();
            let c = self.complex()?;
            let mut rest = vec![(comb, c.first)];
            rest.extend(c.rest);
            out.push(Complex {
                first: Compound {
                    simple: vec![Simple::Anchor],
                    pseudo_element: false,
                },
                rest,
            });
            self.space();
            if !self.eat(',') {
                break;
            }
        }
        Ok(SelectorList(out))
    }

    /// `an+b`, `odd` or `even`, then (for `:nth-child`) `of S`.
    fn an_plus_b(
        &mut self,
        allow_of: bool,
    ) -> Result<(i64, i64, Option<SelectorList>), SyntaxError> {
        let start = self.at;
        while self.peek().is_some_and(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | ' ' | '\t' | '\n')
        }) {
            self.at += 1;
        }
        let raw: String = self.chars[start..self.at]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        let mut body = raw.as_str();
        let mut of = None;
        let at_of = (1..raw.len().saturating_sub(1)).find(|&i| {
            raw[i..].starts_with("of")
                && raw[..i].ends_with(char::is_whitespace)
                && raw[i + 2..].chars().next().is_none_or(char::is_whitespace)
        });
        if let Some(i) = at_of {
            if !allow_of {
                return Err(SyntaxError);
            }
            body = &raw[..i];
            self.at = start + i + 2;
            self.space();
            of = Some(self.list(true, false)?);
        }
        let (a, b) = parse_an_plus_b(body.trim()).ok_or(SyntaxError)?;
        Ok((a, b, of))
    }

    /// Skip to the `)` closing a block opened before, eating it.
    fn skip_block(&mut self) -> Result<(), SyntaxError> {
        self.skip_block_inner()?;
        if self.eat(')') {
            Ok(())
        } else {
            Err(SyntaxError)
        }
    }

    fn skip_block_inner(&mut self) -> Result<(), SyntaxError> {
        let mut depth = 0;
        while let Some(c) = self.peek() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => return Ok(()),
                ')' => depth -= 1,
                _ => {}
            }
            self.at += 1;
        }
        Err(SyntaxError)
    }

    fn starts_ident(&self) -> bool {
        match (self.peek(), self.peek_at(1)) {
            (Some('-'), Some(c)) => {
                c == '-' || c == '_' || c.is_ascii_alphabetic() || !c.is_ascii() || c == '\\'
            }
            (Some(c), _) if c == '_' || c.is_ascii_alphabetic() || !c.is_ascii() => true,
            (Some('\\'), Some(c)) => c != '\n',
            _ => false,
        }
    }

    fn ident(&mut self) -> Result<String, SyntaxError> {
        if !self.starts_ident() {
            return Err(SyntaxError);
        }
        Ok(self.name())
    }

    /// Name characters and escapes.
    fn name(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                self.at += 1;
                out.push(self.escape());
            } else if c == '_' || c == '-' || c.is_ascii_alphanumeric() || !c.is_ascii() {
                out.push(c);
                self.at += 1;
            } else {
                break;
            }
        }
        out
    }

    /// After a backslash: a hex escape (up to six digits and one space) or
    /// the character itself.
    fn escape(&mut self) -> char {
        let mut hex = String::new();
        while hex.len() < 6 && self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            hex.push(self.peek().unwrap_or('0'));
            self.at += 1;
        }
        if hex.is_empty() {
            let c = self.peek().unwrap_or('\u{fffd}');
            self.at += 1;
            return c;
        }
        if self.peek().is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
        u32::from_str_radix(&hex, 16)
            .ok()
            .filter(|&v| v != 0)
            .and_then(char::from_u32)
            .unwrap_or('\u{fffd}')
    }

    fn string(&mut self, quote: char) -> Result<String, SyntaxError> {
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Ok(out),
                Some(c) if c == quote => {
                    self.at += 1;
                    return Ok(out);
                }
                Some('\n') => return Err(SyntaxError),
                Some('\\') => {
                    self.at += 1;
                    if self.peek() == Some('\n') {
                        self.at += 1;
                    } else if self.peek().is_some() {
                        out.push(self.escape());
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.at += 1;
                }
            }
        }
    }
}

fn nth(a: i64, b: i64, from_end: bool, of_type: bool) -> Simple {
    Simple::Nth {
        a,
        b,
        from_end,
        of_type,
        of: None,
    }
}

/// `an+b` as CSS Syntax reads it: no space inside `an` or inside a signed
/// number, space allowed around the sign between them. Numbers past an
/// `i32` are clamped, as browsers do.
fn parse_an_plus_b(t: &str) -> Option<(i64, i64)> {
    fn int(s: &str) -> Option<i64> {
        let (sign, digits) = match s.as_bytes().first()? {
            b'+' => (1, &s[1..]),
            b'-' => (-1, &s[1..]),
            _ => (1, s),
        };
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let v = digits.parse::<i64>().unwrap_or(i64::MAX);
        Some((sign * v).clamp(i32::MIN.into(), i32::MAX.into()))
    }
    match t {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some(n) = t.find('n') else {
        return Some((0, int(t)?));
    };
    let a = match &t[..n] {
        "" | "+" => 1,
        "-" => -1,
        s => int(s)?,
    };
    let rest = t[n + 1..].trim_start();
    let b = match rest.as_bytes().first() {
        None => 0,
        Some(b'+') | Some(b'-') => {
            let digits = rest[1..].trim_start();
            if digits.starts_with(['+', '-']) {
                return None;
            }
            let v = int(digits)?;
            if rest.starts_with('-') { -v } else { v }
        }
        Some(_) => return None,
    };
    Some((a, b))
}

// Matching.

fn complex_matches(cx: &Ctx<'_, '_>, c: &Complex, el: NodeId) -> bool {
    // Right to left: the last compound must match `el`, then each
    // combinator leads to candidates for the compound before it.
    let mut parts: Vec<(&Compound, Option<Combinator>)> = vec![(&c.first, None)];
    for (comb, compound) in &c.rest {
        let last = parts.len() - 1;
        parts[last].1 = Some(*comb);
        parts.push((compound, None));
    }
    matches_from(cx, &parts, parts.len() - 1, el)
}

/// Does `el` match `parts[i]`, with everything left of it matching too?
/// Recurses once per compound, which the parser bounds.
fn matches_from(
    cx: &Ctx<'_, '_>,
    parts: &[(&Compound, Option<Combinator>)],
    i: usize,
    el: NodeId,
) -> bool {
    let dom = cx.dom;
    if !compound_matches(cx, parts[i].0, el) {
        return false;
    }
    if i == 0 {
        return true;
    }
    let comb = parts[i - 1].1.expect("a combinator between compounds");
    match comb {
        Combinator::Child => {
            parent_element(dom, el).is_some_and(|p| matches_from(cx, parts, i - 1, p))
        }
        Combinator::Descendant => {
            let mut at = parent_element(dom, el);
            while let Some(p) = at {
                if matches_from(cx, parts, i - 1, p) {
                    return true;
                }
                at = parent_element(dom, p);
            }
            false
        }
        Combinator::NextSibling => {
            prev_element(dom, el).is_some_and(|s| matches_from(cx, parts, i - 1, s))
        }
        Combinator::SubsequentSibling => {
            let mut at = prev_element(dom, el);
            while let Some(s) = at {
                if matches_from(cx, parts, i - 1, s) {
                    return true;
                }
                at = prev_element(dom, s);
            }
            false
        }
    }
}

fn parent_element(dom: &Dom, n: NodeId) -> Option<NodeId> {
    dom.parent(n).filter(|p| is_element(dom, *p))
}

fn prev_element(dom: &Dom, n: NodeId) -> Option<NodeId> {
    std::iter::successors(dom.node(n).prev_sibling, |s| dom.node(*s).prev_sibling)
        .find(|s| is_element(dom, *s))
}

fn next_element(dom: &Dom, n: NodeId) -> Option<NodeId> {
    std::iter::successors(dom.node(n).next_sibling, |s| dom.node(*s).next_sibling)
        .find(|s| is_element(dom, *s))
}

fn compound_matches(cx: &Ctx<'_, '_>, c: &Compound, el: NodeId) -> bool {
    !c.pseudo_element && c.simple.iter().all(|s| simple_matches(cx, s, el))
}

fn is_html(dom: &Dom, el: NodeId) -> bool {
    dom.node(el)
        .element()
        .is_some_and(|e| e.name.ns == ns!(html))
}

/// An attribute's value by name: lower-cased for HTML elements; in no
/// namespace unless `any_namespace`.
fn attr<'d>(dom: &'d Dom, el: NodeId, name: &str, any_namespace: bool) -> Option<&'d str> {
    let e = dom.node(el).element()?;
    let html = e.name.ns == ns!(html);
    e.attrs
        .iter()
        .find(|a| {
            let local = &*a.name.local;
            (any_namespace || a.name.ns == ns!())
                && if html {
                    local.eq_ignore_ascii_case(name)
                } else {
                    local == name
                }
        })
        .map(|a| a.value.as_str())
}

/// The elements a `:has()` relative selector starting with `comb` could
/// end on, seen from `anchor`.
fn has_candidates(dom: &Dom, anchor: NodeId, comb: Combinator) -> Vec<NodeId> {
    match comb {
        Combinator::Descendant | Combinator::Child => dom
            .descendants(anchor)
            .skip(1)
            .filter(|d| is_element(dom, *d))
            .collect(),
        Combinator::NextSibling | Combinator::SubsequentSibling => {
            std::iter::successors(next_element(dom, anchor), |s| next_element(dom, *s))
                .flat_map(|s| {
                    dom.descendants(s)
                        .filter(|d| is_element(dom, *d))
                        .collect::<Vec<_>>()
                })
                .collect()
        }
    }
}

fn simple_matches(cx: &Ctx<'_, '_>, s: &Simple, el: NodeId) -> bool {
    let dom = cx.dom;
    let Some(e) = dom.node(el).element() else {
        return false;
    };
    match s {
        Simple::Type(name) => {
            if e.name.ns == ns!(html) {
                str::eq_ignore_ascii_case(&e.name.local, name)
            } else {
                &*e.name.local == name.as_str()
            }
        }
        Simple::NoNamespace => e.name.ns == ns!(),
        Simple::Id(id) => attr(dom, el, "id", false) == Some(id.as_str()),
        Simple::Class(class) => attr(dom, el, "class", false)
            .is_some_and(|v| v.split_ascii_whitespace().any(|c| c == class)),
        Simple::Attr {
            name,
            any_namespace,
            test,
            case_insensitive,
        } => {
            let Some(value) = attr(dom, el, name, *any_namespace) else {
                return false;
            };
            let Some((op, want)) = test else {
                return true;
            };
            let (value, want) = if *case_insensitive {
                (value.to_ascii_lowercase(), want.to_ascii_lowercase())
            } else {
                (value.to_string(), want.clone())
            };
            match op {
                AttrOp::Equals => value == want,
                AttrOp::Includes => {
                    !want.is_empty()
                        && !want.contains(char::is_whitespace)
                        && value.split_ascii_whitespace().any(|v| v == want)
                }
                AttrOp::DashMatch => value == want || value.starts_with(&format!("{want}-")),
                AttrOp::Prefix => !want.is_empty() && value.starts_with(&want),
                AttrOp::Suffix => !want.is_empty() && value.ends_with(&want),
                AttrOp::Substring => !want.is_empty() && value.contains(&want),
            }
        }
        Simple::Not(list) => !list.matches_in(cx, el),
        Simple::Is(list) => list.matches_in(cx, el),
        Simple::Has(list) => {
            let inner = Ctx {
                dom,
                scope: cx.scope,
                anchor: Some(el),
                state: cx.state,
            };
            list.0.iter().any(|c| {
                let comb = c.rest.first().map_or(Combinator::Descendant, |r| r.0);
                has_candidates(dom, el, comb)
                    .into_iter()
                    .any(|d| complex_matches(&inner, c, d))
            })
        }
        Simple::Anchor => cx.anchor == Some(el),
        Simple::Nth {
            a,
            b,
            from_end,
            of_type,
            of,
        } => {
            let counts = |other: NodeId| {
                if *of_type {
                    dom.node(other).element().is_some_and(|o| o.name == e.name)
                } else {
                    of.as_ref().is_none_or(|l| l.matches_in(cx, other))
                }
            };
            if !counts(el) {
                return false;
            }
            let step = |n: NodeId| {
                if *from_end {
                    next_element(dom, n)
                } else {
                    prev_element(dom, n)
                }
            };
            // Selectors 4: an element without a parent still has a
            // position, the first.
            let index = std::iter::successors(step(el), |n| step(*n))
                .filter(|n| counts(*n))
                .count() as i64
                + 1;
            nth_matches(*a, *b, index)
        }
        Simple::OnlyChild => prev_element(dom, el).is_none() && next_element(dom, el).is_none(),
        Simple::OnlyOfType => {
            let same = |n: &NodeId| dom.node(*n).element().is_some_and(|o| o.name == e.name);
            std::iter::successors(prev_element(dom, el), |n| prev_element(dom, *n))
                .chain(std::iter::successors(next_element(dom, el), |n| {
                    next_element(dom, *n)
                }))
                .all(|n| !same(&n))
        }
        Simple::Empty => dom.children(el).all(|c| match &dom.node(c).data {
            NodeData::Element(_) => false,
            NodeData::Text(t) => t.is_empty(),
            _ => true,
        }),
        Simple::Root => dom
            .parent(el)
            .is_some_and(|p| matches!(dom.node(p).data, NodeData::Document(_))),
        Simple::Scope => match cx.scope {
            Some(s) => s == el,
            None => simple_matches(cx, &Simple::Root, el),
        },
        Simple::Link => {
            is_html(dom, el)
                && matches!(&*e.name.local, "a" | "area")
                && attr(dom, el, "href", false).is_some()
        }
        Simple::Checked => {
            is_html(dom, el)
                && match &*e.name.local {
                    "input" => {
                        attr(dom, el, "type", false).is_some_and(|t| {
                            t.eq_ignore_ascii_case("checkbox") || t.eq_ignore_ascii_case("radio")
                        }) && cx
                            .state
                            .checked
                            .and_then(|f| f(el))
                            .unwrap_or_else(|| attr(dom, el, "checked", false).is_some())
                    }
                    "option" => attr(dom, el, "selected", false).is_some(),
                    _ => false,
                }
        }
        Simple::Disabled | Simple::Enabled => {
            let form_control = is_html(dom, el)
                && matches!(
                    &*e.name.local,
                    "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
                );
            if !form_control {
                return false;
            }
            let disabled = attr(dom, el, "disabled", false).is_some();
            (*s == Simple::Disabled) == disabled
        }
        Simple::Defined => !(is_html(dom, el) && e.name.local.contains('-')),
        Simple::Hover => cx
            .state
            .hovered
            .is_some_and(|h| dom.is_inclusive_ancestor(el, h)),
        Simple::Active => cx
            .state
            .active
            .is_some_and(|a| dom.is_inclusive_ancestor(el, a)),
        Simple::Focus => cx.state.focused == Some(el),
        Simple::FocusWithin => cx
            .state
            .focused
            .is_some_and(|f| dom.is_inclusive_ancestor(el, f)),
        Simple::FocusVisible => cx.state.focus_visible && cx.state.focused == Some(el),
        Simple::Never => false,
    }
}

/// Whether the 1-based `index` is `a*n + b` for some n ≥ 0. `a` and `b`
/// are within `i32`, so nothing here overflows.
fn nth_matches(a: i64, b: i64, index: i64) -> bool {
    if a == 0 {
        return index == b;
    }
    let diff = index - b;
    diff % a == 0 && diff / a >= 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::parse_inert;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn doc(html: &str) -> (Rc<RefCell<Dom>>, NodeId) {
        let dom = Rc::new(RefCell::new(Dom::new()));
        let d = dom.borrow_mut().create_document(None);
        parse_inert(&dom, d, html);
        (dom, d)
    }

    fn ids(dom: &Dom, doc: NodeId, sel: &str) -> Vec<String> {
        SelectorList::parse(sel)
            .unwrap_or_else(|_| panic!("{sel} should parse"))
            .query_all(dom, doc, &State::default())
            .into_iter()
            .map(|n| dom.attribute(n, "id").unwrap_or("?").to_string())
            .collect()
    }

    const PAGE: &str = r#"<div id=a class="x y"><span id=b class=y data-k="v-w"></span><p id=c></p>
        <span id=d lang=en-GB></span></div><ul id=e><li id=f></li><li id=g class=x></li><li id=h></li></ul>
        <svg id=s><rect id=r></rect></svg><input id=i type=checkbox checked disabled>"#;

    #[test]
    fn simple_selectors_and_combinators() {
        let (dom, d) = doc(PAGE);
        let dom = dom.borrow();
        assert_eq!(ids(&dom, d, "#a"), ["a"]);
        assert_eq!(ids(&dom, d, ".y"), ["a", "b"]);
        assert_eq!(ids(&dom, d, "div.x.y"), ["a"]);
        assert_eq!(ids(&dom, d, "SPAN"), ["b", "d"]);
        assert_eq!(ids(&dom, d, "div > span"), ["b", "d"]);
        assert_eq!(ids(&dom, d, "div span"), ["b", "d"]);
        assert_eq!(ids(&dom, d, "span + p"), ["c"]);
        assert_eq!(ids(&dom, d, "#b ~ span"), ["d"]);
        assert_eq!(ids(&dom, d, "#b, #c"), ["b", "c"]);
        assert_eq!(ids(&dom, d, "rect"), ["r"]);
        assert_eq!(ids(&dom, d, "svg > *"), ["r"]);
        assert_eq!(ids(&dom, d, "*").len(), 14);
    }

    #[test]
    fn attribute_selectors() {
        let (dom, d) = doc(PAGE);
        let dom = dom.borrow();
        assert_eq!(ids(&dom, d, "[data-k]"), ["b"]);
        assert_eq!(ids(&dom, d, "[data-k=v-w]"), ["b"]);
        assert_eq!(ids(&dom, d, "[data-k='V-W' i]"), ["b"]);
        assert_eq!(ids(&dom, d, "[data-k^=v]"), ["b"]);
        assert_eq!(ids(&dom, d, "[data-k$=\"w\"]"), ["b"]);
        assert_eq!(ids(&dom, d, "[data-k*=\"-\"]"), ["b"]);
        assert_eq!(ids(&dom, d, "[class~=x]"), ["a", "g"]);
        assert_eq!(ids(&dom, d, "[lang|=en]"), ["d"]);
        assert_eq!(ids(&dom, d, "[DATA-K]"), ["b"]);
    }

    #[test]
    fn pseudo_classes() {
        let (dom, d) = doc(PAGE);
        let dom = dom.borrow();
        assert_eq!(ids(&dom, d, "li:first-child"), ["f"]);
        assert_eq!(ids(&dom, d, "li:last-child"), ["h"]);
        assert_eq!(ids(&dom, d, "li:nth-child(2)"), ["g"]);
        assert_eq!(ids(&dom, d, "li:nth-child(odd)"), ["f", "h"]);
        assert_eq!(ids(&dom, d, "li:nth-child(2n+1)"), ["f", "h"]);
        assert_eq!(ids(&dom, d, "li:nth-last-child(1)"), ["h"]);
        assert_eq!(ids(&dom, d, "li:nth-child(-n+2)"), ["f", "g"]);
        assert_eq!(ids(&dom, d, "div > :nth-of-type(2)"), ["d"]);
        assert_eq!(ids(&dom, d, "li:not(.x)"), ["f", "h"]);
        assert_eq!(ids(&dom, d, ":is(p, li.x)"), ["c", "g"]);
        assert_eq!(ids(&dom, d, "div:has(> p)"), ["a"]);
        assert_eq!(ids(&dom, d, "p:empty"), ["c"]);
        assert_eq!(ids(&dom, d, "#i:checked:disabled"), ["i"]);
        assert!(ids(&dom, d, "div:hover").is_empty());
        assert!(ids(&dom, d, "div::before").is_empty());
        let root = SelectorList::parse(":root")
            .unwrap()
            .query_all(&dom, d, &State::default());
        assert_eq!(dom.node(root[0]).html_name(), Some("html"));
        let a = dom.get_element_by_id(d, "a").unwrap();
        let scoped =
            SelectorList::parse(":scope > span")
                .unwrap()
                .query_all(&dom, a, &State::default());
        assert_eq!(scoped.len(), 2);
    }

    #[test]
    fn invalid_selectors_are_errors() {
        for bad in [
            "",
            " ",
            "#",
            ".",
            "div >",
            "> div",
            "[x",
            "[x=]",
            ":nope",
            "a,",
            ",a",
            "a|b",
            ":nth-child(x)",
            "div!",
            "[x~]",
            "[x=-]",
            "#123",
            ":nth-child(1 2)",
            ":nth-child(2 n)",
            ":nth-child(+ 2)",
            "div::before.x",
            "::nope",
            "::before::after",
            ":has(:has(a))",
            ":nth-of-type(1 of p)",
            "x|div",
        ] {
            assert_eq!(SelectorList::parse(bad), Err(SyntaxError), "{bad:?}");
        }
        for good in [
            "a\\:b",
            "#\\31 23",
            "*",
            "*.x",
            "a   >   b",
            "[ x = 'y' ]",
            "::-webkit-scrollbar",
            "div::before:hover",
            "div:before",
            "*|div",
            "|div",
            "[*|href]",
            "div/* a comment */.x",
            ":is(div, ::nope, !!)",
            ":nth-child(2n + 1 of .x)",
            ":nth-child( -n+ 3 )",
        ] {
            assert!(SelectorList::parse(good).is_ok(), "{good:?}");
        }
    }

    fn all(dom: &Dom, doc: NodeId, sel: &str, state: &State<'_>) -> Vec<String> {
        SelectorList::parse(sel)
            .unwrap_or_else(|_| panic!("{sel} should parse"))
            .query_all(dom, doc, state)
            .into_iter()
            .map(|n| dom.attribute(n, "id").unwrap_or("?").to_string())
            .collect()
    }

    #[test]
    fn has_is_anchored_at_the_element() {
        let (dom, d) = doc(
            "<section id=p><div id=x><span id=s1></span></div></section><div id=y><section id=q><span id=s2></span></section></div><div id=z></div><p id=after></p>",
        );
        let dom = dom.borrow();
        // `section span` must be under the div itself, not above it.
        assert_eq!(ids(&dom, d, "div:has(section span)"), ["y"]);
        assert_eq!(ids(&dom, d, "div:has(> section span)"), ["y"]);
        assert_eq!(ids(&dom, d, "#x:has(section span)"), Vec::<String>::new());
        assert_eq!(ids(&dom, d, "div:has(+ p)"), ["z"]);
        assert_eq!(ids(&dom, d, "div:has(~ p)"), ["y", "z"]);
        assert_eq!(ids(&dom, d, ":has(> span)"), ["x", "q"]);
    }

    #[test]
    fn huge_and_deep_selectors_are_refused_not_fatal() {
        let (dom, d) = doc(PAGE);
        let dom = dom.borrow();
        assert_eq!(
            ids(&dom, d, "li:nth-child(-n-2147483647)"),
            Vec::<String>::new()
        );
        assert_eq!(
            ids(&dom, d, "li:nth-child(3000000000)"),
            Vec::<String>::new()
        );
        assert_eq!(
            ids(&dom, d, "li:nth-child(-2147483648n+2147483647)"),
            Vec::<String>::new()
        );
        assert_eq!(ids(&dom, d, "li:nth-last-child(-99999999999n+1)"), ["h"]);
        let deep = format!("{}a{}", ":not(".repeat(20_000), ")".repeat(20_000));
        assert_eq!(SelectorList::parse(&deep), Err(SyntaxError));
        let ok = format!(
            "{}li{}",
            ":is(".repeat(MAX_NESTING),
            ")".repeat(MAX_NESTING)
        );
        assert_eq!(ids(&dom, d, &ok), ["f", "g", "h"]);
        assert_eq!(SelectorList::parse(&"a ".repeat(100_000)), Err(SyntaxError));
    }

    #[test]
    fn namespaces_of_and_forgiving_lists() {
        let (dom, d) = doc(PAGE);
        let dom = dom.borrow();
        assert_eq!(ids(&dom, d, "li:nth-child(2 of .x)"), Vec::<String>::new());
        assert_eq!(ids(&dom, d, "li:nth-child(1 of .x)"), ["g"]);
        assert_eq!(ids(&dom, d, ":is(li.x, ::nope, )"), ["g"]);
        assert_eq!(ids(&dom, d, "*|rect"), ["r"]);
        assert_eq!(ids(&dom, d, "|rect"), Vec::<String>::new());
        assert_eq!(ids(&dom, d, "[DATA-K='V-W' i]"), ["b"]);
    }

    #[test]
    fn state_and_detached_structure() {
        let (dom, d) = doc(PAGE);
        let mut dom = dom.borrow_mut();
        let g = dom.get_element_by_id(d, "g").unwrap();
        let i = dom.get_element_by_id(d, "i").unwrap();
        let unchecked = |n: NodeId| (n == i).then_some(false);
        let state = State {
            focused: Some(g),
            focus_visible: false,
            hovered: Some(g),
            active: None,
            checked: Some(&unchecked),
        };
        assert_eq!(all(&dom, d, ":focus", &state), ["g"]);
        assert_eq!(all(&dom, d, "ul:focus-within", &state), ["e"]);
        assert_eq!(all(&dom, d, ":focus-visible", &state), Vec::<String>::new());
        assert_eq!(all(&dom, d, "ul:hover, li:hover", &state), ["e", "g"]);
        assert_eq!(all(&dom, d, ":checked", &state), Vec::<String>::new());
        assert_eq!(all(&dom, d, ":checked", &State::default()), ["i"]);
        let lone = dom.create_html_element(d, "p");
        let list = SelectorList::parse(":first-child:last-child:only-of-type").unwrap();
        assert!(list.matches(&dom, lone, None, &State::default()));
    }
}
