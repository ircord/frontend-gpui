//! The page against a saved copy of YouTube's embedded player, compared with
//! where Chrome put every element.
//!
//! YouTube's page is not ours to commit, so the copy lives outside the
//! repository and this test is ignored by default. To run it, point
//! `IRCORD_WEB_EMBED_FIXTURE` at a directory holding:
//!
//! - `page.html`: `document.documentElement.outerHTML` of the embed, with its
//!   scripts removed, captured in Chrome at 640x360;
//! - `sheet0.css`, `sheet1.css`, …: the linked stylesheets, in the order of
//!   `chrome.json`'s `sheets`;
//! - `res/`: anything else to serve, matched by the file name at the end of
//!   the requested URL's path (the Roboto WOFF2 files, the thumbnail);
//! - `chrome.json`: `{url, viewport, sheets, geom}`, where `geom` lists every
//!   element outside `<script>`/`<noscript>` in document order as
//!   `[tag, class, x, y, width, height, display, visibility, offsetWidth,
//!   offsetHeight]` from `getBoundingClientRect` and `getComputedStyle`.
//!
//! Set `IRCORD_WEB_EMBED_OUT` to a directory to get the painted picture as
//! `page.pam` and a per-element report as `report.txt`.
//!
//! `cargo xtask shell -- env IRCORD_WEB_EMBED_FIXTURE=… cargo test -p
//! ircord-web-render --test embed -- --ignored --nocapture`

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use ircord_web_render::{ColorScheme, Page, PageConfig, ResourceResponse};
use serde_json::Value;

fn fixture() -> Option<PathBuf> {
    std::env::var_os("IRCORD_WEB_EMBED_FIXTURE").map(PathBuf::from)
}

fn serve(page: &mut Page, dir: &Path, sheets: &[String]) -> usize {
    let mut served = 0;
    loop {
        let requests = page.take_resource_requests();
        if requests.is_empty() {
            return served;
        }
        for request in requests {
            let path = url::Url::parse(&request.url)
                .map(|u| u.path().to_owned())
                .unwrap_or_default();
            let sheet = sheets
                .iter()
                .position(|href| url::Url::parse(href).is_ok_and(|h| h.path() == path));
            let file = match sheet {
                Some(i) => dir.join(format!("sheet{i}.css")),
                None => dir.join("res").join(path.rsplit('/').next().unwrap_or("")),
            };
            let answer = match std::fs::read(&file) {
                Ok(body) if file.is_file() => {
                    served += 1;
                    Ok(ResourceResponse {
                        url: request.url.clone(),
                        content_type: sheet.map(|_| "text/css".to_owned()),
                        body,
                    })
                }
                _ => Err("not in the fixture".to_owned()),
            };
            page.finish_resource(request.id, answer);
        }
        page.update(0.0);
    }
}

#[test]
#[ignore = "needs a saved copy of the embed page: see the file's documentation"]
fn the_embed_page_lays_out_as_in_chrome() {
    let Some(dir) = fixture() else {
        eprintln!("IRCORD_WEB_EMBED_FIXTURE is not set");
        return;
    };
    let chrome: Value =
        serde_json::from_slice(&std::fs::read(dir.join("chrome.json")).unwrap()).unwrap();
    let html = std::fs::read_to_string(dir.join("page.html")).unwrap();
    let sheets: Vec<String> = chrome["sheets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect();
    let viewport = chrome["viewport"].as_array().unwrap();
    let config = PageConfig {
        url: chrome["url"].as_str().unwrap().to_owned(),
        width: viewport[0].as_u64().unwrap() as u32,
        height: viewport[1].as_u64().unwrap() as u32,
        scale: 1.0,
        color_scheme: ColorScheme::Light,
    };

    let started = std::time::Instant::now();
    let mut page = Page::from_html(config, &html);
    page.update(0.0);
    let served = serve(&mut page, &dir, &sheets);
    page.update(0.0);
    let laid_out = started.elapsed();
    let painted = std::time::Instant::now();
    page.paint().unwrap();
    let paint_time = painted.elapsed();

    // Line up our elements with Chrome's, in document order.
    let ours: Vec<_> = page
        .elements_in_order(page.root())
        .into_iter()
        .filter(|&id| !matches!(page.local_name(id).as_deref(), Some("script" | "noscript")))
        .collect();
    let theirs = chrome["geom"].as_array().unwrap();
    let mut report = String::new();
    let (mut compared, mut matched, mut misaligned) = (0, 0, 0);
    for (i, (&id, entry)) in ours.iter().zip(theirs).enumerate() {
        let tag = entry[0].as_str().unwrap();
        if page
            .local_name(id)
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
            != Some(tag)
        {
            misaligned += 1;
            continue;
        }
        let display = entry[6].as_str().unwrap();
        let (x, y, w, h) = (
            entry[2].as_f64().unwrap(),
            entry[3].as_f64().unwrap(),
            entry[4].as_f64().unwrap(),
            entry[5].as_f64().unwrap(),
        );
        if display == "none" || (w == 0.0 && h == 0.0) {
            continue;
        }
        compared += 1;
        let r = page.bounding_client_rect(id).unwrap_or_default();
        let close = (r.x - x).abs() <= 1.5
            && (r.y - y).abs() <= 1.5
            && (r.width - w).abs() <= 1.5
            && (r.height - h).abs() <= 1.5;
        if close {
            matched += 1;
        }
        let _ = writeln!(
            report,
            "{} #{i} <{tag} class={:?}> chrome {x},{y} {w}x{h}  ours {},{} {}x{}",
            if close { "ok " } else { "OFF" },
            entry[1].as_str().unwrap(),
            r.x,
            r.y,
            r.width,
            r.height
        );
    }
    let summary = format!(
        "{} of {} elements within 1.5px of Chrome ({} misaligned, {} ours, {} Chrome's); \
         {served} resources served; layout {laid_out:?}, paint {paint_time:?}",
        matched,
        compared,
        misaligned,
        ours.len(),
        theirs.len()
    );
    eprintln!("{summary}");

    if let Some(out) = std::env::var_os("IRCORD_WEB_EMBED_OUT").map(PathBuf::from) {
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("report.txt"), format!("{summary}\n{report}")).unwrap();
        let picture = page.picture();
        let mut pam = format!(
            "P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
            picture.width, picture.height
        )
        .into_bytes();
        for px in picture.bgra.as_chunks::<4>().0 {
            pam.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        std::fs::write(out.join("page.pam"), pam).unwrap();
    }

    assert_eq!(misaligned, 0, "the trees differ");
    assert!(
        matched * 100 >= compared * 80,
        "only {matched} of {compared} elements where Chrome put them"
    );
}
