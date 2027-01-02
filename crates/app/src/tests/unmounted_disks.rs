// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests: disks that aren't mounted (#1702). They are listed as such with their size, and
//! opening one mounts it and shows its folder. One mounted that way can be unmounted from its menu.

use super::place_names::row_menu_drawn;
use super::screen::Screen;
use super::*;

/// An encrypted disk nobody has given the password for.
const LOCKED: &str = "/dev/sdb2";

/// The disk's device file, and the folder it is mounted at once it is opened.
const DEVICE: &str = "/dev/sdb1";
const FOLDER: &str = "/media/me/Windows";
const NAME: &str = "Windows";
const ROW: &str = "sidebar Windows";
const SIZE: u64 = 816 << 30;

/// Mounts [`DEVICE`], unless the user closes the question for a password.
struct Disks {
    refused: bool,
}

impl arke_core::net::NetProbe for Disks {
    fn unc(&self, _: &Path) -> Option<PathBuf> {
        None
    }
    fn reach(&self, _: &str) -> arke_core::net::Reach {
        arke_core::net::Reach::Unknown
    }
    fn mount(&self, path: &Path, _: &dyn Fn() -> bool) -> Option<std::io::Result<PathBuf>> {
        assert!(!arke_core::fs::is_ui_thread(), "mounted on the UI thread");
        (path == Path::new(DEVICE)).then(|| {
            if self.refused {
                return Err(arke_core::net::LocationError {
                    message: "refused".to_owned(),
                    kind: arke_core::net::FailKind::Declined,
                }
                .into_io(std::io::ErrorKind::PermissionDenied));
            }
            Ok(PathBuf::from(FOLDER))
        })
    }
}

/// A window on `/t` whose sidebar lists the disk.
fn window(
    cx: &mut TestAppContext,
    refused: bool,
) -> (
    Arc<FakeFs>,
    Entity<Workspace>,
    Entity<Explorer>,
    &mut VisualTestContext,
) {
    let fs = FakeFs::new();
    fs.insert_many("/t", 1);
    fs.insert_dir("/dev", vec![file("sdb1", 0)]);
    fs.insert_dir(FOLDER, vec![dir("Users")]);
    let shell = Arc::new(FakeShell::default());
    shell.extra_places.lock().push(Place {
        label: NAME.to_owned(),
        path: PathBuf::from(DEVICE),
        kind: PlaceKind::Unmounted {
            size: SIZE,
            locked: false,
        },
    });
    shell.extra_places.lock().push(Place {
        label: "Safe".to_owned(),
        path: PathBuf::from(LOCKED),
        kind: PlaceKind::Unmounted {
            size: SIZE,
            locked: true,
        },
    });
    *shell.net_probe.lock() = Some(Arc::new(Disks { refused }));
    let (ws, cx) = setup_workspace_with(cx, Arc::clone(&fs), shell, "/t");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", |v| {
        loaded("/t")(v) && crate::drive_looks::is_unmounted(Path::new(DEVICE))
    });
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    cx.run_until_parked();
    (fs, ws, view, cx)
}

#[gpui::test]
#[cfg_attr(windows, ignore = "written with Linux paths")]
fn a_disk_that_isnt_mounted_is_listed_and_mounted_when_opened(cx: &mut TestAppContext) {
    let (_fs, ws, view, cx) = window(cx, false);
    screen::connect(cx);
    let size = arke_core::format::format_size(SIZE);
    let told = format!("{NAME}, {}", t!("sidebar.drive_unmounted", size = size));
    let row = |n: &str| n == told;
    assert!(
        Screen::read(cx)
            .with_role("TreeItem")
            .any(|n| row(n.label())),
        "{told}"
    );
    // An encrypted one has the padlock a locked drive has.
    wait_until(cx, &view, "the padlock", |_| {
        crate::drive_looks::is_locked(Path::new(LOCKED))
    });
    assert!(!crate::drive_looks::is_locked(Path::new(DEVICE)));
    ws.update(cx, |ws, cx| {
        let sidebar = ws.sidebar().read(cx);
        assert!(sidebar.tree().is_leaf(Path::new(DEVICE)), "nothing in it");
    });
    // Only what works before it is mounted.
    let rows = row_menu_drawn(cx, NAME);
    assert_eq!(rows.last(), Some(&t!("sidebar.hide_place").into_owned()));
    assert_eq!(rows.iter().filter(|r| *r != "-").count(), 4, "{rows:?}");
    cx.simulate_keystrokes("escape");

    click_drawn(cx, ROW);
    wait_until(cx, &view, "the disk's folder", loaded(FOLDER));
    view.update(cx, |v, _| {
        assert!(v.error.is_none());
        // One step of the history, from where the pane was: the device file is no stop.
        assert!(v.can_go(true));
    });
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.go_back(&crate::explorer::GoBack, window, cx));
    });
    wait_until(cx, &view, "back", loaded("/t"));
    assert!(!view.update(cx, |v, _| v.can_go(true)));
}

/// A disk that stays in the computer is unmounted, not ejected, and has none of the tools only
/// Windows has. In use, it says so in those words.
#[gpui::test]
#[cfg_attr(windows, ignore = "written with Linux paths")]
fn a_mounted_disk_of_the_computer_can_be_unmounted(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_many("/t", 1);
    fs.insert_dir(FOLDER, vec![dir("Users")]);
    let shell = Arc::new(FakeShell::default());
    shell.extra_places.lock().push(Place {
        label: NAME.to_owned(),
        path: PathBuf::from(FOLDER),
        kind: PlaceKind::Drive {
            remote: false,
            space: Some((1, 2)),
        },
    });
    shell.unmountable.lock().push(PathBuf::from(FOLDER));
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), "/t");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", |v| {
        loaded("/t")(v) && v.places.iter().any(|p| p.label == NAME)
    });
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    cx.run_until_parked();
    let rows = row_menu_drawn(cx, NAME);
    let has = |key: &str| rows.contains(&t!(key).into_owned());
    assert!(has("sidebar.unmount") && !has("sidebar.eject"), "{rows:?}");
    assert!(
        !has("menu.format_drive") && !has("menu.disk_cleanup"),
        "{rows:?}"
    );
    side_menus::pick(cx, &t!("sidebar.unmount"));
    wait_until(cx, &view, "the notice", |v| v.notice.text.is_some());
    assert_eq!(*shell.ejects.lock(), [PathBuf::from(FOLDER)]);
    let busy = crate::shell::ShellError::from(crate::shell::EjectError::BusyBy {
        name: "Notepad".into(),
    });
    let said = t!("eject.unmount_failed", name = FOLDER, error = busy).into_owned();
    view.update(cx, |v, _| assert_eq!(v.notice.text.as_ref(), Some(&said)));
}

/// Closing the question for a password leaves everything as it was, without an error.
#[gpui::test]
#[cfg_attr(windows, ignore = "written with Linux paths")]
fn a_disk_the_user_didnt_let_mount_changes_nothing(cx: &mut TestAppContext) {
    let (fs, _ws, view, cx) = window(cx, true);
    let listed = fs.listings_of(Path::new("/t"));
    click_drawn(cx, ROW);
    // The folder shown is listed again once the disk's answer is in, to be watched again.
    wait_shell_in(cx, "the answer", || {
        fs.listings_of(Path::new("/t")) > listed
    });
    wait_until(cx, &view, "the folder as it was", loaded("/t"));
    view.update(cx, |v, _| {
        assert_eq!(v.error, None);
        assert!(v.failed.is_none() && !v.can_go(true));
    });
}
