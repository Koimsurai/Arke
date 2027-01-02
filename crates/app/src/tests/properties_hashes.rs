// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for the checksum card of the Properties window: one file's values, comparing with a
//! value someone gave, and the list of several files (#503 #534 #1119 #2624 #2545).

use super::properties_window::{
    PLACEHOLDER, click, errors, info, props, read, ready, services, texts,
};
use super::*;
use crate::properties::Properties;

/// `abc`'s checksums, as the standards list them.
const SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const SHA1: &str = "a9993e364706816aba3e25717850c26c9cd0d89d";
const MD5: &str = "900150983cd24fb0d6963f7d28e17f72";
const CRC32: &str = "352441c2";

/// Whether the control or text labelled `name` is shown, as a screen reader reads the window.
fn shown(cx: &mut VisualTestContext, name: &str) -> bool {
    read(cx).find(name).is_some()
}

/// Whether the button of the checksum `name` can be pressed.
fn offered(cx: &mut VisualTestContext, name: &str) -> bool {
    let screen = read(cx);
    let node = screen.named(&format!("Calculate, {name}"));
    node.actions().contains(&"Click")
}

fn focused(cx: &mut VisualTestContext) -> String {
    read(cx)
        .focused()
        .map_or_else(String::new, |n| n.label().to_owned())
}

/// Tab until the control read as `name` has the keyboard.
fn tab_to(cx: &mut VisualTestContext, name: &str) {
    let mut seen = Vec::new();
    for _ in 0..40 {
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        let on = focused(cx);
        if on == name {
            return;
        }
        seen.push(on);
    }
    panic!("Tab never reaches {name}: {seen:?}");
}

fn press_space(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("space");
    super::dialog_keys::release(cx, "space");
}

/// `C:\h` with `abc.txt` and a copy of it, `other.txt`, a folder and a file that is online only.
fn files() -> Arc<FakeFs> {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\h",
        vec![
            file("abc.txt", 3),
            file("copy.txt", 3),
            file("other.txt", 5),
            dir("sub"),
            Entry::new("cloud.bin", EntryKind::File, 10, None, PLACEHOLDER),
        ],
    );
    fs.insert_dir(r"C:\h\sub", vec![file("abc.txt", 3)]);
    for abc in [r"C:\h\abc.txt", r"C:\h\copy.txt", r"C:\h\sub\abc.txt"] {
        fs.set_content(abc, b"abc".to_vec());
    }
    fs.set_content(r"C:\h\other.txt", b"other".to_vec());
    fs
}

fn paste(cx: &mut VisualTestContext, text: &str) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.into()));
    click(cx, "props-hash-compare");
    cx.simulate_keystrokes("ctrl-a ctrl-v");
    cx.run_until_parked();
}

/// What is said of the value in the box.
fn verdict(cx: &mut VisualTestContext) -> Option<String> {
    let screen = read(cx);
    let verdicts = [
        t!("props.hash_same").into_owned(),
        t!("props.hash_different").into_owned(),
        t!("props.hash_unknown").into_owned(),
    ];
    ["Status", "Alert"].iter().find_map(|role| {
        let mut said = screen.with_role(role).map(|n| n.label().to_owned());
        said.find(|text| verdicts.contains(text))
    })
}

/// A checksum is only worked out when asked for, shown in full and copyable.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_checksum_is_calculated_on_click_and_copied(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &files(), &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    cx.run_until_parked();
    for (name, button, want) in [
        ("SHA-256", "props-hash-sha256", SHA256),
        ("SHA-1", "props-hash-sha1", SHA1),
        ("MD5", "props-hash-md5", MD5),
        ("CRC32", "props-hash-crc32", CRC32),
    ] {
        assert_eq!(info(cx, name), None, "{name}: nothing is read until asked");
        assert!(offered(cx, name), "{name}");
        click(cx, button);
        wait_screen(cx, name, |cx| info(cx, name).as_deref() == Some(want));
        assert!(!offered(cx, name), "{name}: its value is there");
        super::screen::click(cx, &format!("{name}, Copy"));
        wait_shell("the copy", || {
            shell.clipboard_text.lock().as_deref() == Some(want)
        });
    }
    assert_eq!(info(cx, "SHA-256").as_deref(), Some(SHA256), "all stay");
}

/// The keyboard goes from the button to the value's row, stays there as Cancel turns into Copy,
/// and goes back to the button when it is cancelled (#795).
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_keyboard_follows_the_checksum(cx: &mut TestAppContext) {
    let fs = files();
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &fs, &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    cx.run_until_parked();
    fs.hang(r"C:\h\abc.txt");
    tab_to(cx, "Calculate, SHA-1");
    press_space(cx);
    cx.run_until_parked();
    assert_eq!(focused(cx), "SHA-1, Cancel");
    press_space(cx);
    cx.run_until_parked();
    assert_eq!(focused(cx), "Calculate, SHA-1", "cancelled");
    press_space(cx);
    fs.release(Path::new(r"C:\h\abc.txt"));
    wait_screen(cx, "the checksum", |cx| {
        info(cx, "SHA-1").as_deref() == Some(SHA1)
    });
    assert_eq!(focused(cx), "SHA-1, Copy");
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    let next = focused(cx);
    assert!(
        !next.is_empty() && next != "SHA-1, Copy",
        "Tab goes on: {next:?}"
    );
}

/// A checksum under way can be cancelled, and nothing arrives afterwards.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_checksum_can_be_cancelled(cx: &mut TestAppContext) {
    let size = 4 * 1024 * 1024;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\h", vec![file("big.bin", size as u64)]);
    fs.set_content(r"C:\h\big.bin", vec![7u8; size]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &fs, &shell, &[(r"C:\h\big.bin", false)]);
    ready(cx, &view);
    // The read waits until the cancel is in, so the checksum can't finish first.
    fs.hang(r"C:\h\big.bin");
    click(cx, "props-hash-sha256");
    assert!(shown(cx, "SHA-256, Cancel"), "under way");
    click(cx, "props-hash-cancel");
    assert!(!shown(cx, "SHA-256, Cancel"));
    fs.release(Path::new(r"C:\h\big.bin"));
    std::thread::sleep(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(info(cx, "SHA-256"), None, "what the thread had is dropped");
    assert!(offered(cx, "SHA-256"), "can be asked again");
}

/// One is read after the other: a second one asked for waits, and can be taken back.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_second_checksum_waits_for_the_first(cx: &mut TestAppContext) {
    let fs = files();
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &fs, &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    fs.hang(r"C:\h\abc.txt");
    for button in ["props-hash-md5", "props-hash-sha1", "props-hash-crc32"] {
        click(cx, button);
    }
    assert_eq!(info(cx, "MD5").as_deref(), Some("0%"));
    assert_eq!(info(cx, "SHA-1").as_deref(), Some("Waiting"));
    super::screen::click(cx, "CRC32, Cancel");
    assert_eq!(info(cx, "CRC32"), None, "taken back");
    fs.release(Path::new(r"C:\h\abc.txt"));
    wait_screen(cx, "both", |cx| {
        info(cx, "MD5").as_deref() == Some(MD5) && info(cx, "SHA-1").as_deref() == Some(SHA1)
    });
    assert_eq!(info(cx, "CRC32"), None);
}

/// Pasting a value tells which checksum it is, works that one out and says whether it matches.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_pasted_value_is_compared(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &files(), &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    cx.run_until_parked();
    assert_eq!(verdict(cx), None);

    paste(cx, &format!("{} *abc.txt\r\n", SHA1.to_uppercase()));
    wait_screen(cx, "the comparison", |cx| verdict(cx).is_some());
    assert_eq!(verdict(cx).as_deref(), Some("It matches"));
    assert_eq!(info(cx, "SHA-1").as_deref(), Some(SHA1));
    assert_eq!(info(cx, "SHA-256"), None, "only the one that was given");

    paste(cx, &MD5.replace('9', "8"));
    wait_screen(cx, "the comparison", |cx| verdict(cx).is_some());
    let different = t!("props.hash_different").into_owned();
    assert_eq!(verdict(cx).as_ref(), Some(&different));
    assert_eq!(errors(cx), [different], "read out at once");

    paste(cx, "abc.txt");
    let unknown = t!("props.hash_unknown").into_owned();
    assert_eq!(verdict(cx), Some(unknown));

    // Escape empties the box, and then closes the window.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(verdict(cx), None);
    assert!(cx.debug_bounds("props-hash-compare").is_some());
}

/// In a window too short for all of it, what comes of comparing is in sight: the values above the
/// box push it down.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn what_comes_of_comparing_is_in_sight(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &files(), &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    cx.run_until_parked();
    paste(cx, SHA1);
    wait_screen(cx, "the comparison", |cx| verdict(cx).is_some());

    cx.simulate_resize(gpui::size(gpui::px(700.), gpui::px(420.)));
    for (given, says) in [(SHA256, "It matches"), ("abc.txt", "")] {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(given.into()));
        cx.simulate_keystrokes("ctrl-a ctrl-v");
        wait_screen(cx, "the comparison", |cx| {
            verdict(cx).is_some_and(|said| says.is_empty() || said == says)
        });
        super::kit::refresh(cx);
        cx.run_until_parked();
        let page = cx.debug_bounds("props-page").unwrap();
        for id in ["props-hash-compare", "props-hash-verdict"] {
            let at = cx.debug_bounds(id).unwrap();
            assert!(
                at.top() >= page.top() && at.bottom() <= page.bottom(),
                "{given}: {id} at {at:?} in {page:?}"
            );
        }
    }
}

/// A value that is typed is compared on Enter: on the way it is one of another kind.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_typed_value_is_compared_on_enter(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &files(), &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    click(cx, "props-hash-compare");
    cx.simulate_input(CRC32);
    cx.run_until_parked();
    assert_eq!(verdict(cx), None);
    assert_eq!(info(cx, "CRC32"), None, "nothing is read yet");
    cx.simulate_keystrokes("enter");
    wait_screen(cx, "the comparison", |cx| verdict(cx).is_some());
    assert_eq!(verdict(cx).as_deref(), Some("It matches"));
}

/// A file that can't be read says why, and its checksum can be asked for again.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_checksum_that_failed_can_be_tried_again(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\h", vec![file("abc.txt", 3)]);
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = props(cx, &fs, &shell, &[(r"C:\h\abc.txt", false)]);
    ready(cx, &view);
    // It goes between being listed and being read.
    fs.remove(Path::new(r"C:\h"), "abc.txt");
    click(cx, "props-hash-md5");
    wait_screen(cx, "the failure", |cx| {
        cx.debug_bounds("props-hash-error").is_some()
    });
    assert!(offered(cx, "MD5"));
    assert_eq!(focused(cx), "MD5, Retry", "in place of Cancel");
    fs.insert_dir(r"C:\h", vec![file("abc.txt", 3)]);
    fs.set_content(r"C:\h\abc.txt", b"abc".to_vec());
    press_space(cx);
    wait_screen(cx, "the checksum", |cx| {
        info(cx, "MD5").as_deref() == Some(MD5)
    });
}

/// A file that is not on this device is never read for a checksum, nor is a folder.
#[gpui::test]
fn a_cloud_file_and_a_folder_have_no_checksums(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let fs = files();
    for (path, is_dir) in [(r"C:\h\cloud.bin", false), (r"C:\h\sub", true)] {
        let (view, cx) = props(cx, &fs, &shell, &[(path, is_dir)]);
        ready(cx, &view);
        cx.run_until_parked();
        assert!(cx.debug_bounds("props-hash-sha256").is_none(), "{path}");
    }
}

fn several<'a>(
    cx: &'a mut TestAppContext,
    fs: &Arc<FakeFs>,
    shell: &Arc<FakeShell>,
) -> (Entity<Properties>, &'a mut VisualTestContext) {
    let targets = [
        (r"C:\h\abc.txt", false),
        (r"C:\h\other.txt", false),
        (r"C:\h\sub", true),
        (r"C:\h\cloud.bin", false),
        (r"C:\h\copy.txt", false),
    ];
    let (view, cx) = props(cx, fs, shell, &targets);
    ready(cx, &view);
    cx.run_until_parked();
    (view, cx)
}

/// The lines of the list, in order.
fn lines(cx: &mut VisualTestContext) -> Vec<String> {
    let screen = read(cx);
    let nodes = screen.in_order().into_iter();
    let lines = nodes.filter(|n| n.role() == "ListBoxOption");
    lines.map(|n| n.label().to_owned()).collect()
}

/// Several files: one checksum of each in a list, the same ones marked, and all copied at once as
/// checksum files have them. Folders aren't in it, and a file online only isn't downloaded.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn several_files_are_listed_with_their_checksums(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = several(cx, &files(), &shell);
    assert!(cx.debug_bounds("props-hash-compare").is_none());
    assert!(cx.debug_bounds("props-hash-list").is_none());

    click(cx, "props-hash-md5");
    wait_screen(cx, "the checksums", |cx| {
        cx.debug_bounds("props-hash-copy-all").is_some()
    });
    let other = "795f3202b17cb6bc3d4b771d8c6c9eaf";
    let listed = lines(cx);
    assert_eq!(listed.len(), 4, "{listed:?}");
    assert_eq!(listed[0], format!("abc.txt, {MD5}, Same"));
    assert_eq!(listed[1], format!("other.txt, {other}"));
    assert!(listed[2].starts_with("cloud.bin, "), "{listed:?}");
    assert_eq!(listed[3], format!("copy.txt, {MD5}, Same"));
    assert!(!offered(cx, "MD5"));

    click(cx, "props-hash-copy-all");
    wait_shell("the copy", || shell.clipboard_text.lock().is_some());
    assert_eq!(
        shell.clipboard_text.lock().as_deref(),
        Some(format!("{MD5}  abc.txt\r\n{other}  other.txt\r\n{MD5}  copy.txt").as_str())
    );

    // Another one takes its place, and what was worked out stays for when it is asked for again.
    click(cx, "props-hash-crc32");
    wait_screen(cx, "the other checksum", |cx| {
        lines(cx).first().map(String::as_str) == Some(&format!("abc.txt, {CRC32}, Same"))
    });
    assert!(offered(cx, "MD5"));
}

/// The list of several files from the keyboard: from the button to Cancel and Copy all, and the
/// arrow keys go along the lines.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_list_of_checksums_works_from_the_keyboard(cx: &mut TestAppContext) {
    let fs = files();
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = several(cx, &fs, &shell);
    fs.hang(r"C:\h\other.txt");
    tab_to(cx, "Calculate, SHA-256");
    press_space(cx);
    wait_screen(cx, "the first file", |cx| {
        lines(cx).first().is_some_and(|line| line.contains(SHA256))
    });
    assert_eq!(focused(cx), "Cancel");
    assert!(texts(cx).iter().any(|t| t == "1 of 3"), "{:?}", texts(cx));

    // Cancelled: the first file's value stays, and the rest can still be asked for.
    press_space(cx);
    cx.run_until_parked();
    assert_eq!(focused(cx), "Calculate, SHA-256");
    assert!(lines(cx)[0].contains(SHA256));
    fs.release(Path::new(r"C:\h\other.txt"));
    press_space(cx);
    wait_screen(cx, "all", |cx| lines(cx)[3].contains(SHA256));
    wait_screen(cx, "the end", |cx| focused(cx) == "Copy all");

    cx.simulate_keystrokes("shift-tab");
    cx.run_until_parked();
    assert_eq!(focused(cx), lines(cx)[0], "the list, at its first line");
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(focused(cx), lines(cx)[1]);
    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert_eq!(focused(cx), lines(cx)[3]);
}

/// "Checksums" in the menu of files is off until it is turned on, or with Shift held. It opens the
/// Properties window with the keyboard on the first checksum. Folders don't have it.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_menu_opens_the_window_at_the_checksums(cx: &mut TestAppContext) {
    let fs = files();
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = setup(cx, fs, shell, r"C:\h");
    wait_until(cx, &view, "the folder", loaded(r"C:\h"));
    let hashes = t!("props.hashes").into_owned();
    let has = |cx: &mut VisualTestContext, row: usize| {
        right_click(&view, cx, Some(row));
        let labels = menu_labels(&view, cx).expect("a menu opens");
        labels.contains(&hashes)
    };
    // The folder is the first row.
    assert!(!has(cx, 1), "off at first");
    cx.simulate_keystrokes("escape");
    cx.simulate_modifiers_change(gpui::Modifiers::shift());
    assert!(has(cx, 1), "the whole menu");
    cx.simulate_keystrokes("escape");
    cx.simulate_modifiers_change(gpui::Modifiers::none());

    super::kit::change(cx, |s| s.menu_hidden.clear());
    assert!(!has(cx, 0), "a folder");
    cx.simulate_keystrokes("escape");
    assert!(has(cx, 1));
    run_command(&view, cx, crate::explorer::MenuCommand::Checksums);
    cx.run_until_parked();
    let opened = cx
        .windows()
        .into_iter()
        .find_map(|w| w.downcast::<Properties>());
    let opened = opened.expect("the Properties window");
    let mut cx = VisualTestContext::from_window(opened.into(), &cx.cx);
    let cx = &mut cx;
    wait_screen(cx, "the keyboard there", |cx| {
        focused(cx) == "Calculate, SHA-256"
    });
    press_space(cx);
    wait_screen(cx, "the checksum", |cx| {
        info(cx, "SHA-256").as_deref() == Some(SHA256)
    });
}

/// Files of the same name, as search results have them, are told apart by their folders.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn files_of_the_same_name_are_listed_with_their_folder(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let fs = files();
    let targets = [
        (r"C:\h\abc.txt", false),
        (r"C:\h\sub\abc.txt", false),
        (r"C:\h\copy.txt", false),
    ];
    let (view, cx) = super::properties_window::props_with(cx, services(&fs, &shell), &targets);
    ready(cx, &view);
    click(cx, "props-hash-crc32");
    wait_screen(cx, "the checksums", |cx| {
        cx.debug_bounds("props-hash-copy-all").is_some()
    });
    let names: Vec<String> = lines(cx)
        .iter()
        .map(|line| line.split(", ").next().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(names, [r"C:\h\abc.txt", r"C:\h\sub\abc.txt", "copy.txt"]);
}
