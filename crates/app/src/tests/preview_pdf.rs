// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for a PDF in the preview: selecting its text (#2450), and zooming it in the side
//! pane and moving it about (#1175). The fake shell's PDFs have five square pages.

use super::kit::{bounds, change, click_at, draw_until, drawn, previewed, right_click_at};
use super::quick_look::{cursor_at, shown_cursor};
use super::*;
use arke_core::pdf_text::TextPiece;
use gpui::{Bounds, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent, point, px};

/// Width of a character and height of a line, in parts of the page.
const LETTER: f32 = 0.02;
const LINE: f32 = 0.05;

/// A page with these lines, from a tenth in and a tenth down, a tenth apart.
fn page(lines: &[&str]) -> Vec<TextPiece> {
    let piece = |(ix, line): (usize, &&str)| {
        let top = 0.1 + 0.1 * ix as f32;
        let count = line.chars().count();
        TextPiece {
            text: (*line).to_owned(),
            bounds: [0.1, top, 0.1 + LETTER * count as f32, top + LINE],
            starts: (0..count).map(|at| 0.1 + LETTER * at as f32).collect(),
            same_line: false,
        }
    };
    lines.iter().enumerate().map(piece).collect()
}

fn five_pages() -> Vec<Vec<TextPiece>> {
    vec![
        page(&["alpha beta", "gamma"]),
        page(&["delta"]),
        page(&[]),
        page(&["epsilon"]),
        page(&["zeta"]),
    ]
}

/// Before character `letter` of line `line` on page `page` (from 1).
fn letter(cx: &mut VisualTestContext, page: u32, line: usize, letter: usize) -> Point<Pixels> {
    let sheet = bounds(cx, &format!("pdf-text-{page}"));
    let across = 0.1 + LETTER * letter as f32;
    let down = 0.1 + 0.1 * line as f32 + LINE / 2.;
    sheet.origin + point(sheet.size.width * across, sheet.size.height * down)
}

/// Two PDFs with the preview pane on, the first selected and shown.
fn pdf_in_pane<'a>(
    cx: &'a mut TestAppContext,
    shell: &Arc<FakeShell>,
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let dir = r"C:\pdf";
    let fs = FakeFs::new();
    fs.insert_dir(dir, vec![file("a.pdf", 100), file("b.pdf", 100)]);
    let (view, cx) = setup(cx, fs, Arc::clone(shell), dir);
    wait_until(cx, &view, "load", loaded(dir));
    cx.simulate_resize(gpui::size(px(1500.), px(900.)));
    change(cx, |st| st.preview_pane = true);
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "the PDF", previewed);
    draw_until(cx, "the first page", |cx| drawn(cx, "pdf-text-1"));
    (view, cx)
}

fn with_text() -> Arc<FakeShell> {
    let shell = Arc::new(FakeShell::default());
    *shell.pdf_text.lock() = Some(five_pages());
    shell
}

/// The pointer at `at`, until the page's text is known there.
fn over_text(cx: &mut VisualTestContext, at: Point<Pixels>) {
    draw_until(cx, "the text under the pointer", |cx| {
        cursor_at(cx, at) == "IBeam"
    });
}

fn press_and_move(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_move(from, None, Modifiers::none());
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn let_go(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn copied(shell: &FakeShell) -> String {
    wait_shell("the text on the clipboard", || {
        shell.clipboard_text.lock().is_some()
    });
    shell.clipboard_text.lock().take().unwrap_or_default()
}

fn turn_wheel(cx: &mut VisualTestContext, at: Point<Pixels>, lines: f32, modifiers: Modifiers) {
    cx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers,
        ..ScrollEvent::default()
    });
    cx.run_until_parked();
}

fn ctrl() -> Modifiers {
    Modifiers {
        control: true,
        ..Modifiers::default()
    }
}

/// #2450: a drag over a PDF's text in the pane selects it and Ctrl+C copies it. The text is read
/// only once the pointer is on the page: looking through a folder reads none.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_drag_over_a_pdf_selects_its_text(cx: &mut TestAppContext) {
    let shell = with_text();
    let (_view, cx) = pdf_in_pane(cx, &shell);
    assert!(shell.pdf_text_asked.lock().is_empty(), "none read yet");

    let (from, to) = (letter(cx, 1, 0, 6), letter(cx, 1, 1, 3));
    over_text(cx, from);
    assert_eq!(*shell.pdf_text_asked.lock(), [0], "the page's, once");
    press_and_move(cx, from, to);
    let_go(cx, to);
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(copied(&shell), "beta\r\ngam");
    assert!(shell.clipboard().is_none(), "no file on the clipboard");

    let beside = letter(cx, 1, 5, 30);
    assert_eq!(cursor_at(cx, beside), "none", "no text there");
}

/// #2450: Ctrl+A in Quick Look on a PDF takes the text of every page, which Ctrl+C copies; the
/// list behind keeps its one item.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn ctrl_a_in_quick_look_takes_every_page(cx: &mut TestAppContext) {
    let shell = with_text();
    let (view, cx) = pdf_in_pane(cx, &shell);
    cx.simulate_keystrokes("space");
    draw_until(cx, "Quick Look", |cx| drawn(cx, "ql-paper"));
    cx.simulate_keystrokes("ctrl-a ctrl-c");
    assert_eq!(
        copied(&shell),
        "alpha beta\r\ngamma\r\ndelta\r\nepsilon\r\nzeta"
    );
    assert_eq!(view.update(cx, |v, _| v.selection.len()), 1);
}

/// A PDF whose text can't be had has the arrow and no menu, and leaves Ctrl+A to the list once
/// that is known.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_pdf_without_text_leaves_the_keys_to_the_list(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = pdf_in_pane(cx, &shell);
    let at = letter(cx, 1, 0, 2);
    assert_eq!(cursor_at(cx, at), "none", "the window's own");
    wait_shell("the text asked for", || {
        !shell.pdf_text_asked.lock().is_empty()
    });
    cx.run_until_parked();
    right_click_at(cx, at);
    assert_eq!(menu_labels(&view, cx), None);

    cx.simulate_keystrokes("space");
    draw_until(cx, "Quick Look", |cx| drawn(cx, "ql-paper"));
    draw_until(cx, "every file selected", |cx| {
        cx.simulate_keystrokes("ctrl-a");
        view.update(cx, |v, _| v.selection.len()) == 2
    });
}

/// The right click on a PDF's text opens the text's menu.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_right_click_on_a_pdf_offers_its_text(cx: &mut TestAppContext) {
    let shell = with_text();
    let (view, cx) = pdf_in_pane(cx, &shell);
    let at = letter(cx, 1, 0, 2);
    over_text(cx, at);
    right_click_at(cx, at);
    assert!(menu_labels(&view, cx).is_some());
    run_command(&view, cx, MenuCommand::SelectAllText);
    right_click_at(cx, at);
    run_command(&view, cx, MenuCommand::CopyText);
    assert!(copied(&shell).ends_with("epsilon\r\nzeta"));
}

/// #1175: Ctrl+wheel zooms a PDF in the pane around the pointer, rendering it that large; the
/// chip and Ctrl+0 take it back, and the next file starts unzoomed.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_pdf_in_the_pane_zooms_around_the_pointer(cx: &mut TestAppContext) {
    let shell = with_text();
    let (view, cx) = pdf_in_pane(cx, &shell);
    let fits = bounds(cx, "pdf-text-1");
    assert!(!drawn(cx, "pane-doc-zoom"), "nothing to take back");
    let at = letter(cx, 1, 4, 20);
    let part = |sheet: Bounds<Pixels>| {
        let off = at - sheet.origin;
        (off.x / sheet.size.width, off.y / sheet.size.height)
    };

    for _ in 0..4 {
        turn_wheel(cx, at, 3., ctrl());
    }
    super::kit::refresh(cx);
    let zoomed = bounds(cx, "pdf-text-1");
    assert!(
        zoomed.size.width > fits.size.width * 1.4,
        "{fits:?} to {zoomed:?}"
    );
    let (was, is) = (part(fits), part(zoomed));
    assert!(
        (was.0 - is.0).abs() < 0.02 && (was.1 - is.1).abs() < 0.02,
        "under the pointer: {was:?}, now {is:?}"
    );
    let largest = |shell: &FakeShell| {
        let renders = shell.pdf_renders.lock();
        renders.iter().map(|(_, _, (w, _))| *w).max()
    };
    let wide = f32::from(zoomed.size.width) as u32;
    wait_shell("the page as large as shown", || {
        largest(&shell).is_some_and(|w| w >= wide)
    });

    let chip = bounds(cx, "pane-doc-zoom").center();
    click_at(cx, chip);
    assert!(!drawn(cx, "pane-doc-zoom"));
    assert_eq!(bounds(cx, "pdf-text-1").size, fits.size);

    cx.simulate_keystrokes("ctrl-=");
    assert!(drawn(cx, "pane-doc-zoom"), "the keys zoom it too");
    cx.simulate_keystrokes("ctrl-0");
    assert!(!drawn(cx, "pane-doc-zoom"));

    cx.simulate_keystrokes("ctrl-=");
    cx.simulate_keystrokes("down");
    wait_until_app(cx, &view, "the next PDF", |v, cx| {
        let shown = v.preview.read(cx).shown();
        shown.is_some_and(|p| p.path.ends_with("b.pdf")) && previewed(v, cx)
    });
    super::kit::refresh(cx);
    assert!(!drawn(cx, "pane-doc-zoom"), "each file starts at 100%");
}

/// Zoomed in, a drag beside the text moves the page, under a hand; on the text it selects.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_zoomed_pdf_is_dragged_about(cx: &mut TestAppContext) {
    let shell = with_text();
    let (view, cx) = pdf_in_pane(cx, &shell);
    for _ in 0..5 {
        cx.simulate_keystrokes("ctrl-=");
    }
    super::kit::refresh(cx);
    let frame = bounds(cx, "pane-paper");
    let before = bounds(cx, "pdf-text-1");
    let from = frame.center();
    // Twice: the text there is known by the second.
    cursor_at(cx, from);
    wait_shell("the text asked for", || {
        !shell.pdf_text_asked.lock().is_empty()
    });
    cx.run_until_parked();
    assert_eq!(cursor_at(cx, from), "OpenHand");

    let to = from + point(px(-30.), px(-40.));
    press_and_move(cx, from, to);
    assert_eq!(shown_cursor(cx), "ClosedHand");
    let_go(cx, to);
    super::kit::refresh(cx);
    let after = bounds(cx, "pdf-text-1");
    assert_eq!(after.origin, before.origin + point(px(-30.), px(-40.)));
    assert!(!view.update(cx, |v, cx| v.preview.read(cx).has_text_selection()));
    assert_eq!(shown_cursor(cx), "OpenHand");
}
