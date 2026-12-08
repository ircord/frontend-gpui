//! CSS values as inline styles keep them: each property's value is
//! checked before it is stored, as browsers refuse what does not parse.
//! Properties with a simple grammar (lengths, colours, keywords, numbers)
//! are checked against it and written back the way browsers serialize
//! them (`0` as `0px`, `#f00` as `rgb(255, 0, 0)`, keywords in lower
//! case); the box shorthands (`margin`, `padding`, `inset` and the border
//! sides) are expanded into their longhands. For the rest only the syntax
//! is checked (balanced brackets and quotes, no `;` or `!` outside them),
//! and the miss is counted (`Diagnostics::unimplemented`).

/// The properties inline styles know: the camel-cased and dashed
/// attributes of `CSSStyleDeclaration`.
pub const PROPERTIES: &[&str] = &[
    "align-content",
    "align-items",
    "align-self",
    "all",
    "animation",
    "animation-delay",
    "animation-direction",
    "animation-duration",
    "animation-fill-mode",
    "animation-iteration-count",
    "animation-name",
    "animation-play-state",
    "animation-timing-function",
    "appearance",
    "aspect-ratio",
    "backdrop-filter",
    "backface-visibility",
    "background",
    "background-attachment",
    "background-blend-mode",
    "background-clip",
    "background-color",
    "background-image",
    "background-origin",
    "background-position",
    "background-position-x",
    "background-position-y",
    "background-repeat",
    "background-size",
    "block-size",
    "border",
    "border-block",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-image",
    "border-inline",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-width",
    "bottom",
    "box-shadow",
    "box-sizing",
    "caret-color",
    "clear",
    "clip",
    "clip-path",
    "color",
    "column-gap",
    "contain",
    "container",
    "content",
    "cursor",
    "direction",
    "display",
    "fill",
    "fill-opacity",
    "filter",
    "flex",
    "flex-basis",
    "flex-direction",
    "flex-flow",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font",
    "font-family",
    "font-feature-settings",
    "font-size",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-variation-settings",
    "font-weight",
    "gap",
    "grid-area",
    "grid-template-columns",
    "grid-template-rows",
    "height",
    "inline-size",
    "inset",
    "isolation",
    "justify-content",
    "justify-items",
    "justify-self",
    "left",
    "letter-spacing",
    "line-clamp",
    "line-height",
    "list-style",
    "margin",
    "margin-block",
    "margin-bottom",
    "margin-inline",
    "margin-left",
    "margin-right",
    "margin-top",
    "mask",
    "mask-image",
    "mask-position",
    "mask-repeat",
    "mask-size",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "mix-blend-mode",
    "object-fit",
    "object-position",
    "opacity",
    "order",
    "outline",
    "outline-color",
    "outline-offset",
    "outline-style",
    "outline-width",
    "overflow",
    "overflow-anchor",
    "overflow-wrap",
    "overflow-x",
    "overflow-y",
    "overscroll-behavior",
    "padding",
    "padding-block",
    "padding-bottom",
    "padding-inline",
    "padding-left",
    "padding-right",
    "padding-top",
    "perspective",
    "perspective-origin",
    "pointer-events",
    "position",
    "quotes",
    "resize",
    "right",
    "rotate",
    "row-gap",
    "scale",
    "scroll-behavior",
    "scrollbar-width",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-opacity",
    "stroke-width",
    "tab-size",
    "table-layout",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-overflow",
    "text-shadow",
    "text-transform",
    "top",
    "touch-action",
    "transform",
    "transform-origin",
    "transform-style",
    "transition",
    "transition-delay",
    "transition-duration",
    "transition-property",
    "transition-timing-function",
    "translate",
    "unicode-bidi",
    "user-select",
    "vertical-align",
    "visibility",
    "white-space",
    "width",
    "will-change",
    "word-break",
    "word-spacing",
    "word-wrap",
    "writing-mode",
    "z-index",
    "zoom",
    "-webkit-appearance",
    "-webkit-box-orient",
    "-webkit-line-clamp",
    "-webkit-mask-image",
    "-webkit-transform",
    "-webkit-transition",
    "-webkit-user-select",
    "-webkit-font-smoothing",
    "-webkit-tap-highlight-color",
    "-webkit-backdrop-filter",
];

/// Vendor-prefixed names that stand for the standard property.
const ALIASES: &[(&str, &str)] = &[
    ("-webkit-appearance", "appearance"),
    ("-webkit-mask-image", "mask-image"),
    ("-webkit-transform", "transform"),
    ("-webkit-transition", "transition"),
    ("-webkit-user-select", "user-select"),
    ("-webkit-backdrop-filter", "backdrop-filter"),
];

const NAMED_COLORS: &[&str] = &[
    "aliceblue",
    "antiquewhite",
    "aqua",
    "aquamarine",
    "azure",
    "beige",
    "bisque",
    "black",
    "blanchedalmond",
    "blue",
    "blueviolet",
    "brown",
    "burlywood",
    "cadetblue",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "cornsilk",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "firebrick",
    "floralwhite",
    "forestgreen",
    "fuchsia",
    "gainsboro",
    "ghostwhite",
    "gold",
    "goldenrod",
    "gray",
    "green",
    "greenyellow",
    "grey",
    "honeydew",
    "hotpink",
    "indianred",
    "indigo",
    "ivory",
    "khaki",
    "lavender",
    "lavenderblush",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightcyan",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lightyellow",
    "lime",
    "limegreen",
    "linen",
    "magenta",
    "maroon",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mintcream",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "navy",
    "oldlace",
    "olive",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "purple",
    "rebeccapurple",
    "red",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "seashell",
    "sienna",
    "silver",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "snow",
    "springgreen",
    "steelblue",
    "tan",
    "teal",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "wheat",
    "white",
    "whitesmoke",
    "yellow",
    "yellowgreen",
    "transparent",
    "currentcolor",
];

/// Shorthands for the four sides, with their longhands in order (top,
/// right, bottom, left).
const BOX: &[(&str, [&str; 4])] = &[
    (
        "margin",
        ["margin-top", "margin-right", "margin-bottom", "margin-left"],
    ),
    (
        "padding",
        [
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
        ],
    ),
    ("inset", ["top", "right", "bottom", "left"]),
    (
        "border-width",
        [
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
        ],
    ),
    (
        "border-style",
        [
            "border-top-style",
            "border-right-style",
            "border-bottom-style",
            "border-left-style",
        ],
    ),
    (
        "border-color",
        [
            "border-top-color",
            "border-right-color",
            "border-bottom-color",
            "border-left-color",
        ],
    ),
];

/// How a value is checked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A length or percentage, or `auto` when `auto` is true.
    Length {
        auto: bool,
        negative: bool,
    },
    Color,
    Keywords(&'static [&'static str]),
    Number {
        integer: bool,
        auto: bool,
        percent: bool,
    },
    /// Only the syntax is checked.
    Any,
}

const DISPLAY: &[&str] = &[
    "none",
    "block",
    "inline",
    "inline-block",
    "flex",
    "inline-flex",
    "grid",
    "inline-grid",
    "flow-root",
    "contents",
    "table",
    "inline-table",
    "table-row",
    "table-cell",
    "table-column",
    "table-row-group",
    "table-header-group",
    "table-footer-group",
    "table-column-group",
    "table-caption",
    "list-item",
    "ruby",
    "-webkit-box",
    "-webkit-inline-box",
    "math",
];
const BORDER_STYLES: &[&str] = &[
    "none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset",
];
const OVERFLOW: &[&str] = &["visible", "hidden", "clip", "scroll", "auto", "overlay"];

fn kind(name: &str) -> Kind {
    let length = Kind::Length {
        auto: true,
        negative: true,
    };
    let size = Kind::Length {
        auto: true,
        negative: false,
    };
    let padding = Kind::Length {
        auto: false,
        negative: false,
    };
    match name {
        "width" | "height" | "block-size" | "inline-size" | "flex-basis" => size,
        "min-width" | "min-height" => size,
        "max-width" | "max-height" => Kind::Length {
            auto: false,
            negative: false,
        },
        "top" | "right" | "bottom" | "left" | "margin-top" | "margin-right" | "margin-bottom"
        | "margin-left" => length,
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" | "row-gap"
        | "column-gap" | "outline-offset" => padding,
        "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width"
        | "outline-width" => padding,
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-left-radius"
        | "border-bottom-right-radius"
        | "text-indent"
        | "letter-spacing"
        | "word-spacing"
        | "font-size"
        | "stroke-width"
        | "stroke-dashoffset"
        | "perspective" => Kind::Any,
        "color"
        | "background-color"
        | "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color"
        | "outline-color"
        | "caret-color"
        | "-webkit-tap-highlight-color" => Kind::Color,
        "display" => Kind::Keywords(DISPLAY),
        "position" => Kind::Keywords(&["static", "relative", "absolute", "fixed", "sticky"]),
        "visibility" => Kind::Keywords(&["visible", "hidden", "collapse"]),
        "overflow-x" | "overflow-y" => Kind::Keywords(OVERFLOW),
        "pointer-events" => Kind::Keywords(&[
            "auto",
            "none",
            "visiblepainted",
            "visiblefill",
            "visiblestroke",
            "visible",
            "painted",
            "fill",
            "stroke",
            "all",
            "bounding-box",
        ]),
        "box-sizing" => Kind::Keywords(&["content-box", "border-box"]),
        "border-top-style"
        | "border-right-style"
        | "border-bottom-style"
        | "border-left-style"
        | "outline-style" => Kind::Keywords(BORDER_STYLES),
        "white-space" => Kind::Keywords(&[
            "normal",
            "pre",
            "nowrap",
            "pre-wrap",
            "pre-line",
            "break-spaces",
        ]),
        "text-align" => Kind::Keywords(&[
            "start",
            "end",
            "left",
            "right",
            "center",
            "justify",
            "match-parent",
            "-webkit-center",
        ]),
        "clear" => Kind::Keywords(&[
            "none",
            "left",
            "right",
            "both",
            "inline-start",
            "inline-end",
        ]),
        "float" => Kind::Keywords(&["none", "left", "right", "inline-start", "inline-end"]),
        "object-fit" => Kind::Keywords(&["fill", "contain", "cover", "none", "scale-down"]),
        "user-select" => Kind::Keywords(&["auto", "text", "none", "contain", "all"]),
        "flex-direction" => Kind::Keywords(&["row", "row-reverse", "column", "column-reverse"]),
        "flex-wrap" => Kind::Keywords(&["nowrap", "wrap", "wrap-reverse"]),
        "resize" => Kind::Keywords(&["none", "both", "horizontal", "vertical", "block", "inline"]),
        "table-layout" => Kind::Keywords(&["auto", "fixed"]),
        "backface-visibility" => Kind::Keywords(&["visible", "hidden"]),
        "opacity" | "fill-opacity" | "stroke-opacity" => Kind::Number {
            integer: false,
            auto: false,
            percent: true,
        },
        "flex-grow" | "flex-shrink" => Kind::Number {
            integer: false,
            auto: false,
            percent: false,
        },
        "z-index" => Kind::Number {
            integer: true,
            auto: true,
            percent: false,
        },
        "order" => Kind::Number {
            integer: true,
            auto: false,
            percent: false,
        },
        _ => Kind::Any,
    }
}

/// The name a property is kept under: custom properties as written, the
/// rest in lower case with vendor aliases resolved; `None` for a name
/// inline styles do not know.
pub fn property(name: &str) -> Option<String> {
    let name = name.trim();
    if name.starts_with("--") && name.len() > 2 {
        return Some(name.to_string());
    }
    let lower = name.to_ascii_lowercase();
    if let Some((_, to)) = ALIASES.iter().find(|(from, _)| *from == lower) {
        return Some((*to).to_string());
    }
    PROPERTIES.contains(&lower.as_str()).then_some(lower)
}

/// The box shorthand `name` is, with its longhands.
pub fn box_longhands(name: &str) -> Option<[&'static str; 4]> {
    BOX.iter().find(|(s, _)| *s == name).map(|(_, l)| *l)
}

/// The box shorthands, for serializing.
pub fn box_shorthands() -> impl Iterator<Item = (&'static str, [&'static str; 4])> {
    BOX.iter().copied()
}

const GLOBAL: &[&str] = &["inherit", "initial", "unset", "revert", "revert-layer"];

/// Balanced brackets and quotes, and no `;`, `!`, `{` or `}` outside them.
pub fn syntax_ok(value: &str) -> bool {
    let mut stack = Vec::new();
    let mut quote = None;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => match c {
                '\\' => {
                    chars.next();
                }
                '\n' => return false,
                c if c == q => quote = None,
                _ => {}
            },
            None => match c {
                '"' | '\'' => quote = Some(c),
                '\\' => {
                    chars.next();
                }
                '(' => stack.push(')'),
                '[' => stack.push(']'),
                ')' | ']' => {
                    if stack.pop() != Some(c) {
                        return false;
                    }
                }
                ';' | '!' | '{' | '}' if stack.is_empty() => return false,
                '{' | '}' => return false,
                _ => {}
            },
        }
    }
    stack.is_empty() && quote.is_none()
}

/// A checked value for `name`, written as browsers write it back; `None`
/// when browsers would refuse it. The flag says whether the grammar was
/// checked, or only the syntax.
pub fn check(name: &str, value: &str) -> Option<(String, bool)> {
    let value = value.trim();
    if value.is_empty() || !syntax_ok(value) {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if GLOBAL.contains(&lower.as_str()) {
        return Some((lower, true));
    }
    if name.starts_with("--") {
        return Some((value.to_string(), true));
    }
    // A variable is checked once substituted, which is layout's work.
    if lower.contains("var(") {
        return Some((value.to_string(), true));
    }
    let checked = match kind(name) {
        Kind::Length { auto, negative } => length(value, auto, negative),
        Kind::Color => color(value),
        Kind::Keywords(words) => words.contains(&lower.as_str()).then_some(lower),
        Kind::Number {
            integer,
            auto,
            percent,
        } => number(value, integer, auto, percent),
        Kind::Any => return Some((value.to_string(), false)),
    };
    checked.map(|v| (v, true))
}

/// One value per side, for a box shorthand: 1 to 4 checked values,
/// expanded to top, right, bottom, left.
pub fn check_box(longhand: &str, value: &str) -> Option<[String; 4]> {
    let value = value.trim();
    if !syntax_ok(value) {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if GLOBAL.contains(&lower.as_str()) {
        return Some(std::array::from_fn(|_| lower.clone()));
    }
    let parts = split_values(value);
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let checked: Vec<String> = parts
        .iter()
        .map(|p| check(longhand, p).map(|(v, _)| v))
        .collect::<Option<_>>()?;
    let at = |i: usize| checked[i].clone();
    Some(match checked.len() {
        1 => [at(0), at(0), at(0), at(0)],
        2 => [at(0), at(1), at(0), at(1)],
        3 => [at(0), at(1), at(2), at(1)],
        _ => [at(0), at(1), at(2), at(3)],
    })
}

/// The shortest form of four sides, as browsers serialize a box
/// shorthand.
pub fn join_box(sides: &[String; 4]) -> String {
    let [t, r, b, l] = sides;
    if r == l {
        if t == b {
            if t == r {
                t.clone()
            } else {
                format!("{t} {r}")
            }
        } else {
            format!("{t} {r} {b}")
        }
    } else {
        format!("{t} {r} {b} {l}")
    }
}

/// Space-separated values, keeping functions and strings whole.
fn split_values(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0;
    let mut quote = None;
    for c in value.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                cur.push(c);
            }
            None => match c {
                '"' | '\'' => {
                    quote = Some(c);
                    cur.push(c);
                }
                '(' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' => {
                    depth -= 1;
                    cur.push(c);
                }
                c if c.is_whitespace() && depth == 0 => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

const UNITS: &[&str] = &[
    "px", "em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh", "vw",
    "vh", "vi", "vb", "vmin", "vmax", "svw", "svh", "svi", "svb", "svmin", "svmax", "lvw", "lvh",
    "lvi", "lvb", "lvmin", "lvmax", "dvw", "dvh", "dvi", "dvb", "dvmin", "dvmax", "cqw", "cqh",
    "cqi", "cqb", "cqmin", "cqmax", "cm", "mm", "q", "in", "pt", "pc",
];

const MATH: &[&str] = &[
    "calc(",
    "min(",
    "max(",
    "clamp(",
    "env(",
    "anchor(",
    "anchor-size(",
];

/// A number at the start of `s`, and the rest.
fn split_number(s: &str) -> Option<(f64, &str)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let start_digits = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i == start_digits || &s[start_digits..i] == "." {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && matches!(bytes[j], b'+' | b'-') {
            j += 1;
        }
        if j < bytes.len() && bytes[j].is_ascii_digit() {
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    s[..i].parse().ok().map(|n| (n, &s[i..]))
}

fn format_number(n: f64) -> String {
    let rounded = (n * 1e6).round() / 1e6;
    if rounded == rounded.trunc() {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

fn math(lower: &str) -> bool {
    MATH.iter().any(|f| lower.starts_with(f)) && lower.ends_with(')')
}

fn length(value: &str, auto: bool, negative: bool) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    if auto && lower == "auto" {
        return Some(lower);
    }
    if math(&lower) {
        return Some(lower);
    }
    let (n, unit) = split_number(&lower)?;
    if !negative && n < 0.0 {
        return None;
    }
    match unit {
        "" if n == 0.0 => Some("0px".into()),
        "%" => Some(format!("{}%", format_number(n))),
        u if UNITS.contains(&u) => Some(format!("{}{u}", format_number(n))),
        _ => None,
    }
}

fn number(value: &str, integer: bool, auto: bool, percent: bool) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    if auto && lower == "auto" {
        return Some(lower);
    }
    if math(&lower) {
        return Some(lower);
    }
    let (n, rest) = split_number(&lower)?;
    match rest {
        "" if !integer || n == n.trunc() => Some(format_number(n)),
        // Browsers keep an opacity percentage as the number it means.
        "%" if percent => Some(format_number(n / 100.0)),
        _ => None,
    }
}

fn color(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    if NAMED_COLORS.contains(&lower.as_str()) {
        return Some(lower);
    }
    if let Some(hex) = lower.strip_prefix('#') {
        let digits: Vec<u8> = hex
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect::<Option<_>>()?;
        let (r, g, b, a) = match digits.len() {
            3 => (digits[0] * 17, digits[1] * 17, digits[2] * 17, 255),
            4 => (
                digits[0] * 17,
                digits[1] * 17,
                digits[2] * 17,
                digits[3] * 17,
            ),
            6 => (
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
                255,
            ),
            8 => (
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
                digits[6] * 16 + digits[7],
            ),
            _ => return None,
        };
        return Some(if a == 255 {
            format!("rgb({r}, {g}, {b})")
        } else {
            // The shortest alpha that comes back to the same byte.
            let exact = f64::from(a) / 255.0;
            let two = (exact * 100.0).round() / 100.0;
            let alpha = if (two * 255.0).round() as u8 == a {
                two
            } else {
                (exact * 1000.0).round() / 1000.0
            };
            format!("rgba({r}, {g}, {b}, {})", format_number(alpha))
        });
    }
    const FUNCTIONS: &[&str] = &[
        "rgb(",
        "rgba(",
        "hsl(",
        "hsla(",
        "hwb(",
        "lab(",
        "lch(",
        "oklab(",
        "oklch(",
        "color(",
        "color-mix(",
        "light-dark(",
    ];
    (FUNCTIONS.iter().any(|f| lower.starts_with(f)) && lower.ends_with(')')).then_some(lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(name: &str, value: &str) -> Option<String> {
        check(name, value).map(|(v, _)| v)
    }

    #[test]
    fn values_are_checked_and_written_back_as_browsers_do() {
        assert_eq!(ok("width", "0"), Some("0px".into()));
        assert_eq!(ok("width", "12.50PX"), Some("12.5px".into()));
        assert_eq!(ok("width", "-1px"), None);
        assert_eq!(ok("top", "-1px"), Some("-1px".into()));
        assert_eq!(ok("top", "banana"), None);
        assert_eq!(
            ok("top", "calc(100% - 4px)"),
            Some("calc(100% - 4px)".into())
        );
        assert_eq!(ok("color", "RED"), Some("red".into()));
        assert_eq!(ok("color", "#f00"), Some("rgb(255, 0, 0)".into()));
        assert_eq!(
            ok("color", "#ff000080"),
            Some("rgba(255, 0, 0, 0.5)".into())
        );
        assert_eq!(ok("color", "#ff00"), Some("rgba(255, 255, 0, 0)".into()));
        assert_eq!(ok("color", "nope"), None);
        assert_eq!(ok("display", "GRID"), Some("grid".into()));
        assert_eq!(ok("display", "gird"), None);
        assert_eq!(ok("opacity", "50%"), Some("0.5".into()));
        assert_eq!(ok("z-index", "1.5"), None);
        assert_eq!(ok("z-index", "Auto"), Some("auto".into()));
        assert_eq!(ok("width", "var(--w)"), Some("var(--w)".into()));
        assert_eq!(ok("width", "INHERIT"), Some("inherit".into()));
        assert_eq!(ok("transform", "rotate(1deg)"), Some("rotate(1deg)".into()));
        assert_eq!(check("transform", "x").map(|c| c.1), Some(false));
    }

    #[test]
    fn values_cannot_carry_declarations_or_priority() {
        for bad in [
            "1px;color:red",
            "2px !important",
            "url(x",
            "\"a",
            "a}b",
            "f(;)x)",
        ] {
            assert_eq!(ok("transform", bad), None, "{bad:?}");
        }
        assert_eq!(ok("content", "\";!\""), Some("\";!\"".into()));
        assert_eq!(ok("background-image", "url(a;b)"), Some("url(a;b)".into()));
    }

    #[test]
    fn box_shorthands_expand_and_join() {
        assert_eq!(
            check_box("margin-top", "1px 2px").unwrap(),
            ["1px", "2px", "1px", "2px"].map(String::from)
        );
        assert_eq!(check_box("margin-top", "1px banana"), None);
        assert_eq!(check_box("margin-top", "1px 2px 3px 4px 5px"), None);
        assert_eq!(
            join_box(&["0px", "auto", "0px", "auto"].map(String::from)),
            "0px auto"
        );
        assert_eq!(
            join_box(&["1px", "1px", "1px", "1px"].map(String::from)),
            "1px"
        );
        assert_eq!(
            join_box(&["1px", "2px", "3px", "2px"].map(String::from)),
            "1px 2px 3px"
        );
        assert_eq!(property("WebkitTransform"), None);
        assert_eq!(property("-webkit-transform").as_deref(), Some("transform"));
        assert_eq!(
            property("Background-Color").as_deref(),
            Some("background-color")
        );
        assert_eq!(property("--Brand").as_deref(), Some("--Brand"));
        assert_eq!(property("frobnicate"), None);
    }
}
