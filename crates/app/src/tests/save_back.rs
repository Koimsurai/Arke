// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Files opened from a server go back there when they are saved (#2920, #381), against real
//! servers on 127.0.0.1 and real copies on the disk. The program that opens one is made up: the
//! test writes to the copy it was given.

use super::archive_out::World;
use super::*;
use crate::explorer::ErrorAction;
use crate::op_center::{JobState, OpCenter};
use crate::remote_shell::{Sent, Taken, send_back};
use crate::shell::OpProgress;
use arke_core::remote::RemoteUrl;
use arke_remote::testing::{PASSWORD, USER, serve_sftp, serve_sftp_closed};
use arke_remote::testing_ftp::{FtpOptions, serve_ftp};
use arke_remote::{RemoteError, Remotes};

/// A server whose top folder is `root`.
struct Server {
    root: PathBuf,
    url: RemoteUrl,
}

impl Server {
    fn at(root: PathBuf, scheme: &str, port: u16) -> Self {
        let url = format!("{scheme}://{USER}@127.0.0.1:{port}/");
        Self {
            root,
            url: RemoteUrl::from_path(Path::new(&url)).unwrap(),
        }
    }

    fn sftp(root: PathBuf, remotes: &Remotes) -> Self {
        let port = serve_sftp(root.clone(), 7);
        Self::sftp_on(port, root, remotes)
    }

    fn sftp_on(port: u16, root: PathBuf, remotes: &Remotes) -> Self {
        let server = Self::at(root, "sftp", port);
        match remotes.list(&server.url) {
            Err(RemoteError::HostKeyUnknown(key)) => remotes.trust(&key).unwrap(),
            other => panic!("expected an unknown host key, got {other:?}"),
        }
        server.sign_in(remotes);
        server
    }

    fn ftp(root: PathBuf, remotes: &Remotes) -> Self {
        let ftp = serve_ftp(root.clone(), FtpOptions::default());
        let server = Self::at(root, "ftp", ftp.port);
        remotes.set_insecure_allowed(&server.url, true);
        server.sign_in(remotes);
        server
    }

    #[cfg(windows)]
    fn dav(root: PathBuf, remotes: &Remotes) -> Self {
        let port = arke_remote::testing_dav::serve_dav(root.clone());
        let server = Self::at(root, "http", port);
        remotes.set_insecure_allowed(&server.url, true);
        server.sign_in(remotes);
        server
    }

    fn sign_in(&self, remotes: &Remotes) {
        let password = Some(PASSWORD.into());
        remotes.sign_in(&self.url, password, false).unwrap();
    }

    fn file(&self, name: &str) -> PathBuf {
        self.url.join(name).to_path()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.root.join(name), text).unwrap();
    }

    /// The files there and what is in them.
    fn holds(&self) -> Vec<(String, String)> {
        let mut files: Vec<_> = std::fs::read_dir(&self.root)
            .unwrap()
            .filter_map(|item| {
                let item = item.unwrap();
                let name = item.file_name().to_string_lossy().into_owned();
                // One on its way is gone from its first name in between.
                let text = std::fs::read_to_string(item.path()).ok()?;
                Some((name, text))
            })
            .collect();
        files.sort();
        files
    }
}

/// [`Server::holds`] for comparing.
fn files(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(name, text): &(&str, &str)| ((*name).to_owned(), (*text).to_owned());
    expected.iter().map(owned).collect()
}

/// Sends the one copy that changed.
fn send(remotes: &Remotes, taken: Taken) -> Result<Sent, RemoteError> {
    let [(copy, now)] = remotes.opened().unsent().try_into().unwrap();
    send_back(remotes, &copy, now, taken, &OpProgress::default())
}

/// What every kind of server does with what was saved in a file opened from it.
fn goes_back(remotes: &Remotes, server: &Server) {
    let kind = server.url.scheme;
    server.write("a.txt", "old");
    let url = server.url.join("a.txt");
    let local = remotes.open_copy(&url, u64::MAX).unwrap();
    assert_eq!(local.file_name().unwrap(), "a.txt");
    assert!(remotes.opened().unsent().is_empty(), "{kind:?}");

    // Twice: the second time it is the file the first one left there.
    for text in ["changed here", "and again, longer"] {
        std::fs::write(&local, text).unwrap();
        assert_eq!(send(remotes, Taken::Ask).unwrap(), Sent::Done, "{kind:?}");
        assert_eq!(server.holds(), files(&[("a.txt", text)]), "{kind:?}");
        assert!(remotes.opened().unsent().is_empty(), "{kind:?}");
    }
    assert_eq!(remotes.open_copy(&url, u64::MAX).unwrap(), local);

    // Changed in both places: nothing is written before the user said what to do.
    server.write("a.txt", "changed there by someone");
    std::fs::write(&local, "mine").unwrap();
    let Sent::Changed(there) = send(remotes, Taken::Ask).unwrap() else {
        panic!("{kind:?}: written over");
    };
    assert_eq!(there.size, 24, "{kind:?}");
    let theirs = files(&[("a.txt", "changed there by someone")]);
    assert_eq!(server.holds(), theirs, "{kind:?}");
    // And changed again while they were asked.
    server.write("a.txt", "once more, by someone else");
    let again = send(remotes, Taken::Replace(there)).unwrap();
    let Sent::Changed(there) = again else {
        panic!("{kind:?}: written over");
    };
    assert_eq!(there.size, 26, "{kind:?}");
    let both = send(remotes, Taken::KeepBoth).unwrap();
    assert_eq!(both, Sent::Done, "{kind:?}");
    let mut now = vec![
        ("a (2).txt", "mine"),
        ("a.txt", "once more, by someone else"),
    ];
    assert_eq!(server.holds(), files(&now), "{kind:?}");
    // What is saved next goes where the user's file is.
    std::fs::write(&local, "mine, later").unwrap();
    assert_eq!(send(remotes, Taken::Ask).unwrap(), Sent::Done, "{kind:?}");
    now[0].1 = "mine, later";
    assert_eq!(server.holds(), files(&now), "{kind:?}");

    // Deleted there: it is made again.
    std::fs::remove_file(server.root.join("a (2).txt")).unwrap();
    std::fs::write(&local, "back").unwrap();
    assert_eq!(send(remotes, Taken::Ask).unwrap(), Sent::Done, "{kind:?}");
    now[0].1 = "back";
    assert_eq!(server.holds(), files(&now), "{kind:?}");

    // Opened again: the file of that name, not the other one.
    let opened = remotes.open_copy(&url, u64::MAX).unwrap();
    let text = std::fs::read_to_string(opened).unwrap();
    assert_eq!(text, "once more, by someone else", "{kind:?}");
    std::fs::write(&local, "the last word").unwrap();
    assert_eq!(send(remotes, Taken::Ask).unwrap(), Sent::Done, "{kind:?}");
    now[1].1 = "the last word";
    assert_eq!(server.holds(), files(&now), "{kind:?}");
}

#[test]
fn what_is_saved_goes_back_to_an_sftp_server() {
    let world = World::new();
    let server = Server::sftp(world.folder("server"), &world.remotes);
    goes_back(&world.remotes, &server);
}

/// The user may change a file and not put another in its place, as in a folder of someone else's:
/// it is written into.
#[test]
fn a_file_that_can_only_be_written_into_is() {
    let world = World::new();
    let root = world.folder("server");
    let port = serve_sftp_closed(root.clone());
    let server = Server::sftp_on(port, root, &world.remotes);
    server.write("a.txt", "a longer text than the next one");
    let url = server.url.join("a.txt");
    let local = world.remotes.open_copy(&url, u64::MAX).unwrap();
    std::fs::write(&local, "short").unwrap();
    assert_eq!(send(&world.remotes, Taken::Ask).unwrap(), Sent::Done);
    assert_eq!(server.holds(), files(&[("a.txt", "short")]));
    assert!(world.remotes.opened().unsent().is_empty());
}

#[test]
fn what_is_saved_goes_back_to_an_ftp_server() {
    let world = World::new();
    let server = Server::ftp(world.folder("server"), &world.remotes);
    goes_back(&world.remotes, &server);
}

/// Through the system's own HTTP, which only Windows has in a test.
#[cfg(windows)]
#[test]
fn what_is_saved_goes_back_to_a_webdav_server() {
    let world = World::new();
    let remotes = Remotes::new(arke_remote::RemotesConfig {
        known_hosts: None,
        cache_dir: world.path("dav-cache"),
        secrets: Arc::new(arke_remote::creds::NoSecrets),
        transport: crate::platform::sys::webdav_transport().unwrap(),
        portable: Arc::new(arke_remote::mtp::NoDevices),
    });
    let server = Server::dav(world.folder("server"), &remotes);
    goes_back(&remotes, &server);
}

/// A window on the server's folder, with `a.txt` ("old") opened from it: the copy the program got.
fn opened<'a>(
    world: &World,
    server: &Server,
    cx: &'a mut TestAppContext,
) -> (Entity<Explorer>, PathBuf, &'a mut VisualTestContext) {
    server.write("a.txt", "old");
    let (view, cx) = window(world, server, cx);
    let file = server.file("a.txt");
    view.update(cx, |v, cx| v.open_files(vec![file], cx));
    wait(cx, "opened", |_| !world.shell.opened.lock().is_empty());
    let local = world.shell.opened.lock().remove(0);
    (view, local, cx)
}

fn window<'a>(
    world: &World,
    server: &Server,
    cx: &'a mut TestAppContext,
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let (_, view, cx) = world.window(cx, &server.url.to_path());
    let disk = Arc::new(arke_core::RealFs);
    let services = Services {
        fs: Arc::new(arke_remote::RoutingFs::new(
            disk,
            Arc::clone(&world.remotes),
        )),
        shell: Arc::new(world.system()),
        remotes: Arc::clone(&world.remotes),
    };
    cx.update(|_, cx| {
        crate::finish_first::init(services.clone(), cx);
        crate::save_back::start(&services, cx);
    });
    (view, cx)
}

fn last_job(cx: &mut VisualTestContext) -> Option<JobState> {
    cx.update(|_, cx| OpCenter::jobs(cx).last().map(|job| job.state.clone()))
}

fn wait_for_files(cx: &mut VisualTestContext, server: &Server, expected: &[(&str, &str)]) {
    let expected = files(expected);
    wait(cx, "on the server", |_| server.holds() == expected);
    wait(cx, "done", |cx| {
        matches!(last_job(cx), Some(JobState::Done { .. }))
    });
}

/// Saving is all the user does: the program writes to its copy, however it does that, and the
/// server has it.
#[gpui::test]
fn saving_in_the_program_is_enough(cx: &mut TestAppContext) {
    let world = World::new();
    let server = Server::sftp(world.folder("server"), &world.remotes);
    let (view, local, cx) = opened(&world, &server, cx);
    std::fs::write(&local, "written into it").unwrap();
    wait_for_files(cx, &server, &[("a.txt", "written into it")]);

    // Written beside it and put in its place, as many programs save.
    let beside = local.with_file_name("a.tmp");
    std::fs::write(&beside, "put in its place").unwrap();
    std::fs::rename(&beside, &local).unwrap();
    wait_for_files(cx, &server, &[("a.txt", "put in its place")]);
    view.update(cx, |v, _| assert_eq!(v.error, None));
}

/// A save the system said nothing about is found when the user comes back to a window of Arke's.
#[gpui::test]
fn a_save_nobody_told_of_is_sent_on_the_way_back(cx: &mut TestAppContext) {
    let world = World::new();
    let server = Server::sftp(world.folder("server"), &world.remotes);
    server.write("a.txt", "old");
    let (_, _, cx) = world.window(cx, &server.url.to_path());
    // Its notices are the test's own: none comes for a file on the disk.
    let services = Services {
        fs: FakeFs::new(),
        shell: Arc::new(world.system()),
        remotes: Arc::clone(&world.remotes),
    };
    cx.update(|_, cx| {
        crate::finish_first::init(services.clone(), cx);
        crate::save_back::start(&services, cx);
    });
    let url = server.url.join("a.txt");
    let remotes = Arc::clone(&world.remotes);
    let opening = std::thread::spawn(move || remotes.open_copy(&url, u64::MAX).unwrap());
    let local = opening.join().unwrap();
    // The thread has looked at it as it was opened, and waits.
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(&local, "saved").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(server.holds(), files(&[("a.txt", "old")]));
    cx.update(|_, cx| crate::save_back::start(&services, cx));
    wait_for_files(cx, &server, &[("a.txt", "saved")]);
}

/// Changed on the server meanwhile: the window asks, and does as told.
#[gpui::test]
fn a_file_changed_on_the_server_is_asked_about(cx: &mut TestAppContext) {
    let world = World::new();
    let server = Server::sftp(world.folder("server"), &world.remotes);
    let (view, local, cx) = opened(&world, &server, cx);
    let asked = |cx: &mut VisualTestContext| {
        wait_until(cx, &view, "asks", |v| v.conflict_rows().is_some());
        let rows = view.update(cx, |v, _| v.conflict_rows()).unwrap();
        assert_eq!(rows, [("a.txt".to_owned(), true, None)]);
        let (title, text, _) = view.update(cx, |v, _| v.conflict_text()).unwrap();
        assert_eq!(title, t!("save_back.changed_title"));
        assert!(text.contains("a.txt"), "{text}");
        cx.run_until_parked();
    };
    server.write("a.txt", "by someone else");
    std::fs::write(&local, "mine").unwrap();
    asked(cx);
    // The answers say what happens to what was saved, not what a copy does.
    super::screen::connect(cx);
    super::kit::settle(cx);
    let buttons = super::screen::Screen::read(cx).labels("Button");
    for label in [
        t!("save_back.later"),
        t!("save_back.keep_both"),
        t!("save_back.leave"),
    ] {
        assert!(
            buttons.iter().any(|b| **b == *label),
            "{label}: {buttons:?}"
        );
    }
    // Esc: nothing is written, and it isn't asked again by itself.
    cx.simulate_keystrokes("escape");
    wait(cx, "cancelled", |cx| {
        last_job(cx) == Some(JobState::Cancelled)
    });
    assert_eq!(server.holds(), files(&[("a.txt", "by someone else")]));
    assert_eq!(world.remotes.opened().unsent().len(), 1, "still to be sent");

    // Saved again: asked again.
    std::fs::write(&local, "mine, again").unwrap();
    asked(cx);
    cx.simulate_keystrokes("2 enter");
    wait_for_files(cx, &server, &[("a.txt", "mine, again")]);

    // Skip keeps the server's: there is nothing left to be sent.
    server.write("a.txt", "someone's last word");
    std::fs::write(&local, "not that important").unwrap();
    asked(cx);
    cx.simulate_keystrokes("3 enter");
    wait(cx, "left alone", |_| {
        world.remotes.opened().unsent().is_empty()
    });
    assert_eq!(server.holds(), files(&[("a.txt", "someone's last word")]));
}

/// A server that can't be written to: the copy stays, the window says so, and the button sends it
/// once it can.
#[gpui::test]
fn what_could_not_be_sent_is_kept_and_sent_again(cx: &mut TestAppContext) {
    let world = World::new();
    let server = Server::sftp(world.folder("server"), &world.remotes);
    let (view, local, cx) = opened(&world, &server, cx);
    // Its folder is gone for a while.
    let away = world.path("away");
    std::fs::rename(&server.root, &away).unwrap();
    std::fs::write(&local, "precious").unwrap();
    wait_until(cx, &view, "told", |v| {
        v.error_action == Some(ErrorAction::SaveBack)
    });
    let text = view.update(cx, |v, _| v.error.clone()).unwrap();
    assert!(text.contains("a.txt"), "{text}");
    assert_eq!(std::fs::read_to_string(&local).unwrap(), "precious");

    std::fs::rename(&away, &server.root).unwrap();
    cx.update(|window, cx| view.update(cx, |v, cx| v.run_error_action(window, cx)));
    wait_for_files(cx, &server, &[("a.txt", "precious")]);
    view.update(cx, |v, _| assert_eq!(v.error, None));
}

/// Saved while Arke wasn't running: it says so at the next start instead of sending it without a
/// word, and the button sends it.
#[gpui::test]
fn what_was_saved_while_arke_was_closed_is_told_at_the_start(cx: &mut TestAppContext) {
    let world = World::new();
    let server = Server::sftp(world.folder("server"), &world.remotes);
    server.write("a.txt", "old");
    let url = server.url.join("a.txt");
    let local = world.remotes.open_copy(&url, u64::MAX).unwrap();
    std::fs::write(&local, "saved later").unwrap();

    let (view, cx) = window(&world, &server, cx);
    let told = t!("save_back.unsent_one", name = "a.txt").into_owned();
    wait_until(cx, &view, "told", |v| v.error.as_ref() == Some(&told));
    assert_eq!(server.holds(), files(&[("a.txt", "old")]));
    cx.update(|window, cx| view.update(cx, |v, cx| v.run_error_action(window, cx)));
    wait_for_files(cx, &server, &[("a.txt", "saved later")]);
}
