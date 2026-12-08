//! The page against small documents written to use what YouTube's embedded
//! player uses: flex and absolute layout, CSS-coloured inline SVG, overflow
//! clipping and scrolling, `mask-image`, line clamps, a `<video>`, the CSSOM
//! and geometry scripts read.

use ircord_web_render::{ColorScheme, Damage, Page, PageConfig, QualName, Rect, ResourceResponse};

/// A font served to the page as a web font, so text measures the same on
/// every machine.
const FONT: &[u8] = include_bytes!("../../app/assets/fonts/Inter-SemiBold.ttf");
const FONT_URL: &str = "https://fixture.test/inter.ttf";

fn config() -> PageConfig {
    PageConfig {
        url: "https://fixture.test/embed".to_owned(),
        width: 320,
        height: 180,
        scale: 1.0,
        color_scheme: ColorScheme::Light,
    }
}

fn head(css: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><style>@font-face{{font-family:T;src:url({FONT_URL})}}\
         html,body{{margin:0;font-family:T;font-size:16px;line-height:20px}}{css}</style></head>"
    )
}

/// Serves every request: the font, and `extra` by URL; anything else fails.
fn serve(page: &mut Page, extra: &[(&str, &str, &str)]) {
    loop {
        let requests = page.take_resource_requests();
        if requests.is_empty() {
            break;
        }
        for request in requests {
            let answer = if request.url == FONT_URL {
                Ok(ResourceResponse {
                    url: request.url.clone(),
                    content_type: Some("font/ttf".to_owned()),
                    body: FONT.to_vec(),
                })
            } else if let Some((_, content_type, body)) =
                extra.iter().find(|(url, _, _)| *url == request.url)
            {
                Ok(ResourceResponse {
                    url: request.url.clone(),
                    content_type: Some((*content_type).to_owned()),
                    body: body.as_bytes().to_vec(),
                })
            } else {
                Err("not in the fixture".to_owned())
            };
            page.finish_resource(request.id, answer);
        }
        page.update(0.0);
    }
}

fn load(html: &str) -> Page {
    let mut page = Page::from_html(config(), html);
    page.update(0.0);
    serve(&mut page, &[]);
    page.update(0.0);
    page
}

fn node(page: &Page, selector: &str) -> ircord_web_render::NodeId {
    page.query_selector(selector)
        .unwrap_or_else(|| panic!("no {selector}"))
}

fn rect(page: &Page, selector: &str) -> Rect {
    page.bounding_client_rect(node(page, selector)).unwrap()
}

/// B, G, R, A at a device pixel.
fn pixel(page: &Page, x: u32, y: u32) -> [u8; 4] {
    let picture = page.picture();
    let at = ((y * picture.width + x) * 4) as usize;
    picture.bgra[at..at + 4].try_into().unwrap()
}

const PLAYER: &str = r#"
.player{position:relative;width:320px;height:180px;background:#000;overflow:hidden}
.video{position:absolute;left:0;top:0;width:320px;height:180px}
.bottom{position:absolute;left:12px;right:12px;bottom:0;height:48px;display:flex;align-items:center}
.button{width:48px;height:48px;flex:none}
.spacer{flex:auto}
.time{flex:none;width:60px;height:20px}
.title{position:absolute;left:12px;top:12px;width:120px;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;overflow:hidden}
.svg-fill{fill:#ff0000}
"#;

fn player() -> String {
    format!(
        "{}<body><div class=player><video class=video></video>\
         <div class=title>A title long enough to need three or four lines here</div>\
         <div class=bottom><button class=button></button><div class=spacer></div><span class=time>0:00</span>\
         <svg class=icon width=24 height=24 viewBox=\"0 0 24 24\"><path class=svg-fill d=\"M0 0H24V24H0Z\"/></svg>\
         </div></div></body></html>",
        head(PLAYER)
    )
}

#[test]
fn flex_and_absolute_layout_give_script_geometry() {
    let page = load(&player());
    assert_eq!(
        rect(&page, ".bottom"),
        Rect {
            x: 12.0,
            y: 132.0,
            width: 296.0,
            height: 48.0
        }
    );
    assert_eq!(rect(&page, ".button").x, 12.0);
    let time = rect(&page, ".time");
    let icon = rect(&page, ".icon");
    assert_eq!(icon.right(), 308.0, "the icon ends the flex row");
    assert_eq!(time.right(), icon.x, "the time sits before the icon");
    assert_eq!(rect(&page, ".spacer").x, 60.0);

    let offset = page.offset(node(&page, ".bottom")).unwrap();
    assert_eq!((offset.left, offset.top), (12.0, 132.0));
    assert_eq!(offset.parent, Some(node(&page, ".player")));
    let client = page.client_box(node(&page, ".bottom"));
    assert_eq!((client.width, client.height), (296.0, 48.0));
}

#[test]
fn a_hidden_element_has_no_box() {
    let page = load(&format!(
        "{}<body><div class=a><span class=b>x</span></div></body></html>",
        head(".a{display:none}")
    ));
    assert_eq!(rect(&page, ".b"), Rect::default());
    assert!(page.offset(node(&page, ".b")).is_none());
    // The display: none element itself, as `offsetParent === null`.
    assert_eq!(rect(&page, ".a"), Rect::default());
    assert!(page.offset(node(&page, ".a")).is_none());
}

#[test]
fn line_clamp_limits_the_box_to_its_lines() {
    let page = load(&player());
    let title = rect(&page, ".title");
    assert_eq!(title.height, 40.0, "two lines of 20px");
    // Without the clamp the same text takes more lines.
    let page = load(&player().replace("-webkit-line-clamp:2;", ""));
    assert!(rect(&page, ".title").height > 40.0);
}

#[test]
fn turning_a_clamp_off_shows_every_line() {
    let page = load(
        &player()
            .replace("<div class=player>", "<div class=\"player open\">")
            .replace(
                ".svg-fill{",
                ".open .title{-webkit-line-clamp:unset}.svg-fill{",
            ),
    );
    assert!(rect(&page, ".title").height > 40.0);
    let title = node(&page, ".title");
    assert_eq!(page.computed_style(title, "max-height"), "none");
}

#[test]
fn a_page_max_height_wins_over_the_clamp() {
    let page = load(&player().replace(
        "-webkit-line-clamp:2;",
        "-webkit-line-clamp:2;max-height:20px;",
    ));
    assert_eq!(rect(&page, ".title").height, 20.0);
}

#[test]
fn inline_svg_takes_its_fill_from_css() {
    let mut page = load(&player());
    page.paint().unwrap();
    let icon = rect(&page, ".icon");
    let [b, g, r, a] = pixel(&page, icon.x as u32 + 12, icon.y as u32 + 12);
    assert_eq!((b, g, r, a), (0, 0, 255, 255), "red from the stylesheet");
}

#[test]
fn a_video_is_a_hole_under_the_controls() {
    let mut page = load(&player());
    let video = node(&page, ".video");
    page.attach_media(video);
    page.update(0.0);
    page.paint().unwrap();
    // Inside the video and away from the controls: transparent.
    assert_eq!(pixel(&page, 200, 60)[3], 0);
    // The icon, drawn after the video, is still there.
    let icon = rect(&page, ".icon");
    assert_eq!(
        pixel(&page, icon.x as u32 + 12, icon.y as u32 + 12),
        [0, 0, 255, 255]
    );

    let layers = page.media_layers();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].node, video);
    assert_eq!(
        layers[0].rect,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 320.0,
            height: 180.0
        }
    );

    page.detach_media(video);
    page.update(0.0);
    page.paint().unwrap();
    assert_eq!(
        pixel(&page, 200, 60),
        [0, 0, 0, 255],
        "the player's black again"
    );
}

#[test]
fn a_videos_natural_size_sizes_it() {
    let mut page = load(&format!(
        "{}<body><video class=v></video></body></html>",
        head(".v{width:200px}")
    ));
    let video = node(&page, ".v");
    page.attach_media(video);
    page.update(0.0);
    assert_eq!(rect(&page, ".v").height, 150.0, "the default object size");
    page.set_media_size(video, 640, 360);
    page.update(0.0);
    assert_eq!(rect(&page, ".v").height, 112.5);
}

#[test]
fn overflow_auto_scrolls_and_clips() {
    let mut page = load(&format!(
        "{}<body><div class=menu><div class=item></div><div class=item></div><div class=item></div></div></body></html>",
        head(
            ".menu{width:100px;height:60px;overflow:auto;background:#fff}.item{height:40px;background:#00f}.item+.item{background:#0f0}"
        )
    ));
    let menu = node(&page, ".menu");
    let scroll = page.scroll_box(menu);
    assert_eq!((scroll.height, scroll.top), (120.0, 0.0));
    assert!(page.client_box(menu).height <= 60.0);

    page.scroll_to(menu, 0.0, 30.0);
    page.update(0.0);
    assert_eq!(page.scroll_box(menu).top, 30.0);
    let second = page.query_selector_all(".item")[1];
    assert_eq!(page.bounding_client_rect(second).unwrap().y, 10.0);

    page.scroll_to(menu, 0.0, 1000.0);
    page.update(0.0);
    let scroll = page.scroll_box(menu);
    assert_eq!(
        scroll.top,
        scroll.height - page.client_box(menu).height,
        "clamped"
    );

    page.paint().unwrap();
    // Below the menu nothing is painted: the items are clipped.
    assert_eq!(pixel(&page, 50, 100), pixel(&page, 200, 100));
}

#[test]
fn mask_image_fades_content() {
    let mut page = load(&format!(
        "{}<body><div class=m></div></body></html>",
        head(
            ".m{width:200px;height:20px;background:#fff;-webkit-mask-image:linear-gradient(to right,#000,transparent)}"
        )
    ));
    page.paint().unwrap();
    let left = pixel(&page, 2, 10)[3];
    let right = pixel(&page, 198, 10)[3];
    assert!(left > 240 && right < 15, "alpha {left} to {right}");
}

#[test]
fn resize_observer_reports_changes_once() {
    let mut page = load(&format!(
        "{}<body><div class=box></div></body></html>",
        head(".box{width:50%;height:30px;padding:5px}")
    ));
    let target = node(&page, ".box");
    page.observe_resize(target);
    page.update(0.0);
    let entries = page.take_resize_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].node, target);
    assert_eq!(entries[0].border_box_width, 170.0);
    assert_eq!(entries[0].content_box_width, 160.0);

    page.update(0.0);
    assert!(page.take_resize_entries().is_empty(), "no change, no entry");

    page.set_viewport(400, 180, 1.0);
    page.update(0.0);
    let entries = page.take_resize_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].border_box_width, 210.0);
}

#[test]
fn the_cssom_reads_and_changes_rules() {
    let mut page = load(&format!(
        "{}<body><div class=x></div></body></html>",
        head(".x{width:10px;height:10px}")
    ));
    let sheets = page.style_sheets();
    assert_eq!(sheets.len(), 1);
    let sheet = sheets[0];
    let count = page.rule_count(sheet, &[]).unwrap();
    assert_eq!(count, 3, "@font-face, html,body and .x");
    let rule = page.rule(sheet, &[2]).unwrap();
    assert_eq!(rule.interface, "CSSStyleRule");
    assert_eq!(page.rule_property(sheet, &[2], "width").unwrap().0, "10px");

    page.insert_rule(sheet, &[], ".x{width:30px}", 3).unwrap();
    page.update(0.0);
    assert_eq!(rect(&page, ".x").width, 30.0);
    assert_eq!(page.computed_style(node(&page, ".x"), "width"), "30px");

    page.set_rule_property(sheet, &[2], "height", "15px", false)
        .unwrap();
    page.delete_rule(sheet, &[], 3).unwrap();
    page.update(0.0);
    assert_eq!(
        rect(&page, ".x"),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 15.0
        }
    );

    assert!(page.css_supports("display", "flex"));
    assert!(!page.css_supports("display", "nonsense"));
    assert!(page.css_supports_condition("(display: flex)"));
}

#[test]
fn match_media_follows_the_viewport_and_scheme() {
    let mut page = load(&format!("{}<body></body></html>", head("")));
    assert!(page.match_media("(min-width: 300px)"));
    assert!(!page.match_media("(min-width: 400px)"));
    assert!(page.match_media("(orientation: landscape)"));
    assert!(!page.match_media("(prefers-color-scheme: dark)"));
    page.set_viewport(200, 300, 1.0);
    page.set_color_scheme(ColorScheme::Dark);
    page.update(0.0);
    assert!(!page.match_media("(min-width: 300px)"));
    assert!(page.match_media("(orientation: portrait)"));
    assert!(page.match_media("(prefers-color-scheme: dark)"));
}

#[test]
fn linked_stylesheets_come_through_the_engine() {
    let mut page = Page::from_html(
        config(),
        "<!DOCTYPE html><html><head><link rel=stylesheet href=/player.css></head>\
         <body style=margin:0><div class=t>x</div></body></html>",
    );
    page.update(0.0);
    let requests = page.take_resource_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, "https://fixture.test/player.css");
    assert_eq!(requests[0].method, "GET");
    page.finish_resource(
        requests[0].id,
        Ok(ResourceResponse {
            url: requests[0].url.clone(),
            content_type: Some("text/css".to_owned()),
            body: b".t{width:77px;height:9px;display:-webkit-box;-webkit-line-clamp:1;overflow:hidden}".to_vec(),
        }),
    );
    page.update(0.0);
    assert_eq!(rect(&page, ".t").width, 77.0);
    assert_eq!(page.waiting_resources(), 0);
}

#[test]
fn a_paint_reports_only_what_changed() {
    let mut page = load(&format!(
        "{}<body><div class=a></div><div class=b></div></body></html>",
        head(".a,.b{width:40px;height:40px;background:#f00}.b{margin-left:200px}")
    ));
    let first = page.paint().unwrap();
    assert_eq!(
        first,
        vec![Damage {
            x: 0,
            y: 0,
            width: 320,
            height: 180
        }]
    );
    assert_eq!(page.picture().serial, 1);
    assert!(page.paint().is_none(), "nothing changed");

    let b = node(&page, ".b");
    page.set_attribute(b, "style", "background:#00f");
    page.update(0.0);
    let damage = page.paint().unwrap();
    assert_eq!(
        damage,
        vec![Damage {
            x: 192,
            y: 32,
            width: 64,
            height: 64
        }]
    );
    assert_eq!(page.picture().serial, 2);
    assert_eq!(pixel(&page, 220, 60), [255, 0, 0, 255]);
}

#[test]
fn the_picture_follows_the_device_scale() {
    let mut page = load(&format!(
        "{}<body><div class=a></div></body></html>",
        head(".a{width:10px;height:10px;background:#0f0}")
    ));
    page.set_viewport(320, 180, 2.0);
    page.update(0.0);
    page.paint().unwrap();
    let picture = page.picture();
    assert_eq!((picture.width, picture.height), (640, 360));
    assert_eq!(pixel(&page, 19, 19), [0, 255, 0, 255]);
    assert_ne!(pixel(&page, 21, 21), [0, 255, 0, 255]);
    assert_eq!(
        rect(&page, ".a").width,
        10.0,
        "geometry stays in CSS pixels"
    );
}

#[test]
fn the_tree_can_be_built_and_changed() {
    let mut page = load(&format!("{}<body></body></html>", head(".n{height:12px}")));
    let body = node(&page, "body");
    let div = page.create_html_element("div");
    page.set_attribute(div, "class", "n");
    page.append_child(body, div);
    let first = page.create_html_element("div");
    page.set_attribute(first, "class", "n");
    page.insert_before(body, first, Some(div));
    page.update(0.0);
    assert_eq!(page.bounding_client_rect(div).unwrap().y, 12.0);
    assert_eq!(page.children(body), vec![first, div]);
    assert_eq!(page.local_name(div).as_deref(), Some("div"));
    assert_eq!(page.attribute(div, "class").as_deref(), Some("n"));

    page.set_inner_html(div, "<span>hi</span>");
    assert_eq!(page.text_content(div), "hi");
    page.set_text_content(div, "there");
    assert_eq!(page.text_content(div), "there");
    page.remove(first);
    page.update(0.0);
    assert_eq!(page.bounding_client_rect(div).unwrap().y, 0.0);
}

#[test]
fn noscript_content_stays_text() {
    let page =
        load("<!DOCTYPE html><html><body><noscript><div class=n>x</div></noscript></body></html>");
    assert!(page.query_selector(".n").is_none());
}

/// A 24x24 icon at the top left, from `svg` (the inside of an `<svg>`).
fn icon(css: &str, svg: &str) -> Page {
    let mut page = load(&format!(
        "{}<body><svg class=icon width=24 height=24 viewBox=\"0 0 24 24\">{svg}</svg></body></html>",
        head(&format!(".icon{{display:block}}{css}"))
    ));
    page.paint().unwrap();
    page
}

#[test]
fn an_svg_with_opacity_is_faded_once() {
    let page = icon(
        ".f{fill:#ff0000}.icon{opacity:.5}",
        "<path class=f d=\"M0 0H24V24H0Z\"/>",
    );
    let [b, g, r, a] = pixel(&page, 12, 12);
    assert_eq!((b, g), (0, 0));
    assert!(
        a.abs_diff(128) <= 1 && r.abs_diff(128) <= 1,
        "half red, got {r} {a}"
    );
}

#[test]
fn a_use_clone_inherits_from_the_use() {
    // YouTube's icon outline: a `<use>` stroking the icon's own path.
    let page = icon(
        ".sh{stroke:#00ff00;stroke-width:4px;fill:none}.f{fill:#ff0000}",
        "<use class=sh xlink:href=\"#q\"/><path id=q class=f d=\"M4 4H20V20H4Z\"/>",
    );
    assert_eq!(pixel(&page, 3, 12), [0, 255, 0, 255], "the outline");
    assert_eq!(pixel(&page, 12, 12), [0, 0, 255, 255], "the fill");

    let page = icon(
        ".u{fill:#ff0000}",
        "<defs><path id=p d=\"M0 0H24V24H0Z\"/></defs><use class=u xlink:href=\"#p\"/>",
    );
    assert_eq!(pixel(&page, 12, 12), [0, 0, 255, 255]);
}

#[test]
fn a_use_built_from_the_cores_mutations_draws_its_target() {
    // The engine core reports `xlink:href` as a namespaced attribute.
    let mut page = icon(
        ".u{fill:#ff0000}",
        "<defs><path id=p d=\"M0 0H24V24H0Z\"/></defs>",
    );
    assert_eq!(pixel(&page, 12, 12)[3], 0);
    let svg = node(&page, "svg");
    let use_ = page.create_element("http://www.w3.org/2000/svg", "use");
    page.set_attribute(use_, "class", "u");
    let href = QualName::new(
        Some("xlink".into()),
        "http://www.w3.org/1999/xlink".into(),
        "href".into(),
    );
    page.set_qualified_attribute(use_, href.clone(), Some("#p"));
    page.append_child(svg, use_);
    page.update(0.0);
    page.paint().unwrap();
    assert_eq!(pixel(&page, 12, 12), [0, 0, 255, 255]);

    page.set_qualified_attribute(use_, href, None);
    page.update(0.0);
    page.paint().unwrap();
    assert_eq!(pixel(&page, 12, 12)[3], 0);
}

#[test]
fn an_empty_id_keeps_the_icon_styled() {
    let page = icon(
        ".f{fill:#ff0000}",
        "<path id=\"\" class=f d=\"M0 0H24V24H0Z\"/>",
    );
    assert_eq!(pixel(&page, 12, 12), [0, 0, 255, 255]);
}

#[test]
fn a_hidden_svg_part_is_not_painted() {
    let page = icon(
        ".f{fill:#ff0000}.h{display:none}",
        "<path class=\"f h\" d=\"M0 0H24V24H0Z\"/>",
    );
    assert_eq!(pixel(&page, 12, 12)[3], 0);
}

#[test]
fn svg_parts_report_what_they_draw() {
    let page = load(&format!(
        "{}<body><svg class=s width=48 height=48 viewBox=\"0 0 24 24\">\
         <path class=p d=\"M6 6H12V12H6Z\"/></svg></body></html>",
        head(".s{position:absolute;left:10px;top:0}")
    ));
    assert_eq!(
        rect(&page, ".p"),
        Rect {
            x: 22.0,
            y: 12.0,
            width: 12.0,
            height: 12.0
        }
    );
}

#[test]
fn transforms_move_the_client_rect() {
    let html = format!(
        "{}<body><div class=b></div></body></html>",
        head(
            ".b{position:absolute;left:50px;top:0;width:10px;height:10px;transform:translateX(10px) scale(2)}"
        )
    );
    let moved = Rect {
        x: 55.0,
        y: -5.0,
        width: 20.0,
        height: 20.0,
    };
    assert_eq!(rect(&load(&html), ".b"), moved);
    let mut page = Page::from_html(
        PageConfig {
            scale: 2.0,
            ..config()
        },
        &html,
    );
    page.update(0.0);
    serve(&mut page, &[]);
    page.update(0.0);
    assert_eq!(rect(&page, ".b"), moved, "the same at device scale 2");
}

#[test]
fn a_transformed_line_moves_its_inline_rects() {
    let html = |transform: &str| {
        format!(
            "{}<body><div class=p>ab <span class=s>cd</span></div></body></html>",
            head(&format!(
                ".p{{position:absolute;left:0;top:0;width:300px;{transform}}}"
            ))
        )
    };
    let page = load(&html(""));
    let plain = page.client_rects(node(&page, ".s"));
    let page = load(&html("transform:translateX(30px)"));
    let moved = page.client_rects(node(&page, ".s"));
    assert_eq!(plain.len(), 1);
    assert_eq!(moved.len(), 1);
    assert!(plain[0].x > 0.0);
    assert_eq!(moved[0].x, plain[0].x + 30.0);
    assert_eq!(moved[0].y, plain[0].y);
}

#[test]
fn the_viewport_scroll_moves_client_rects() {
    let mut page = load(&format!(
        "{}<body><div class=tall></div><div class=m></div></body></html>",
        head(".tall{height:1000px}.m{position:absolute;left:0;top:100px;width:10px;height:10px}")
    ));
    page.set_viewport_scroll(0.0, 40.0);
    page.update(0.0);
    assert_eq!(page.viewport_scroll(), (0.0, 40.0));
    assert_eq!(rect(&page, ".m").y, 60.0);
}

#[test]
fn a_linked_sheets_clamp_lasts_as_long_as_the_sheet() {
    let html = format!(
        "{}<body><div class=t>A title long enough to need several lines here</div></body></html>",
        head("").replace("</head>", "<link rel=stylesheet href=/c.css></head>")
    );
    let mut page = Page::from_html(config(), &html);
    page.update(0.0);
    serve(
        &mut page,
        &[(
            "https://fixture.test/c.css",
            "text/css",
            ".t{width:77px;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:1;overflow:hidden}",
        )],
    );
    page.update(0.0);
    assert_eq!(
        rect(&page, ".t").height,
        20.0,
        "one line, from the linked sheet"
    );

    let link = node(&page, "link");
    page.drop_node(link);
    page.update(0.0);
    assert_eq!(rect(&page, ".t").width, 320.0);
    assert!(
        rect(&page, ".t").height > 20.0,
        "the clamp went with the sheet"
    );
}

#[test]
fn a_clipped_video_shows_inside_the_padding_box() {
    let mut page = load(&format!(
        "{}<body><div class=c><video class=v></video></div></body></html>",
        head(".c{position:relative;width:100px;height:50px;overflow:hidden;border:10px solid red}")
    ));
    let video = node(&page, ".v");
    page.attach_media(video);
    page.update(0.0);
    let layers = page.media_layers();
    assert_eq!(
        layers[0].visible,
        Rect {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 50.0
        }
    );

    // The root's `overflow` is the viewport's, not its own box's: a root
    // with no height clips nothing (YouTube's player page), nor does the
    // body's, which goes to the viewport when the root's is `visible`.
    for sheet in [
        "html{overflow:hidden}body{margin:0;height:0}.p{position:absolute;left:0;top:0;width:200px;height:100px}",
        "body{margin:0;overflow:hidden;height:0}.p{position:absolute;left:0;top:0;width:200px;height:100px}",
    ] {
        let mut page = load(&format!(
            "{}<body><div class=p><video class=v style=\"width:200px;height:100px\"></video></div></body></html>",
            head(sheet)
        ));
        let video = node(&page, ".v");
        page.attach_media(video);
        page.update(0.0);
        assert_eq!(
            page.media_layers()[0].visible,
            Rect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0
            },
            "{sheet}"
        );
    }

    // An element that is not on the way to the video's containing block
    // does not clip it.
    let mut page = load(&format!(
        "{}<body><div class=outer><div class=mid><video class=v></video></div></div></body></html>",
        head(
            ".outer{position:relative}.mid{overflow:hidden;width:50px;height:20px}\
             .v{position:absolute;left:0;top:0;width:200px;height:100px}"
        )
    ));
    let video = node(&page, ".v");
    page.attach_media(video);
    page.update(0.0);
    assert_eq!(
        page.media_layers()[0].visible,
        Rect {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 100.0
        }
    );
}
