// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests: the branch in the status row and its menu (#268, `explorer/git.rs`), with real
//! repositories and a server that is a folder. What each task does and when it stops is tested in
//! `arke-remote` (`hub/git/tests.rs`), and how branches are read in `arke-core`.

use std::process::Command;

use arke_remote::testing::{PASSWORD, USER, serve_sftp};

use super::kit::wait;
use super::network::{alerts, type_in};
use super::screen::{self, Screen};
use super::*;

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("no-such-file"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {said}");
}

fn commit(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", name]);
}

/// `project`, on `main`, and `other` of the same server.
struct Project(tempfile::TempDir);

impl Project {
    fn new() -> Self {
        let made = tempfile::tempdir().unwrap();
        let top = made.path();
        git(top, &["init", "-q", "--bare", "-b", "main", "server.git"]);
        for name in ["project", "other"] {
            git(top, &["clone", "-q", "server.git", name]);
            let dir = top.join(name);
            for (key, value) in [
                ("user.name", "A Tester"),
                ("user.email", "tester@example.com"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
            ] {
                git(&dir, &["config", key, value]);
            }
            if name == "project" {
                git(&dir, &["checkout", "-q", "-b", "main"]);
                commit(&dir, "a.txt", "one\n");
                git(&dir, &["push", "-q", "-u", "origin", "main"]);
            }
        }
        Self(made)
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    /// Someone else sends a file to the server.
    fn elsewhere(&self, name: &str, text: &str) {
        let other = self.dir("other");
        commit(&other, name, text);
        git(&other, &["push", "-q", "origin", "HEAD:main"]);
    }

    /// Opens the project in a window, a screen reader connected.
    fn open<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        let services = Services {
            fs: Arc::new(arke_core::RealFs),
            shell: Arc::new(FakeShell::default()),
            remotes: crate::remote_shell::test_remotes(),
        };
        let dir = self.dir("project");
        let (ws, cx) = setup_workspace_services(cx, services, dir.clone());
        let view = ws.update(cx, |ws, _| ws.active_view().clone());
        wait_until(cx, &view, "load", loaded(&dir.to_string_lossy()));
        cx.update(|window, _| window.activate_window());
        screen::connect(cx);
        (ws, cx)
    }
}

/// Waits until something of that role is called that.
fn shows(cx: &mut VisualTestContext, role: &str, name: &str) {
    wait(cx, &format!("{role} {name:?}"), |cx| {
        cx.executor().advance_clock(Duration::from_millis(100));
        let labels = Screen::read(cx).labels(role);
        labels.iter().any(|label| label == name)
    });
}

/// Goes to the menu from the files with F6.
fn go_to_menu(cx: &mut VisualTestContext) {
    for _ in 0..8 {
        cx.simulate_keystrokes("f6");
        cx.run_until_parked();
        if kit::drawn(cx, "git-menu") {
            return;
        }
    }
    panic!("F6 doesn't reach the menu");
}

fn read_by_screen_reader(cx: &mut VisualTestContext) -> String {
    let screen = Screen::read(cx);
    screen.focused().map_or_default(|n| n.label().to_owned())
}

/// Everything from the keyboard: making a branch, going back by typing its name, and deleting.
#[gpui::test]
fn branches_are_made_switched_and_deleted(cx: &mut TestAppContext) {
    let project = Project::new();
    let (_ws, cx) = project.open(cx);
    shows(cx, "Button", "On branch main");
    go_to_menu(cx);
    assert_eq!(read_by_screen_reader(cx), "main, Current");

    // A name that won't do is said, and can be put right.
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    cx.simulate_input("no..good");
    cx.simulate_keystrokes("enter");
    shows(cx, "Alert", "“no..good” can't be the name of a branch");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("work");
    cx.simulate_keystrokes("enter");
    shows(cx, "Button", "On branch work");
    assert!(!kit::drawn(cx, "git-menu"), "done: out of the way");
    commit(&project.dir("project"), "b.txt", "b\n");

    go_to_menu(cx);
    shows(cx, "MenuItem", "main, Today");
    cx.simulate_input("ma");
    cx.simulate_keystrokes("enter");
    shows(cx, "Button", "On branch main");
    assert!(!project.dir("project").join("b.txt").exists());

    // It has a commit no other branch has: asked first.
    go_to_menu(cx);
    shows(cx, "MenuItem", "work, Today");
    cx.simulate_keystrokes("down");
    assert_eq!(read_by_screen_reader(cx), "work, Today");
    cx.simulate_keystrokes("delete");
    shows(cx, "Button", "Delete branch");
    screen::click(cx, "Delete branch");
    wait(cx, "the branch is gone", |_| {
        let branch = project.dir("project").join(".git/refs/heads/work");
        !branch.exists()
    });
}

/// A line sets "New branch…" off from the branches once they scroll, the last one cut off there.
#[gpui::test]
fn a_line_ends_branches_that_scroll(cx: &mut TestAppContext) {
    let project = Project::new();
    let (_ws, cx) = project.open(cx);
    shows(cx, "Button", "On branch main");
    go_to_menu(cx);
    assert!(!kit::drawn(cx, "git-branches-end"));
    cx.simulate_keystrokes("escape");

    for ix in 0..20 {
        git(
            &project.dir("project"),
            &["branch", &format!("topic-{ix:02}")],
        );
    }
    wait(cx, "the line", |cx| {
        if !kit::drawn(cx, "git-menu") {
            go_to_menu(cx);
        }
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        let shown = kit::drawn(cx, "git-branches-end");
        if !shown {
            cx.simulate_keystrokes("escape");
        }
        shown
    });
}

/// What is new on the server is counted once asked for, taken in and sent back.
#[gpui::test]
fn the_server_is_asked_and_brought_up_to_date(cx: &mut TestAppContext) {
    let project = Project::new();
    git(&project.dir("other"), &["pull", "-q", "origin", "main"]);
    project.elsewhere("theirs.txt", "t\n");
    let (_ws, cx) = project.open(cx);
    shows(cx, "Button", "On branch main");

    go_to_menu(cx);
    cx.simulate_keystrokes("up");
    assert!(read_by_screen_reader(cx).starts_with("Check for updates"));
    cx.simulate_keystrokes("enter");
    shows(cx, "Button", "On branch main, 1 commit to pull");
    assert!(kit::drawn(cx, "git-menu"), "what it found is read there");
    shows(cx, "MenuItem", "Pull, 1");
    cx.simulate_keystrokes("escape");

    commit(&project.dir("project"), "mine.txt", "m\n");
    let both = "On branch main, 1 commit to pull, 1 commit to push";
    shows(cx, "Button", both);
    go_to_menu(cx);
    // Up from the first row goes round to the last.
    cx.simulate_keystrokes("up up");
    assert_eq!(read_by_screen_reader(cx), "Sync");
    cx.simulate_keystrokes("enter");
    shows(cx, "Button", "On branch main");
    assert!(project.dir("project").join("theirs.txt").exists());
    git(&project.dir("other"), &["pull", "-q", "origin", "main"]);
    assert!(project.dir("other").join("mine.txt").exists());
}

/// Both changed the same line: it is said, the terminal is offered, and nothing was changed.
#[gpui::test]
fn what_cannot_be_merged_is_left_alone(cx: &mut TestAppContext) {
    let project = Project::new();
    git(&project.dir("other"), &["pull", "-q", "origin", "main"]);
    project.elsewhere("a.txt", "theirs\n");
    commit(&project.dir("project"), "a.txt", "mine\n");
    let (ws, cx) = project.open(cx);
    shows(cx, "Button", "On branch main, 1 commit to push");
    go_to_menu(cx);
    cx.simulate_keystrokes("up up enter");
    shows(cx, "Button", &t!("menu.open_terminal"));
    let (toasts, branch) = (kit::bounds(cx, "toasts"), kit::bounds(cx, "git-chip"));
    assert!(toasts.bottom() < branch.top(), "the branch stays on view");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    let error = view.update(cx, |v, _| v.error.clone()).unwrap();
    assert!(error.contains("a.txt"), "{error}");
    let text = std::fs::read_to_string(project.dir("project").join("a.txt")).unwrap();
    assert_eq!(text, "mine\n");
}

/// A server that has to be known and signed in to: its key is asked about alone, then who signs in,
/// again when that was wrong, and what was begun goes on. Escape gives it up.
#[gpui::test]
fn a_server_asks_to_sign_in(cx: &mut TestAppContext) {
    let project = Project::new();
    git(&project.dir("other"), &["pull", "-q", "origin", "main"]);
    project.elsewhere("theirs.txt", "t\n");
    let port = serve_sftp(project.0.path().to_path_buf(), 21);
    let address = format!("ssh://{USER}@127.0.0.1:{port}/server.git");
    let dir = project.dir("project");
    git(&dir, &["remote", "set-url", "origin", &address]);
    let (ws, cx) = project.open(cx);
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    shows(cx, "Button", "On branch main");
    let check = |cx: &mut VisualTestContext| {
        go_to_menu(cx);
        cx.simulate_keystrokes("up enter");
    };
    let password = t!("net.password_or_agent");
    let asks_password = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        Screen::read(cx).find(&password).is_some()
    };

    check(cx);
    shows(cx, "Button", &t!("net.key_trust"));
    assert!(!asks_password(cx), "nothing to type yet");
    // It is about the server, not a sign-in.
    let asked = [
        t!("net.first_connection", name = format!("127.0.0.1:{port}")),
        t!("net.key_new_body"),
    ];
    assert_eq!(alerts(cx), [asked.join("\n")]);
    cx.simulate_keystrokes("enter");
    shows(cx, "RadioButton", &t!("net.key_file"));
    screen::click(cx, &t!("net.password"));
    type_in(cx, &password, "wrong");
    cx.simulate_keystrokes("enter");
    let wrong = arke_remote::RemoteError::LoginFailed.to_string();
    wait(cx, "the wrong password is said", |cx| {
        cx.run_until_parked();
        alerts(cx) == [wrong.clone()]
    });

    // Given up: nothing goes on behind it.
    cx.simulate_keystrokes("escape");
    shows(cx, "Button", "On branch main");
    assert!(ws.update(cx, |ws, _| ws.net_dialog_for_test()).is_none());

    check(cx);
    shows(cx, "RadioButton", &t!("net.key_file"));
    screen::click(cx, &t!("net.password"));
    type_in(cx, &password, PASSWORD);
    cx.simulate_keystrokes("enter");
    shows(cx, "Button", "On branch main, 1 commit to pull");
    assert!(ws.update(cx, |ws, _| ws.net_dialog_for_test()).is_none());
}

/// The corner goes with the project: into its folders, not out of it.
#[gpui::test]
fn the_branch_shows_in_the_project_only(cx: &mut TestAppContext) {
    let project = Project::new();
    std::fs::create_dir(project.dir("project").join("sub")).unwrap();
    let (ws, cx) = project.open(cx);
    shows(cx, "Button", "On branch main");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    let go = |cx: &mut VisualTestContext, to: PathBuf| {
        view.update(cx, |v, cx| v.navigate(to.clone(), NavKind::New, cx));
        wait_until(cx, &view, "load", loaded(&to.to_string_lossy()));
        kit::draw(cx);
        kit::drawn(cx, "git-chip")
    };
    assert!(go(cx, project.dir("project").join("sub")), "at once");
    assert!(!go(cx, project.0.path().to_path_buf()));
}
