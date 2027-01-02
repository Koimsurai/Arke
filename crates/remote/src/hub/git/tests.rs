// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! With real repositories, made and looked at with `git`, and servers on this PC.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use base64::Engine as _;

use super::*;
use crate::creds::SecretStore;
use crate::hub::RemotesConfig;
use crate::testing::{PASSWORD, USER, serve_sftp};

/// Saved sign-ins, by name.
#[derive(Default)]
struct Saved(Mutex<HashMap<String, (String, String)>>);

impl SecretStore for Saved {
    fn load(&self, _: &RemoteUrl) -> Option<String> {
        None
    }
    fn save(&self, url: &RemoteUrl, secret: &str) {
        let user = url.user.clone().unwrap_or_default();
        self.save_login(&crate::creds::target_name(url), &user, secret);
    }
    fn forget(&self, _: &RemoteUrl) {}
    fn login(&self, name: &str) -> Option<(String, String)> {
        self.0.lock().get(name).cloned()
    }
    fn save_login(&self, name: &str, user: &str, secret: &str) {
        let login = (user.to_owned(), secret.to_owned());
        self.0.lock().insert(name.to_owned(), login);
    }
}

struct NoHttp;

impl crate::dav::Transport for NoHttp {
    fn send(
        &self,
        _: crate::dav::Request<'_>,
        _: &mut dyn std::io::Write,
        _: crate::dav::Progress<'_>,
    ) -> crate::RemoteResult<u16> {
        Err(RemoteError::Timeout)
    }
}

/// A server's repository and a copy of it, as someone works with.
struct Pair {
    made: tempfile::TempDir,
    remotes: Arc<Remotes>,
    saved: Arc<Saved>,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("no-such-file"))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {args:?}: {said}");
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned()
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Saves these files in a commit.
fn commit(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        write(dir, name, text);
    }
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", files[0].0]);
}

fn read(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

impl Pair {
    fn new() -> Self {
        // The settings of whoever runs the tests stay out of it. Once, before any repository.
        static ALONE: OnceLock<()> = OnceLock::new();
        ALONE.get_or_init(|| {
            use git2::ConfigLevel::{Global, System, XDG};
            for level in [Global, System, XDG] {
                // SAFETY: `get_or_init` runs this once, before any test opens a repository.
                unsafe { git2::opts::set_search_path(level, "C:/no such folder") }.unwrap();
            }
        });
        let made = tempfile::tempdir().unwrap();
        let saved = Arc::new(Saved::default());
        let pair = Self {
            remotes: Remotes::new(RemotesConfig {
                known_hosts: None,
                cache_dir: made.path().join("cache"),
                secrets: Arc::clone(&saved) as Arc<dyn SecretStore>,
                transport: Arc::new(NoHttp),
                portable: Arc::new(crate::mtp::NoDevices),
            }),
            made,
            saved,
        };
        for name in ["here", "other"] {
            if name == "here" {
                let dir = pair.made.path();
                git(dir, &["init", "-q", "--bare", "-b", "main", "server.git"]);
            }
            git(pair.made.path(), &["clone", "-q", "server.git", name]);
            let dir = pair.dir(name);
            for (key, value) in [
                ("user.name", "A Tester"),
                ("user.email", "tester@example.com"),
                ("commit.gpgsign", "false"),
                ("core.autocrlf", "false"),
            ] {
                git(&dir, &["config", key, value]);
            }
            if name == "here" {
                git(&dir, &["checkout", "-q", "-b", "main"]);
                commit(&dir, &[("a.txt", "one\ntwo\nthree\n"), ("b.txt", "b\n")]);
                git(&dir, &["push", "-q", "-u", "origin", "main"]);
            }
        }
        pair
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.made.path().join(name)
    }

    fn here(&self) -> PathBuf {
        self.dir("here")
    }

    /// Commits something elsewhere and sends it to the server.
    fn elsewhere(&self, files: &[(&str, &str)]) {
        let other = self.dir("other");
        git(&other, &["pull", "-q"]);
        commit(&other, files);
        git(&other, &["push", "-q"]);
    }

    fn does(&self, task: &GitTask) -> Result<GitDone, GitStop> {
        self.remotes.git(&self.here(), task, &Arc::default())
    }

    /// Does it, and makes sure nothing here has changed when it wasn't done.
    fn stops(&self, task: &GitTask) -> GitStop {
        let state = || {
            let dir = self.here();
            let files = git(&dir, &["status", "--porcelain", "--branch"]);
            // How far the server is may well be known better.
            let files = files.lines().skip(1).collect::<Vec<_>>().join("\n");
            let at = git(&dir, &["log", "-1", "--format=%H %D"]);
            let branch = std::fs::read_to_string(dir.join(".git/HEAD")).unwrap();
            let at = at.split(' ').next().unwrap().to_owned();
            (files, at, branch, git(&dir, &["branch"]))
        };
        let before = state();
        let stop = self.does(task).unwrap_err();
        assert_eq!(state(), before, "{stop}");
        stop
    }
}

fn switch(name: &str) -> GitTask {
    GitTask::Switch {
        name: name.to_owned(),
        only_on: None,
    }
}

fn create(name: &str) -> GitTask {
    let name = name.to_owned();
    GitTask::Create { name }
}

fn delete(name: &str, unmerged: bool) -> GitTask {
    let name = name.to_owned();
    GitTask::Delete { name, unmerged }
}

const fn done(pulled: usize, pushed: usize) -> GitDone {
    GitDone { pulled, pushed }
}

#[test]
fn branches_are_made_switched_and_deleted() {
    let pair = Pair::new();
    let here = pair.here();
    let on = || git(&here, &["branch", "--show-current"]);
    pair.does(&create("feature/one")).unwrap();
    assert_eq!(on(), "feature/one");
    commit(&here, &[("new.txt", "new"), ("a.txt", "changed\n")]);
    // A change that isn't in the way comes along, as with `git switch`.
    write(&here, "b.txt", "not saved\n");
    pair.does(&switch("main")).unwrap();
    assert_eq!((on().as_str(), read(&here, "new.txt")), ("main", None));
    assert_eq!(read(&here, "a.txt").unwrap(), "one\ntwo\nthree\n");
    assert_eq!(read(&here, "b.txt").unwrap(), "not saved\n");
    assert_eq!(git(&here, &["status", "--porcelain"]), " M b.txt");

    // One that is: nothing happens, and it is named.
    write(&here, "a.txt", "mine\n");
    let stop = pair.stops(&switch("feature/one"));
    assert!(matches!(&stop, GitStop::InTheWay(files) if files == &["a.txt"]));
    git(&here, &["checkout", "-q", "a.txt"]);

    let stop = pair.stops(&delete("feature/one", false));
    assert!(matches!(stop, GitStop::Unmerged(_)), "{stop}");
    pair.does(&delete("feature/one", true)).unwrap();
    assert_eq!(git(&here, &["branch"]), "* main");
    assert!(matches!(
        pair.stops(&delete("main", true)),
        GitStop::UsedElsewhere(_)
    ));
    assert!(matches!(pair.stops(&create("main")), GitStop::Exists(_)));
    assert!(matches!(pair.stops(&create("a..b")), GitStop::BadName(_)));
    assert!(matches!(pair.stops(&create("-x")), GitStop::BadName(_)));
}

#[test]
fn a_branch_that_is_only_on_the_server_is_followed() {
    let pair = Pair::new();
    let (here, other) = (pair.here(), pair.dir("other"));
    git(&other, &["pull", "-q"]);
    git(&other, &["checkout", "-q", "-b", "theirs"]);
    commit(&other, &[("theirs.txt", "x")]);
    git(&other, &["push", "-q", "-u", "origin", "theirs"]);
    pair.does(&GitTask::Check).unwrap();
    pair.does(&GitTask::Switch {
        name: "theirs".to_owned(),
        only_on: Some("origin".to_owned()),
    })
    .unwrap();
    let followed = git(&here, &["rev-parse", "--abbrev-ref", "theirs@{upstream}"]);
    assert_eq!(followed, "origin/theirs");
    assert_eq!(read(&here, "theirs.txt").as_deref(), Some("x"));
    assert_eq!(git(&here, &["status", "--porcelain"]), "");

    // A second working copy is on it: `git` wouldn't go there either.
    git(&here, &["checkout", "-q", "main"]);
    git(&here, &["worktree", "add", "-q", "../second", "theirs"]);
    let stop = pair.stops(&switch("theirs"));
    assert!(matches!(stop, GitStop::UsedElsewhere(_)), "{stop}");
}

#[test]
fn both_sides_come_together() {
    let pair = Pair::new();
    let here = pair.here();
    assert_eq!(pair.does(&GitTask::Pull).unwrap(), done(0, 0));
    // New on the server only: the branch goes there.
    pair.elsewhere(&[("two.txt", "2")]);
    pair.elsewhere(&[("three.txt", "3")]);
    assert_eq!(pair.does(&GitTask::Pull).unwrap(), done(2, 0));
    assert_eq!(read(&here, "three.txt").as_deref(), Some("3"));
    // On both: a merge as `git pull` makes it.
    pair.elsewhere(&[("a.txt", "ONE\ntwo\nthree\n")]);
    commit(&here, &[("a.txt", "one\ntwo\nTHREE\n")]);
    assert!(matches!(pair.stops(&GitTask::Push), GitStop::Behind));
    assert_eq!(pair.does(&GitTask::Sync).unwrap(), done(1, 2));
    assert_eq!(read(&here, "a.txt").unwrap(), "ONE\ntwo\nTHREE\n");
    assert_eq!(git(&here, &["status", "--porcelain"]), "");
    let last = git(&here, &["log", "-1", "--format=%s|%an|%ae"]);
    let merged = "Merge remote-tracking branch 'origin/main'|A Tester|tester@example.com";
    assert_eq!(last, merged);
    assert_eq!(
        git(&here, &["rev-parse", "HEAD"]),
        git(&pair.dir("server.git"), &["rev-parse", "main"])
    );
    git(&here, &["fsck", "--strict"]);
}

#[test]
fn a_new_branch_is_sent_under_its_name_and_followed() {
    let pair = Pair::new();
    let here = pair.here();
    pair.does(&create("mine")).unwrap();
    assert_eq!(pair.does(&GitTask::Sync).unwrap(), done(0, 0));
    let followed = git(&here, &["rev-parse", "--abbrev-ref", "mine@{upstream}"]);
    assert_eq!(followed, "origin/mine");
    commit(&here, &[("mine.txt", "x")]);
    assert_eq!(pair.does(&GitTask::Push).unwrap(), done(0, 1));
    git(
        &pair.dir("server.git"),
        &["cat-file", "-e", "mine:mine.txt"],
    );

    // One that follows a branch of another name goes nowhere by itself.
    git(&here, &["checkout", "-q", "-b", "odd", "origin/main"]);
    commit(&here, &[("odd.txt", "x")]);
    let stop = pair.stops(&GitTask::Push);
    assert!(matches!(&stop, GitStop::OtherName { theirs, .. } if theirs == "main"));
    git(&here, &["config", "push.default", "upstream"]);
    assert_eq!(pair.does(&GitTask::Push).unwrap(), done(0, 1));
}

#[test]
fn what_cannot_be_merged_is_named_and_left() {
    let pair = Pair::new();
    let here = pair.here();
    pair.elsewhere(&[("a.txt", "theirs\n"), ("c.txt", "theirs\n")]);
    commit(&here, &[("a.txt", "mine\n"), ("c.txt", "mine\n")]);
    let stop = pair.stops(&GitTask::Sync);
    assert!(matches!(&stop, GitStop::Conflicts(files) if files == &["a.txt", "c.txt"]));
    assert_eq!(read(&here, "a.txt").as_deref(), Some("mine\n"));

    // In the middle of one that was begun elsewhere.
    Command::new("git")
        .args(["merge", "-q", "origin/main"])
        .current_dir(&here)
        .output()
        .unwrap();
    for task in [switch("main"), create("new"), GitTask::Pull] {
        assert!(matches!(pair.stops(&task), GitStop::Unfinished));
    }
}

#[test]
fn files_not_saved_yet_are_not_written_over() {
    let pair = Pair::new();
    let here = pair.here();
    pair.elsewhere(&[("a.txt", "theirs\n"), ("new.txt", "theirs\n")]);
    write(&here, "a.txt", "not saved\n");
    write(&here, "new.txt", "never added\n");
    let GitStop::InTheWay(mut files) = pair.stops(&GitTask::Pull) else {
        panic!("written over");
    };
    files.sort();
    assert_eq!(files, ["a.txt", "new.txt"]);
    assert_eq!(read(&here, "new.txt").as_deref(), Some("never added\n"));
}

/// Hooks aren't run, so one that would run now stops it; the ones for something else don't.
#[test]
fn a_check_of_the_project_stops_what_it_is_for() {
    let pair = Pair::new();
    let here = pair.here();
    let hook =
        |folder: &str, name: &str, text: &str| write(&here, &format!("{folder}/{name}"), text);
    hook(".git/hooks", "pre-commit", "exit 1");
    hook(".git/hooks", "pre-push", "git lfs pre-push \"$@\"");
    commit_past_hooks(&here, "one.txt");
    assert_eq!(pair.does(&GitTask::Push).unwrap(), done(0, 1));

    hook(".git/hooks", "pre-push", "cargo test");
    commit_past_hooks(&here, "two.txt");
    let named = |stop: &GitStop, name: &str| matches!(stop, GitStop::Hook(hook) if hook == name);
    assert!(named(&pair.stops(&GitTask::Push), "pre-push"));
    assert!(named(&pair.stops(&GitTask::Sync), "pre-push"));
    pair.does(&GitTask::Pull).unwrap();
    // Kept with the project, every name the same file that looks for the real one above.
    git(&here, &["config", "core.hooksPath", "checks/_"]);
    for name in ["applypatch-msg", "pre-push", "post-checkout", "post-merge"] {
        hook("checks/_", name, "run the one above");
    }
    pair.does(&create("new")).unwrap();
    pair.does(&switch("main")).unwrap();
    pair.does(&delete("new", false)).unwrap();
    hook("checks", "post-checkout", "npm install");
    assert!(named(&pair.stops(&create("new")), "post-checkout"));
    assert_eq!(pair.does(&GitTask::Push).unwrap(), done(0, 1));
}

fn commit_past_hooks(dir: &Path, name: &str) {
    write(dir, name, name);
    git(dir, &["add", name]);
    git(dir, &["commit", "-q", "--no-verify", "-m", name]);
}

#[test]
fn files_that_go_through_a_program_stop_only_what_moves_them() {
    let pair = Pair::new();
    let here = pair.here();
    git(&here, &["config", "filter.big.clean", "cat"]);
    git(&here, &["config", "filter.big.smudge", "cat"]);
    commit(
        &here,
        &[(".gitattributes", "*.big filter=big\n"), ("x.big", "1")],
    );
    let filtered = |stop: &GitStop| matches!(stop, GitStop::Filtered(name) if name == "x.big");
    assert!(filtered(&pair.stops(&GitTask::Push)));
    git(&here, &["push", "-q"]);
    // The project has such files; these commits don't touch them.
    pair.does(&create("small")).unwrap();
    commit(&here, &[("small.txt", "x")]);
    assert_eq!(pair.does(&GitTask::Push).unwrap(), done(0, 1));
    pair.does(&switch("main")).unwrap();
    pair.does(&create("large")).unwrap();
    commit(&here, &[("x.big", "2")]);
    assert!(filtered(&pair.stops(&switch("main"))));
}

/// Files that begin to go through a program with what comes are named as the project names them.
#[test]
fn new_files_that_go_through_a_program_are_named() {
    for (list, named) in [
        ("*.txt text\n# *.no filter=x\n*.bin filter=lfs\n", "*.bin"),
        (
            "\"my files/*\" working-tree-encoding=UTF-16\n",
            "my files/*",
        ),
        ("[attr]kept filter=lfs\n*.bin kept\n", ".gitattributes"),
    ] {
        let pair = Pair::new();
        pair.elsewhere(&[(".gitattributes", list)]);
        let GitStop::Filtered(name) = pair.stops(&GitTask::Pull) else {
            panic!("{list} doesn't stop it");
        };
        assert_eq!(name, named);
    }
}

#[test]
fn settings_arke_cannot_keep_to_stop_it() {
    let pair = Pair::new();
    let here = pair.here();
    let set = |key: &str, value: &str| git(&here, &["config", key, value]);
    pair.elsewhere(&[("theirs.txt", "x")]);
    commit(&here, &[("mine.txt", "x")]);
    set("commit.gpgsign", "true");
    assert!(matches!(pair.stops(&GitTask::Sync), GitStop::Signed));
    set("commit.gpgsign", "false");
    for (key, value) in [("pull.rebase", "true"), ("pull.ff", "only")] {
        set(key, value);
        assert!(matches!(pair.stops(&GitTask::Sync), GitStop::OtherWay));
        git(&here, &["config", "--unset", key]);
    }
    set("core.sparseCheckout", "true");
    assert!(matches!(pair.stops(&GitTask::Sync), GitStop::Sparse));
    set("core.sparseCheckout", "false");
    git(&here, &["config", "--unset", "user.name"]);
    assert!(matches!(pair.stops(&GitTask::Sync), GitStop::NoName));
    set("user.name", "A Tester");
    assert_eq!(pair.does(&GitTask::Sync).unwrap(), done(1, 2));

    git(&here, &["checkout", "-q", "--detach"]);
    assert!(matches!(pair.stops(&GitTask::Sync), GitStop::Detached));
    pair.does(&GitTask::Check).unwrap();
    git(&here, &["remote", "remove", "origin"]);
    assert!(matches!(pair.stops(&GitTask::Check), GitStop::NoServer));
}

#[test]
fn it_is_stopped_when_asked() {
    let pair = Pair::new();
    pair.elsewhere(&[("theirs.txt", "x")]);
    let run = Arc::new(GitRun::default());
    run.stop();
    let stop = pair.remotes.git(&pair.here(), &GitTask::Sync, &run);
    assert!(matches!(stop, Err(GitStop::Cancelled)));
    assert_eq!(read(&pair.here(), "theirs.txt"), None);
}

fn login(secret: &str, remember: bool) -> GitLogin {
    GitLogin {
        user: USER.to_owned(),
        secret: secret.to_owned(),
        key_file: None,
        remember,
    }
}

fn sign_in(stop: GitStop) -> GitSignIn {
    match stop {
        GitStop::SignIn(what) => *what,
        other => panic!("{other:?}"),
    }
}

#[test]
fn ssh_goes_through_the_same_server_checks_as_sftp() {
    let pair = Pair::new();
    let here = pair.here();
    let port = serve_sftp(pair.made.path().to_path_buf(), 21);
    let address = format!("ssh://{USER}@127.0.0.1:{port}/server.git");
    git(&here, &["remote", "set-url", "origin", &address]);
    pair.elsewhere(&[("theirs.txt", "x")]);

    // The server is asked about first, before any password.
    let asked = sign_in(pair.stops(&GitTask::Sync));
    let RemoteError::HostKeyUnknown(key) = &asked.why else {
        panic!("{:?}", asked.why);
    };
    pair.remotes.trust(key).unwrap();
    pair.remotes.git_sign_in(&asked.url, login("wrong", true));
    let asked = sign_in(pair.stops(&GitTask::Sync));
    assert!(matches!(asked.why, RemoteError::LoginFailed));
    assert!(pair.saved.0.lock().is_empty());

    pair.remotes.git_sign_in(&asked.url, login(PASSWORD, true));
    assert_eq!(pair.does(&GitTask::Sync).unwrap(), done(1, 0));
    assert_eq!(pair.saved.0.lock().len(), 1);
    commit(&here, &[("mine.txt", "x")]);
    assert_eq!(pair.does(&GitTask::Sync).unwrap(), done(0, 1));
    git(
        &pair.dir("server.git"),
        &["cat-file", "-e", "main:mine.txt"],
    );

    // The server's own words for what it doesn't have.
    let address = format!("ssh://{USER}@127.0.0.1:{port}/none.git");
    git(&here, &["remote", "set-url", "origin", &address]);
    let stop = pair.stops(&GitTask::Check);
    assert!(
        matches!(&stop, GitStop::Refused(why) if why.contains("none.git")),
        "{stop:?}"
    );
}

/// `git http-backend` on 127.0.0.1 for one user, or a redirect to `elsewhere`. What came with each
/// request to sign in is kept.
fn serve_http(root: PathBuf, elsewhere: Option<String>) -> (u16, Arc<Mutex<Vec<Option<String>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            answer(stream.unwrap(), &root, elsewhere.as_deref(), &kept);
        }
    });
    (port, seen)
}

fn answer(
    mut stream: TcpStream,
    root: &Path,
    elsewhere: Option<&str>,
    seen: &Mutex<Vec<Option<String>>>,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        lines.push(line.trim_end().to_owned());
    }
    let Some((asked, headers)) = lines.split_first() else {
        return;
    };
    let header = |name: &str| {
        (headers.iter().filter_map(|line| line.split_once(": ")))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_owned())
    };
    let length = header("Content-Length").map_or(0, |len| len.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let given = header("Authorization");
    seen.lock().push(given.clone());
    let mut parts = asked.split(' ');
    let (method, target) = (parts.next().unwrap(), parts.next().unwrap());
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let close = "Content-Length: 0\r\nConnection: close\r\n\r\n";
    if let Some(elsewhere) = elsewhere {
        let head = format!("HTTP/1.1 302 Found\r\nLocation: {elsewhere}{target}\r\n{close}");
        let _ = stream.write_all(head.as_bytes());
        return;
    }
    let word = base64::prelude::BASE64_STANDARD.encode(format!("{USER}:{PASSWORD}"));
    if given != Some(format!("Basic {word}")) {
        let ask = "WWW-Authenticate: Basic realm=\"test\"\r\n";
        let _ = stream.write_all(format!("HTTP/1.1 401 No\r\n{ask}{close}").as_bytes());
        return;
    }
    let mut backend = Command::new("git")
        .arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("PATH_INFO", path)
        .env("QUERY_STRING", query)
        .env("REQUEST_METHOD", method)
        .env("CONTENT_TYPE", header("Content-Type").unwrap_or_default())
        .env("CONTENT_LENGTH", length.to_string())
        .env("REMOTE_USER", USER)
        .env("REMOTE_ADDR", "127.0.0.1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    backend.stdin.take().unwrap().write_all(&body).unwrap();
    let said = backend.wait_with_output().unwrap().stdout;
    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n");
    let _ = stream.write_all(&said);
}

#[test]
fn https_signs_in_with_what_is_typed_or_saved() {
    let pair = Pair::new();
    let here = pair.here();
    let (port, _) = serve_http(pair.made.path().to_path_buf(), None);
    let address = format!("http://127.0.0.1:{port}/server.git");
    git(&here, &["remote", "set-url", "origin", &address]);
    pair.elsewhere(&[("theirs.txt", "x")]);
    let asked = sign_in(pair.stops(&GitTask::Pull));
    assert!(matches!(asked.why, RemoteError::NeedsLogin));
    pair.remotes.git_sign_in(&asked.url, login("wrong", true));
    let asked = sign_in(pair.stops(&GitTask::Pull));
    assert!(matches!(asked.why, RemoteError::LoginFailed));
    assert!(pair.saved.0.lock().is_empty());
    pair.remotes.git_sign_in(&asked.url, login(PASSWORD, true));
    assert_eq!(pair.does(&GitTask::Pull).unwrap(), done(1, 0));
    let name = format!("Arke:git:http://127.0.0.1:{port}");
    assert_eq!(pair.saved.login(&name).unwrap().1, PASSWORD);

    // One saved by Git for Windows does as well.
    let pair = Pair::new();
    let name = format!("git:http://127.0.0.1:{port}");
    pair.saved.save_login(&name, USER, PASSWORD);
    let (port_of_pair, _) = serve_http(pair.made.path().to_path_buf(), None);
    let address = format!("http://127.0.0.1:{port_of_pair}/server.git");
    git(&pair.here(), &["remote", "set-url", "origin", &address]);
    // For another server, though.
    let asked = sign_in(pair.stops(&GitTask::Check));
    assert!(matches!(asked.why, RemoteError::NeedsLogin));
    let name = format!("git:http://127.0.0.1:{port_of_pair}");
    pair.saved.save_login(&name, USER, PASSWORD);
    pair.does(&GitTask::Check).unwrap();
}

/// A server that sends Arke on to another one doesn't get the sign-in there.
#[test]
fn a_sign_in_never_goes_to_another_server() {
    let pair = Pair::new();
    let (other, seen) = serve_http(pair.made.path().to_path_buf(), None);
    let elsewhere = format!("http://localhost:{other}");
    let (port, _) = serve_http(pair.made.path().to_path_buf(), Some(elsewhere));
    let name = format!("git:http://127.0.0.1:{port}");
    pair.saved.save_login(&name, USER, PASSWORD);
    let address = format!("http://127.0.0.1:{port}/server.git");
    git(&pair.here(), &["remote", "set-url", "origin", &address]);
    let stop = pair.stops(&GitTask::Check);
    assert!(matches!(stop, GitStop::Failed(_)), "{stop:?}");
    assert!(seen.lock().iter().all(Option::is_none));
}
