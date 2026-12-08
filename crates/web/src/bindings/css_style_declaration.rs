//! `CSSStyleDeclaration` for inline styles (`element.style`): the
//! declarations live in the `style` attribute, parsed on each read and
//! written back on each change. Values are checked by `crate::css` before
//! they are kept; what does not parse is refused, as browsers refuse it.
//! The box shorthands are kept as their longhands and written back
//! joined; other shorthands are kept as written (and counted).

use super::Impl;
use super::generated::*;
use crate::dom::NodeId;
use crate::js::glue::{self, Error, PlatformRef, Result, Scope, Value};

/// The element whose inline style this is.
pub(crate) struct Inline(pub NodeId);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

/// Split `text` at `sep` outside brackets, quotes and comments.
fn split_top(text: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '\\' => {
                    chars.next();
                }
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                c if c == sep && depth <= 0 => {
                    out.push(&text[start..i]);
                    start = i + c.len_utf8();
                }
                _ => {}
            },
        }
    }
    out.push(&text[start..]);
    out
}

/// Remove `/* … */` comments.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// A declaration's property name as kept: a known one (`crate::css`), or
/// one script cannot reach, as the markup wrote it.
fn property(name: &str) -> String {
    crate::css::property(name).unwrap_or_else(|| name.trim().to_ascii_lowercase())
}

/// Put `value` for `name` into `decls`: replacing an earlier one, or last.
fn put(decls: &mut Vec<Declaration>, name: &str, value: String, important: bool) {
    match decls.iter_mut().find(|d| d.name == name) {
        Some(d) => {
            d.value = value;
            d.important = important;
        }
        None => decls.push(Declaration {
            name: name.to_string(),
            value,
            important,
        }),
    }
}

/// The declarations of a `style` attribute; a later one of a property
/// replaces an earlier one. Values that do not parse are dropped, box
/// shorthands become their longhands; a property script cannot name is
/// kept as written.
pub(crate) fn parse(text: &str) -> Vec<Declaration> {
    let text = strip_comments(text);
    let mut out: Vec<Declaration> = Vec::new();
    for part in split_top(&text, ';') {
        let Some((name, value)) = part.split_once(':') else {
            continue;
        };
        let name = property(name);
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let mut value = value.trim().to_string();
        let mut important = false;
        if let Some(i) = value.rfind('!')
            && value[i + 1..].trim().eq_ignore_ascii_case("important")
        {
            important = true;
            value = value[..i].trim_end().to_string();
        }
        if value.is_empty() {
            continue;
        }
        if let Some(longhands) = crate::css::box_longhands(&name) {
            if let Some(sides) = crate::css::check_box(longhands[0], &value) {
                for (l, v) in longhands.iter().zip(sides) {
                    put(&mut out, l, v, important);
                }
            }
            continue;
        }
        let value = if crate::css::property(&name).is_some() {
            match crate::css::check(&name, &value) {
                Some((v, _)) => v,
                None => continue,
            }
        } else if crate::css::syntax_ok(&value) {
            value
        } else {
            continue;
        };
        out.retain(|d| d.name != name);
        out.push(Declaration {
            name,
            value,
            important,
        });
    }
    out
}

/// A box shorthand's value, when all four longhands are set with one
/// priority.
fn joined(decls: &[Declaration], longhands: [&str; 4]) -> Option<(String, bool)> {
    let found: Vec<&Declaration> = longhands
        .iter()
        .map(|l| decls.iter().find(|d| d.name == *l))
        .collect::<Option<_>>()?;
    let important = found[0].important;
    if found.iter().any(|d| d.important != important) {
        return None;
    }
    let sides: [String; 4] = std::array::from_fn(|i| found[i].value.clone());
    Some((crate::css::join_box(&sides), important))
}

/// `cssText`: box longhands that are all set are written as their
/// shorthand, where the first of them stood.
pub(crate) fn serialize(decls: &[Declaration]) -> String {
    let mut out = Vec::new();
    let mut done: Vec<&str> = Vec::new();
    for d in decls {
        if done.contains(&d.name.as_str()) {
            continue;
        }
        let shorthand = crate::css::box_shorthands()
            .find(|(_, l)| l.contains(&d.name.as_str()))
            .and_then(|(s, l)| joined(decls, l).map(|j| (s, l, j)));
        let (name, value, important) = match shorthand {
            Some((s, l, (v, i))) => {
                done.extend(l);
                (s.to_string(), v, i)
            }
            None => (d.name.clone(), d.value.clone(), d.important),
        };
        out.push(format!(
            "{name}: {value}{};",
            if important { " !important" } else { "" }
        ));
    }
    out.join(" ")
}

fn element(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<NodeId> {
    glue::host(scope)
        .object::<Inline>(this)
        .map(|i| i.0)
        .ok_or_else(|| Error::Type("Illegal invocation".into()))
}

fn declarations(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<Vec<Declaration>> {
    let el = element(scope, this)?;
    let host = glue::host(scope);
    let dom = host.dom.borrow();
    Ok(parse(dom.attribute(el, "style").unwrap_or("")))
}

fn write(scope: &mut Scope<'_, '_>, this: PlatformRef, decls: &[Declaration]) -> Result<()> {
    let el = element(scope, this)?;
    super::attr::set_local(scope, el, "style", &serialize(decls));
    Ok(())
}

pub(crate) fn value_of(scope: &mut Scope<'_, '_>, this: PlatformRef, name: &str) -> Result<String> {
    let Some(name) = crate::css::property(name) else {
        return Ok(String::new());
    };
    let decls = declarations(scope, this)?;
    if let Some(longhands) = crate::css::box_longhands(&name) {
        return Ok(joined(&decls, longhands).map(|j| j.0).unwrap_or_default());
    }
    Ok(decls
        .into_iter()
        .find(|d| d.name == name)
        .map(|d| d.value)
        .unwrap_or_default())
}

/// `setProperty` and the property attributes: a value that does not
/// parse, an unknown property or priority leave the style as it was.
pub(crate) fn set(scope: &mut Scope<'_, '_>, this: PlatformRef, name: &str, value: &str, priority: Option<&str>) -> Result<()> {
    let Some(name) = crate::css::property(name) else {
        glue::host(scope)
            .diagnostics
            .borrow_mut()
            .unimplemented(&format!("CSSStyleDeclaration property {}", name.trim()));
        return Ok(());
    };
    let value = value.trim();
    let longhands = crate::css::box_longhands(&name);
    let mut decls = declarations(scope, this)?;
    if value.is_empty() {
        let before = decls.len();
        decls.retain(|d| d.name != name && !longhands.is_some_and(|l| l.contains(&d.name.as_str())));
        if decls.len() != before {
            write(scope, this, &decls)?;
        }
        return Ok(());
    }
    let important = match priority.unwrap_or("") {
        "" => false,
        p if p.eq_ignore_ascii_case("important") => true,
        _ => return Ok(()),
    };
    if let Some(longhands) = longhands {
        let Some(sides) = crate::css::check_box(longhands[0], value) else {
            return Ok(());
        };
        for (l, v) in longhands.iter().zip(sides) {
            put(&mut decls, l, v, important);
        }
        return write(scope, this, &decls);
    }
    let Some((value, checked)) = crate::css::check(&name, value) else {
        return Ok(());
    };
    if !checked {
        glue::host(scope)
            .diagnostics
            .borrow_mut()
            .unimplemented(&format!("CSS value check: {name}"));
    }
    put(&mut decls, &name, value, important);
    write(scope, this, &decls)
}

/// The property attributes: `get_x set_x "css-name",`.
macro_rules! properties {
    ($($get:ident $set:ident $name:literal,)*) => {
        $(
            fn $get(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
                value_of(scope, this, $name)
            }
            fn $set(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
                set(scope, this, $name, &value, None)
            }
        )*
    };
}

impl CSSStyleDeclarationImpl for Impl {
    fn get_css_text(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        Ok(serialize(&declarations(scope, this)?))
    }

    fn set_css_text(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        let decls = parse(&value);
        write(scope, this, &decls)
    }

    fn get_length(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<u32> {
        Ok(declarations(scope, this)?.len() as u32)
    }

    fn item(scope: &mut Scope<'_, '_>, this: PlatformRef, index: u32) -> Result<String> {
        Ok(declarations(scope, this)?
            .into_iter()
            .nth(index as usize)
            .map(|d| d.name)
            .unwrap_or_default())
    }

    fn get_property_value(scope: &mut Scope<'_, '_>, this: PlatformRef, property: String) -> Result<String> {
        value_of(scope, this, &property)
    }

    fn get_property_priority(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<String> {
        let Some(name) = crate::css::property(&name) else {
            return Ok(String::new());
        };
        let decls = declarations(scope, this)?;
        let important = match crate::css::box_longhands(&name) {
            Some(l) => joined(&decls, l).is_some_and(|j| j.1),
            None => decls.iter().any(|d| d.name == name && d.important),
        };
        Ok(if important { "important" } else { "" }.into())
    }

    fn set_property(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String, value: String, priority: Option<String>) -> Result<()> {
        set(scope, this, &name, &value, priority.as_deref())
    }

    fn remove_property(scope: &mut Scope<'_, '_>, this: PlatformRef, name: String) -> Result<String> {
        let old = value_of(scope, this, &name)?;
        set(scope, this, &name, "", None)?;
        Ok(old)
    }

    fn get_parent_rule<'s>(scope: &mut Scope<'s, '_>, _this: PlatformRef) -> Result<Value<'s>> {
        Ok(v8::null(scope).into())
    }

    fn get_css_float(scope: &mut Scope<'_, '_>, this: PlatformRef) -> Result<String> {
        value_of(scope, this, "float")
    }

    fn set_css_float(scope: &mut Scope<'_, '_>, this: PlatformRef, value: String) -> Result<()> {
        set(scope, this, "float", &value, None)
    }

    properties! {
        get_align_content set_align_content "align-content",
        get_align_items set_align_items "align-items",
        get_align_self set_align_self "align-self",
        get_all set_all "all",
        get_animation set_animation "animation",
        get_animation_delay set_animation_delay "animation-delay",
        get_animation_direction set_animation_direction "animation-direction",
        get_animation_duration set_animation_duration "animation-duration",
        get_animation_fill_mode set_animation_fill_mode "animation-fill-mode",
        get_animation_iteration_count set_animation_iteration_count "animation-iteration-count",
        get_animation_name set_animation_name "animation-name",
        get_animation_play_state set_animation_play_state "animation-play-state",
        get_animation_timing_function set_animation_timing_function "animation-timing-function",
        get_appearance set_appearance "appearance",
        get_aspect_ratio set_aspect_ratio "aspect-ratio",
        get_backdrop_filter set_backdrop_filter "backdrop-filter",
        get_backface_visibility set_backface_visibility "backface-visibility",
        get_background set_background "background",
        get_background_attachment set_background_attachment "background-attachment",
        get_background_blend_mode set_background_blend_mode "background-blend-mode",
        get_background_clip set_background_clip "background-clip",
        get_background_color set_background_color "background-color",
        get_background_image set_background_image "background-image",
        get_background_origin set_background_origin "background-origin",
        get_background_position set_background_position "background-position",
        get_background_position_x set_background_position_x "background-position-x",
        get_background_position_y set_background_position_y "background-position-y",
        get_background_repeat set_background_repeat "background-repeat",
        get_background_size set_background_size "background-size",
        get_block_size set_block_size "block-size",
        get_border set_border "border",
        get_border_block set_border_block "border-block",
        get_border_bottom set_border_bottom "border-bottom",
        get_border_bottom_color set_border_bottom_color "border-bottom-color",
        get_border_bottom_left_radius set_border_bottom_left_radius "border-bottom-left-radius",
        get_border_bottom_right_radius set_border_bottom_right_radius "border-bottom-right-radius",
        get_border_bottom_style set_border_bottom_style "border-bottom-style",
        get_border_bottom_width set_border_bottom_width "border-bottom-width",
        get_border_collapse set_border_collapse "border-collapse",
        get_border_color set_border_color "border-color",
        get_border_image set_border_image "border-image",
        get_border_inline set_border_inline "border-inline",
        get_border_left set_border_left "border-left",
        get_border_left_color set_border_left_color "border-left-color",
        get_border_left_style set_border_left_style "border-left-style",
        get_border_left_width set_border_left_width "border-left-width",
        get_border_radius set_border_radius "border-radius",
        get_border_right set_border_right "border-right",
        get_border_right_color set_border_right_color "border-right-color",
        get_border_right_style set_border_right_style "border-right-style",
        get_border_right_width set_border_right_width "border-right-width",
        get_border_spacing set_border_spacing "border-spacing",
        get_border_style set_border_style "border-style",
        get_border_top set_border_top "border-top",
        get_border_top_color set_border_top_color "border-top-color",
        get_border_top_left_radius set_border_top_left_radius "border-top-left-radius",
        get_border_top_right_radius set_border_top_right_radius "border-top-right-radius",
        get_border_top_style set_border_top_style "border-top-style",
        get_border_top_width set_border_top_width "border-top-width",
        get_border_width set_border_width "border-width",
        get_bottom set_bottom "bottom",
        get_box_shadow set_box_shadow "box-shadow",
        get_box_sizing set_box_sizing "box-sizing",
        get_caret_color set_caret_color "caret-color",
        get_clear set_clear "clear",
        get_clip set_clip "clip",
        get_clip_path set_clip_path "clip-path",
        get_color set_color "color",
        get_column_gap set_column_gap "column-gap",
        get_contain set_contain "contain",
        get_container set_container "container",
        get_content set_content "content",
        get_cursor set_cursor "cursor",
        get_direction set_direction "direction",
        get_display set_display "display",
        get_fill set_fill "fill",
        get_fill_opacity set_fill_opacity "fill-opacity",
        get_filter set_filter "filter",
        get_flex set_flex "flex",
        get_flex_basis set_flex_basis "flex-basis",
        get_flex_direction set_flex_direction "flex-direction",
        get_flex_flow set_flex_flow "flex-flow",
        get_flex_grow set_flex_grow "flex-grow",
        get_flex_shrink set_flex_shrink "flex-shrink",
        get_flex_wrap set_flex_wrap "flex-wrap",
        get_font set_font "font",
        get_font_family set_font_family "font-family",
        get_font_feature_settings set_font_feature_settings "font-feature-settings",
        get_font_size set_font_size "font-size",
        get_font_stretch set_font_stretch "font-stretch",
        get_font_style set_font_style "font-style",
        get_font_variant set_font_variant "font-variant",
        get_font_variation_settings set_font_variation_settings "font-variation-settings",
        get_font_weight set_font_weight "font-weight",
        get_gap set_gap "gap",
        get_grid_area set_grid_area "grid-area",
        get_grid_template_columns set_grid_template_columns "grid-template-columns",
        get_grid_template_rows set_grid_template_rows "grid-template-rows",
        get_height set_height "height",
        get_inline_size set_inline_size "inline-size",
        get_inset set_inset "inset",
        get_isolation set_isolation "isolation",
        get_justify_content set_justify_content "justify-content",
        get_justify_items set_justify_items "justify-items",
        get_justify_self set_justify_self "justify-self",
        get_left set_left "left",
        get_letter_spacing set_letter_spacing "letter-spacing",
        get_line_clamp set_line_clamp "line-clamp",
        get_line_height set_line_height "line-height",
        get_list_style set_list_style "list-style",
        get_margin set_margin "margin",
        get_margin_block set_margin_block "margin-block",
        get_margin_bottom set_margin_bottom "margin-bottom",
        get_margin_inline set_margin_inline "margin-inline",
        get_margin_left set_margin_left "margin-left",
        get_margin_right set_margin_right "margin-right",
        get_margin_top set_margin_top "margin-top",
        get_mask set_mask "mask",
        get_mask_image set_mask_image "mask-image",
        get_mask_position set_mask_position "mask-position",
        get_mask_repeat set_mask_repeat "mask-repeat",
        get_mask_size set_mask_size "mask-size",
        get_max_height set_max_height "max-height",
        get_max_width set_max_width "max-width",
        get_min_height set_min_height "min-height",
        get_min_width set_min_width "min-width",
        get_mix_blend_mode set_mix_blend_mode "mix-blend-mode",
        get_object_fit set_object_fit "object-fit",
        get_object_position set_object_position "object-position",
        get_opacity set_opacity "opacity",
        get_order set_order "order",
        get_outline set_outline "outline",
        get_outline_color set_outline_color "outline-color",
        get_outline_offset set_outline_offset "outline-offset",
        get_outline_style set_outline_style "outline-style",
        get_outline_width set_outline_width "outline-width",
        get_overflow set_overflow "overflow",
        get_overflow_anchor set_overflow_anchor "overflow-anchor",
        get_overflow_wrap set_overflow_wrap "overflow-wrap",
        get_overflow_x set_overflow_x "overflow-x",
        get_overflow_y set_overflow_y "overflow-y",
        get_overscroll_behavior set_overscroll_behavior "overscroll-behavior",
        get_padding set_padding "padding",
        get_padding_block set_padding_block "padding-block",
        get_padding_bottom set_padding_bottom "padding-bottom",
        get_padding_inline set_padding_inline "padding-inline",
        get_padding_left set_padding_left "padding-left",
        get_padding_right set_padding_right "padding-right",
        get_padding_top set_padding_top "padding-top",
        get_perspective set_perspective "perspective",
        get_perspective_origin set_perspective_origin "perspective-origin",
        get_pointer_events set_pointer_events "pointer-events",
        get_position set_position "position",
        get_quotes set_quotes "quotes",
        get_resize set_resize "resize",
        get_right set_right "right",
        get_rotate set_rotate "rotate",
        get_row_gap set_row_gap "row-gap",
        get_scale set_scale "scale",
        get_scroll_behavior set_scroll_behavior "scroll-behavior",
        get_scrollbar_width set_scrollbar_width "scrollbar-width",
        get_stroke set_stroke "stroke",
        get_stroke_dasharray set_stroke_dasharray "stroke-dasharray",
        get_stroke_dashoffset set_stroke_dashoffset "stroke-dashoffset",
        get_stroke_linecap set_stroke_linecap "stroke-linecap",
        get_stroke_linejoin set_stroke_linejoin "stroke-linejoin",
        get_stroke_opacity set_stroke_opacity "stroke-opacity",
        get_stroke_width set_stroke_width "stroke-width",
        get_tab_size set_tab_size "tab-size",
        get_table_layout set_table_layout "table-layout",
        get_text_align set_text_align "text-align",
        get_text_decoration set_text_decoration "text-decoration",
        get_text_indent set_text_indent "text-indent",
        get_text_overflow set_text_overflow "text-overflow",
        get_text_shadow set_text_shadow "text-shadow",
        get_text_transform set_text_transform "text-transform",
        get_top set_top "top",
        get_touch_action set_touch_action "touch-action",
        get_transform set_transform "transform",
        get_transform_origin set_transform_origin "transform-origin",
        get_transform_style set_transform_style "transform-style",
        get_transition set_transition "transition",
        get_transition_delay set_transition_delay "transition-delay",
        get_transition_duration set_transition_duration "transition-duration",
        get_transition_property set_transition_property "transition-property",
        get_transition_timing_function set_transition_timing_function "transition-timing-function",
        get_translate set_translate "translate",
        get_unicode_bidi set_unicode_bidi "unicode-bidi",
        get_user_select set_user_select "user-select",
        get_vertical_align set_vertical_align "vertical-align",
        get_visibility set_visibility "visibility",
        get_white_space set_white_space "white-space",
        get_width set_width "width",
        get_will_change set_will_change "will-change",
        get_word_break set_word_break "word-break",
        get_word_spacing set_word_spacing "word-spacing",
        get_word_wrap set_word_wrap "word-wrap",
        get_writing_mode set_writing_mode "writing-mode",
        get_z_index set_z_index "z-index",
        get_zoom set_zoom "zoom",
        get_webkit_appearance set_webkit_appearance "-webkit-appearance",
        get_webkit_box_orient set_webkit_box_orient "-webkit-box-orient",
        get_webkit_line_clamp set_webkit_line_clamp "-webkit-line-clamp",
        get_webkit_mask_image set_webkit_mask_image "-webkit-mask-image",
        get_webkit_transform set_webkit_transform "-webkit-transform",
        get_webkit_transition set_webkit_transition "-webkit-transition",
        get_webkit_user_select set_webkit_user_select "-webkit-user-select",
        get_webkit_font_smoothing set_webkit_font_smoothing "-webkit-font-smoothing",
        get_webkit_tap_highlight_color set_webkit_tap_highlight_color "-webkit-tap-highlight-color",
        get_webkit_backdrop_filter set_webkit_backdrop_filter "-webkit-backdrop-filter",
        get_align_content_dashed set_align_content_dashed "align-content",
        get_align_items_dashed set_align_items_dashed "align-items",
        get_align_self_dashed set_align_self_dashed "align-self",
        get_animation_delay_dashed set_animation_delay_dashed "animation-delay",
        get_animation_direction_dashed set_animation_direction_dashed "animation-direction",
        get_animation_duration_dashed set_animation_duration_dashed "animation-duration",
        get_animation_fill_mode_dashed set_animation_fill_mode_dashed "animation-fill-mode",
        get_animation_iteration_count_dashed set_animation_iteration_count_dashed "animation-iteration-count",
        get_animation_name_dashed set_animation_name_dashed "animation-name",
        get_animation_play_state_dashed set_animation_play_state_dashed "animation-play-state",
        get_animation_timing_function_dashed set_animation_timing_function_dashed "animation-timing-function",
        get_aspect_ratio_dashed set_aspect_ratio_dashed "aspect-ratio",
        get_backdrop_filter_dashed set_backdrop_filter_dashed "backdrop-filter",
        get_backface_visibility_dashed set_backface_visibility_dashed "backface-visibility",
        get_background_attachment_dashed set_background_attachment_dashed "background-attachment",
        get_background_blend_mode_dashed set_background_blend_mode_dashed "background-blend-mode",
        get_background_clip_dashed set_background_clip_dashed "background-clip",
        get_background_color_dashed set_background_color_dashed "background-color",
        get_background_image_dashed set_background_image_dashed "background-image",
        get_background_origin_dashed set_background_origin_dashed "background-origin",
        get_background_position_dashed set_background_position_dashed "background-position",
        get_background_position_x_dashed set_background_position_x_dashed "background-position-x",
        get_background_position_y_dashed set_background_position_y_dashed "background-position-y",
        get_background_repeat_dashed set_background_repeat_dashed "background-repeat",
        get_background_size_dashed set_background_size_dashed "background-size",
        get_block_size_dashed set_block_size_dashed "block-size",
        get_border_block_dashed set_border_block_dashed "border-block",
        get_border_bottom_dashed set_border_bottom_dashed "border-bottom",
        get_border_bottom_color_dashed set_border_bottom_color_dashed "border-bottom-color",
        get_border_bottom_left_radius_dashed set_border_bottom_left_radius_dashed "border-bottom-left-radius",
        get_border_bottom_right_radius_dashed set_border_bottom_right_radius_dashed "border-bottom-right-radius",
        get_border_bottom_style_dashed set_border_bottom_style_dashed "border-bottom-style",
        get_border_bottom_width_dashed set_border_bottom_width_dashed "border-bottom-width",
        get_border_collapse_dashed set_border_collapse_dashed "border-collapse",
        get_border_color_dashed set_border_color_dashed "border-color",
        get_border_image_dashed set_border_image_dashed "border-image",
        get_border_inline_dashed set_border_inline_dashed "border-inline",
        get_border_left_dashed set_border_left_dashed "border-left",
        get_border_left_color_dashed set_border_left_color_dashed "border-left-color",
        get_border_left_style_dashed set_border_left_style_dashed "border-left-style",
        get_border_left_width_dashed set_border_left_width_dashed "border-left-width",
        get_border_radius_dashed set_border_radius_dashed "border-radius",
        get_border_right_dashed set_border_right_dashed "border-right",
        get_border_right_color_dashed set_border_right_color_dashed "border-right-color",
        get_border_right_style_dashed set_border_right_style_dashed "border-right-style",
        get_border_right_width_dashed set_border_right_width_dashed "border-right-width",
        get_border_spacing_dashed set_border_spacing_dashed "border-spacing",
        get_border_style_dashed set_border_style_dashed "border-style",
        get_border_top_dashed set_border_top_dashed "border-top",
        get_border_top_color_dashed set_border_top_color_dashed "border-top-color",
        get_border_top_left_radius_dashed set_border_top_left_radius_dashed "border-top-left-radius",
        get_border_top_right_radius_dashed set_border_top_right_radius_dashed "border-top-right-radius",
        get_border_top_style_dashed set_border_top_style_dashed "border-top-style",
        get_border_top_width_dashed set_border_top_width_dashed "border-top-width",
        get_border_width_dashed set_border_width_dashed "border-width",
        get_box_shadow_dashed set_box_shadow_dashed "box-shadow",
        get_box_sizing_dashed set_box_sizing_dashed "box-sizing",
        get_caret_color_dashed set_caret_color_dashed "caret-color",
        get_clip_path_dashed set_clip_path_dashed "clip-path",
        get_column_gap_dashed set_column_gap_dashed "column-gap",
        get_fill_opacity_dashed set_fill_opacity_dashed "fill-opacity",
        get_flex_basis_dashed set_flex_basis_dashed "flex-basis",
        get_flex_direction_dashed set_flex_direction_dashed "flex-direction",
        get_flex_flow_dashed set_flex_flow_dashed "flex-flow",
        get_flex_grow_dashed set_flex_grow_dashed "flex-grow",
        get_flex_shrink_dashed set_flex_shrink_dashed "flex-shrink",
        get_flex_wrap_dashed set_flex_wrap_dashed "flex-wrap",
        get_font_family_dashed set_font_family_dashed "font-family",
        get_font_feature_settings_dashed set_font_feature_settings_dashed "font-feature-settings",
        get_font_size_dashed set_font_size_dashed "font-size",
        get_font_stretch_dashed set_font_stretch_dashed "font-stretch",
        get_font_style_dashed set_font_style_dashed "font-style",
        get_font_variant_dashed set_font_variant_dashed "font-variant",
        get_font_variation_settings_dashed set_font_variation_settings_dashed "font-variation-settings",
        get_font_weight_dashed set_font_weight_dashed "font-weight",
        get_grid_area_dashed set_grid_area_dashed "grid-area",
        get_grid_template_columns_dashed set_grid_template_columns_dashed "grid-template-columns",
        get_grid_template_rows_dashed set_grid_template_rows_dashed "grid-template-rows",
        get_inline_size_dashed set_inline_size_dashed "inline-size",
        get_justify_content_dashed set_justify_content_dashed "justify-content",
        get_justify_items_dashed set_justify_items_dashed "justify-items",
        get_justify_self_dashed set_justify_self_dashed "justify-self",
        get_letter_spacing_dashed set_letter_spacing_dashed "letter-spacing",
        get_line_clamp_dashed set_line_clamp_dashed "line-clamp",
        get_line_height_dashed set_line_height_dashed "line-height",
        get_list_style_dashed set_list_style_dashed "list-style",
        get_margin_block_dashed set_margin_block_dashed "margin-block",
        get_margin_bottom_dashed set_margin_bottom_dashed "margin-bottom",
        get_margin_inline_dashed set_margin_inline_dashed "margin-inline",
        get_margin_left_dashed set_margin_left_dashed "margin-left",
        get_margin_right_dashed set_margin_right_dashed "margin-right",
        get_margin_top_dashed set_margin_top_dashed "margin-top",
        get_mask_image_dashed set_mask_image_dashed "mask-image",
        get_mask_position_dashed set_mask_position_dashed "mask-position",
        get_mask_repeat_dashed set_mask_repeat_dashed "mask-repeat",
        get_mask_size_dashed set_mask_size_dashed "mask-size",
        get_max_height_dashed set_max_height_dashed "max-height",
        get_max_width_dashed set_max_width_dashed "max-width",
        get_min_height_dashed set_min_height_dashed "min-height",
        get_min_width_dashed set_min_width_dashed "min-width",
        get_mix_blend_mode_dashed set_mix_blend_mode_dashed "mix-blend-mode",
        get_object_fit_dashed set_object_fit_dashed "object-fit",
        get_object_position_dashed set_object_position_dashed "object-position",
        get_outline_color_dashed set_outline_color_dashed "outline-color",
        get_outline_offset_dashed set_outline_offset_dashed "outline-offset",
        get_outline_style_dashed set_outline_style_dashed "outline-style",
        get_outline_width_dashed set_outline_width_dashed "outline-width",
        get_overflow_anchor_dashed set_overflow_anchor_dashed "overflow-anchor",
        get_overflow_wrap_dashed set_overflow_wrap_dashed "overflow-wrap",
        get_overflow_x_dashed set_overflow_x_dashed "overflow-x",
        get_overflow_y_dashed set_overflow_y_dashed "overflow-y",
        get_overscroll_behavior_dashed set_overscroll_behavior_dashed "overscroll-behavior",
        get_padding_block_dashed set_padding_block_dashed "padding-block",
        get_padding_bottom_dashed set_padding_bottom_dashed "padding-bottom",
        get_padding_inline_dashed set_padding_inline_dashed "padding-inline",
        get_padding_left_dashed set_padding_left_dashed "padding-left",
        get_padding_right_dashed set_padding_right_dashed "padding-right",
        get_padding_top_dashed set_padding_top_dashed "padding-top",
        get_perspective_origin_dashed set_perspective_origin_dashed "perspective-origin",
        get_pointer_events_dashed set_pointer_events_dashed "pointer-events",
        get_row_gap_dashed set_row_gap_dashed "row-gap",
        get_scroll_behavior_dashed set_scroll_behavior_dashed "scroll-behavior",
        get_scrollbar_width_dashed set_scrollbar_width_dashed "scrollbar-width",
        get_stroke_dasharray_dashed set_stroke_dasharray_dashed "stroke-dasharray",
        get_stroke_dashoffset_dashed set_stroke_dashoffset_dashed "stroke-dashoffset",
        get_stroke_linecap_dashed set_stroke_linecap_dashed "stroke-linecap",
        get_stroke_linejoin_dashed set_stroke_linejoin_dashed "stroke-linejoin",
        get_stroke_opacity_dashed set_stroke_opacity_dashed "stroke-opacity",
        get_stroke_width_dashed set_stroke_width_dashed "stroke-width",
        get_tab_size_dashed set_tab_size_dashed "tab-size",
        get_table_layout_dashed set_table_layout_dashed "table-layout",
        get_text_align_dashed set_text_align_dashed "text-align",
        get_text_decoration_dashed set_text_decoration_dashed "text-decoration",
        get_text_indent_dashed set_text_indent_dashed "text-indent",
        get_text_overflow_dashed set_text_overflow_dashed "text-overflow",
        get_text_shadow_dashed set_text_shadow_dashed "text-shadow",
        get_text_transform_dashed set_text_transform_dashed "text-transform",
        get_touch_action_dashed set_touch_action_dashed "touch-action",
        get_transform_origin_dashed set_transform_origin_dashed "transform-origin",
        get_transform_style_dashed set_transform_style_dashed "transform-style",
        get_transition_delay_dashed set_transition_delay_dashed "transition-delay",
        get_transition_duration_dashed set_transition_duration_dashed "transition-duration",
        get_transition_property_dashed set_transition_property_dashed "transition-property",
        get_transition_timing_function_dashed set_transition_timing_function_dashed "transition-timing-function",
        get_unicode_bidi_dashed set_unicode_bidi_dashed "unicode-bidi",
        get_user_select_dashed set_user_select_dashed "user-select",
        get_vertical_align_dashed set_vertical_align_dashed "vertical-align",
        get_white_space_dashed set_white_space_dashed "white-space",
        get_will_change_dashed set_will_change_dashed "will-change",
        get_word_break_dashed set_word_break_dashed "word-break",
        get_word_spacing_dashed set_word_spacing_dashed "word-spacing",
        get_word_wrap_dashed set_word_wrap_dashed "word-wrap",
        get_writing_mode_dashed set_writing_mode_dashed "writing-mode",
        get_z_index_dashed set_z_index_dashed "z-index",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_parse_and_serialize() {
        let d = parse("width: 10px; COLOR: red !important; background: url(a;b.png); width: 20px; bad; --X: 1");
        let names: Vec<_> = d.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["color", "background", "width", "--X"]);
        assert!(d[0].important);
        assert_eq!(d[1].value, "url(a;b.png)");
        assert_eq!(d[2].value, "20px");
        assert_eq!(
            serialize(&d),
            "color: red !important; background: url(a;b.png); width: 20px; --X: 1;"
        );
        assert!(parse("/* x: y */ top: 0").iter().any(|d| d.name == "top"));
    }
}
