// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for previews of long folders, archives, documents, sheets and presentations: the
//! first look reads only their start, scrolling to the end of it reads on, what is on screen
//! stays where it is meanwhile, and only that is laid out.

use std::fmt::Write as _;
use std::io::Write as _;

use super::kit::show_preview_pane;
use super::*;
use crate::explorer::{PreviewBody, take_built_rows_for_test};
use arke_core::office::fixtures;
use gpui::{Bounds, Pixels, point, px};

/// `name` with `content` in a folder, previewed in the pane.
fn previewed<'a>(
    cx: &'a mut TestAppContext,
    shell: Arc<FakeShell>,
    name: &str,
    content: Vec<u8>,
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file(name, content.len() as u64)]);
    fs.set_content(Path::new(r"C:\o").join(name), content);
    shown(cx, fs, shell)
}

/// The only item in `C:\o`, previewed in the pane.
fn shown(
    cx: &mut TestAppContext,
    fs: Arc<FakeFs>,
    shell: Arc<FakeShell>,
) -> (Entity<Explorer>, &mut VisualTestContext) {
    let (view, cx) = setup(cx, fs, shell, r"C:\o");
    wait_until(cx, &view, "load", loaded(r"C:\o"));
    cx.simulate_resize(gpui::size(px(1500.), px(900.)));
    show_preview_pane(cx);
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "the first look", |v, cx| read(v, cx) > 0);
    frame(cx, &view);
    (view, cx)
}

/// How much of the item was read: its rows, items or slides.
fn read(v: &Explorer, cx: &App) -> usize {
    match v.preview.read(cx).shown().map(|p| &p.body) {
        Some(PreviewBody::Folder { entries }) => entries.len(),
        Some(PreviewBody::Archive(view)) => view.listing.items.len(),
        Some(PreviewBody::Document(view)) => view.rows(),
        Some(PreviewBody::Slides(view)) => view.text.rows(),
        Some(PreviewBody::Workbook(view)) => view.book().sheet.rows.len(),
        _ => 0,
    }
}

fn read_now(cx: &mut VisualTestContext, view: &Entity<Explorer>) -> usize {
    view.update(cx, |v, cx| read(v, cx))
}

/// Draws a frame.
fn frame(cx: &mut VisualTestContext, view: &Entity<Explorer>) {
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        v.preview.update(cx, |_, cx| cx.notify());
    });
    cx.run_until_parked();
}

/// Scrolls the pane to `part` of what is read, down or along.
fn scroll_to(cx: &mut VisualTestContext, view: &Entity<Explorer>, down: f32, along: f32) {
    view.update(cx, |v, cx| {
        let scroll = &v.preview.read(cx).previewer.scroll;
        let max = scroll.max_offset();
        scroll.set_offset(point(-max.x * along, -max.y * down));
    });
    frame(cx, view);
}

fn wait_read(cx: &mut VisualTestContext, view: &Entity<Explorer>, count: usize) {
    wait_until_app(cx, view, &format!("{count} read"), |v, cx| {
        read(v, cx) == count
    });
    frame(cx, view);
}

/// Where what goes by `selector` was drawn in the last frame, if it was.
fn at(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    // The test context looks selectors up by `&'static str`.
    let selector: &'static str = Box::leak(selector.into_boxed_str());
    cx.debug_bounds(selector)
}

fn document(paragraphs: usize) -> Vec<u8> {
    let mut body = String::new();
    for n in 0..paragraphs {
        let _ = write!(body, "<w:p><w:r><w:t>Paragraph {n}</w:t></w:r></w:p>");
    }
    fixtures::docx(&body)
}

/// Every item of a folder is in its preview's list, of which the rows on screen are built.
#[gpui::test]
fn a_folder_is_listed_to_its_end(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![dir("many")]);
    let files = (0..3000).map(|n| file(&format!("f{n:04}.bin"), 1));
    fs.insert_dir(Path::new(r"C:\o").join("many"), files.collect());
    let (view, cx) = shown(cx, fs, Arc::new(FakeShell::default()));
    assert_eq!(read_now(cx, &view), 3000);
    assert!(at(cx, "preview-row-0".into()).is_some());
    assert!(at(cx, "preview-row-500".into()).is_none(), "out of view");
    scroll_to(cx, &view, 1., 0.);
    assert!(at(cx, "preview-row-2999".into()).is_some(), "the last item");
    assert!(at(cx, "preview-row-0".into()).is_none());
}

/// An archive is listed on as its list is scrolled. Its items are sorted in, so the item at the
/// top of the pane moves in the list, and stays where it is on screen.
#[gpui::test]
fn an_archive_is_listed_on_as_it_is_scrolled(cx: &mut TestAppContext) {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    // The later ones belong between the first ones.
    for n in (0..2000).step_by(2).chain((1..2000).step_by(2)) {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(format!("f{n:04}.txt"), options).unwrap();
        zip.write_all(b"x").unwrap();
    }
    let content = zip.finish().unwrap().into_inner();
    let (view, cx) = previewed(cx, Arc::new(FakeShell::default()), "a.zip", content);
    assert_eq!(read_now(cx, &view), 300);

    let top = |v: &Explorer, cx: &App| {
        let preview = v.preview.read(cx);
        let Some(PreviewBody::Archive(archive)) = preview.shown().map(|p| &p.body) else {
            return None;
        };
        let scrolled = -preview.previewer.scroll.offset().y;
        let row = crate::theme::s_24() + crate::theme::s_4();
        let items = &archive.listing.items;
        Some(items.get((scrolled / row) as usize)?.path.clone())
    };
    // To the end of what is listed, noting what is at the top before a frame asks for more.
    let before = view.update(cx, |v, cx| {
        let scroll = &v.preview.read(cx).previewer.scroll;
        let end = scroll.max_offset().y;
        scroll.set_offset(point(px(0.), -end));
        v.preview.update(cx, |_, cx| cx.notify());
        top(v, cx)
    });
    assert!(before.is_some());
    wait_until_app(cx, &view, "all of it", |v, cx| read(v, cx) == 2000);
    assert_eq!(view.update(cx, |v, cx| top(v, cx)), before);
    frame(cx, &view);
    assert_eq!(view.update(cx, |v, cx| top(v, cx)), before);
}

/// A document is read on as it is scrolled, what is on screen stays, and only that is built.
#[gpui::test]
fn a_document_is_read_on_as_it_is_scrolled(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = previewed(cx, shell, "a.docx", document(5000));
    assert_eq!(read_now(cx, &view), 800);
    // Near the start nothing more is read.
    scroll_to(cx, &view, 0.3, 0.);
    assert_eq!(read_now(cx, &view), 800);

    scroll_to(cx, &view, 1., 0.);
    let last = at(cx, "md-row-799".into()).expect("the last one read");
    wait_read(cx, &view, 3200);
    let now = at(cx, "md-row-799".into()).expect("still on screen");
    assert!((now.top() - last.top()).abs() < px(1.), "{last:?} {now:?}");

    // On to the end; the heights there are estimates until they have been on screen.
    scroll_to(cx, &view, 1., 0.);
    wait_read(cx, &view, 5000);
    for _ in 0..4 {
        scroll_to(cx, &view, 1., 0.);
    }
    assert!(at(cx, "md-row-4999".into()).is_some(), "the last paragraph");
    take_built_rows_for_test();
    frame(cx, &view);
    let built = take_built_rows_for_test();
    assert!((1..200).contains(&built), "{built} rows built");
}

/// Copying everything copies the whole document, though only its start was read.
#[gpui::test]
fn copying_a_document_copies_all_of_it(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = previewed(cx, Arc::clone(&shell), "a.docx", document(5000));
    // In Quick Look, Ctrl+A is the text's.
    cx.simulate_keystrokes("space ctrl-a ctrl-c");
    wait_shell("the text on the clipboard", || {
        shell.clipboard_text.lock().is_some()
    });
    let copied = shell.clipboard_text.lock().take().unwrap_or_default();
    assert_eq!(copied.lines().count(), 5000);
    assert!(copied.ends_with("Paragraph 4999"));
    assert_eq!(read_now(cx, &view), 800);
}

/// A sheet is read on down and across, and what is on screen of it stays.
#[gpui::test]
fn a_sheet_is_read_on_both_ways(cx: &mut TestAppContext) {
    let mut data = String::new();
    for r in 1..=900 {
        let _ = write!(data, r#"<row r="{r}">"#);
        for c in 0..60 {
            let name = arke_core::office::column_name(c);
            let _ = write!(data, r#"<c r="{name}{r}"><v>{}</v></c>"#, r * 100 + c);
        }
        data.push_str("</row>");
    }
    let book = fixtures::xlsx(&[("Data", &data)], &[], "");
    let (view, cx) = previewed(cx, Arc::new(FakeShell::default()), "a.xlsx", book);
    let columns = |v: &Explorer, cx: &App| match v.preview.read(cx).shown().map(|p| &p.body) {
        Some(PreviewBody::Workbook(view)) => view.book().sheet.columns(),
        _ => 0,
    };
    assert_eq!(read_now(cx, &view), 200);
    assert_eq!(view.update(cx, |v, cx| columns(v, cx)), 40);
    assert!(at(cx, "sheet-column-1".into()).is_some());
    assert!(at(cx, "sheet-column-40".into()).is_none(), "out of view");

    // Across: the columns past the fortieth.
    scroll_to(cx, &view, 0., 1.);
    let letter = at(cx, "sheet-column-40".into()).expect("the last column read");
    wait_until_app(cx, &view, "more columns", |v, cx| columns(v, cx) == 60);
    frame(cx, &view);
    let now = at(cx, "sheet-column-40".into()).expect("still on screen");
    assert!((now.left() - letter.left()).abs() < px(1.));
    assert_eq!(now.size, letter.size);
    assert_eq!(read_now(cx, &view), 800);

    // Down, to the last row and its number.
    scroll_to(cx, &view, 1., 1.);
    wait_read(cx, &view, 900);
    scroll_to(cx, &view, 1., 1.);
    let row = at(cx, "sheet-row-900".into()).expect("the last row");
    let number = at(cx, "sheet-number-900".into()).expect("its number");
    assert!((row.top() - number.top()).abs() < px(2.));
    assert!(at(cx, "sheet-column-60".into()).is_some());
}

/// The slides past the first look come in as the pane is scrolled to them, and in Quick Look as
/// they are turned to; it says how many there are from the start.
#[gpui::test]
fn a_presentation_is_read_on(cx: &mut TestAppContext) {
    let titles: Vec<String> = (1..=700).map(|n| format!("Slide {n}")).collect();
    let slides: Vec<(&str, &[&str])> = titles.iter().map(|t| (t.as_str(), &["line"][..])).collect();
    let deck = fixtures::pptx(&slides, None);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = previewed(cx, shell, "a.pptx", deck);
    assert_eq!(read_now(cx, &view), 300);
    assert!(at(cx, "pane-slide-1".into()).is_some());
    assert!(at(cx, "pane-slide-200".into()).is_none(), "out of view");

    cx.simulate_keystrokes("space end");
    wait_read(cx, &view, 700);
    let page = |v: &Explorer, cx: &App| match v.preview.read(cx).shown().map(|p| &p.body) {
        Some(PreviewBody::Slides(view)) => Some((view.page, view.count)),
        _ => None,
    };
    assert_eq!(view.update(cx, |v, cx| page(v, cx)), Some((299, 700)));
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert_eq!(view.update(cx, |v, cx| page(v, cx)), Some((699, 700)));

    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    for _ in 0..4 {
        scroll_to(cx, &view, 1., 0.);
    }
    assert!(at(cx, "pane-slide-700".into()).is_some(), "the last slide");
}
