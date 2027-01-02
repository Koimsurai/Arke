// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Branches and how far they are from the server's, next to what `git` itself says.

use super::super::{Distance, GitBranch, GitHead, GitPlace, git_branches, git_distance, git_place};
use super::*;

fn place(dir: &Path) -> GitPlace {
    git_place(&RealFs, dir).unwrap().unwrap()
}

fn distance(dir: &Path) -> Option<Distance> {
    git_distance(&RealFs, &place(dir), &|| false)
}

/// What `git` says of the branch `dir` is on and the one it follows.
fn as_git_says(dir: &Path) -> Distance {
    let counts = git(
        dir,
        &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
    );
    let mut counts = counts.split_whitespace().map(|n| n.parse().unwrap());
    Distance {
        ahead: counts.next().unwrap(),
        behind: counts.next().unwrap(),
    }
}

/// A commit made `day` days after the first of 2024, with a file of its own.
fn commit(dir: &Path, name: &str, day: u32) {
    write(dir, name, name);
    git(dir, &["add", name]);
    let date = format!("{} +0800", 1_704_067_200 + u64::from(day) * 86_400);
    let output = Command::new("git")
        .args(["-c", "user.name=A Tester", "-c", "commit.gpgsign=false"])
        .args(["-c", "user.email=tester@example.com"])
        .args(["commit", "-q", "-m", name])
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("no-such-file"))
        .current_dir(dir)
        .status();
    assert!(output.unwrap().success());
}

/// A copy of `from`, as `git clone` makes it.
fn copy_of(from: &Path) -> tempfile::TempDir {
    let made = tempfile::tempdir().unwrap();
    git(made.path(), &["clone", "-q", from.to_str().unwrap(), "."]);
    made
}

#[test]
fn the_distance_to_the_server_is_what_git_says() {
    let server = repository(&[]);
    let here = copy_of(server.path());
    let (server, here) = (server.path(), here.path());
    assert_eq!(distance(here), Some(Distance::default()));

    for day in 1..=5 {
        commit(server, &format!("there{day}.txt"), day);
    }
    // Made on a PC whose clock is years behind.
    commit(here, "here1.txt", 0);
    commit(here, "here2.txt", 900);
    assert_eq!(
        distance(here),
        Some(Distance {
            ahead: 2,
            behind: 0
        }),
        "the server wasn't asked"
    );
    assert_eq!(place(here).asked, None);
    git(here, &["fetch", "-q"]);
    let apart = Distance {
        ahead: 2,
        behind: 5,
    };
    assert_eq!(as_git_says(here), apart);
    assert_eq!(distance(here), Some(apart));
    assert!(place(here).asked.is_some());

    // Merged once, and gone on from there on both sides.
    git(here, &["merge", "-q", "-m", "merge", "origin/main"]);
    commit(server, "there6.txt", 2);
    commit(here, "here3.txt", 3);
    git(here, &["fetch", "-q"]);
    assert_eq!(distance(here), Some(as_git_says(here)));
    // The same from a pack.
    git(here, &["gc", "-q"]);
    let packed = distance(here);
    assert_eq!(packed, Some(as_git_says(here)));
    assert!(packed.is_some_and(|apart| apart.ahead == 4 && apart.behind == 1));

    // Nobody waits any more.
    assert_eq!(git_distance(&RealFs, &place(here), &|| true), None);
}

/// Many branches merged into one another, with dates that make no sense.
#[test]
fn a_tangled_history_is_counted_as_git_does() {
    let server = repository(&[]);
    let server = server.path();
    for (nth, days) in [[3, 9], [8, 1], [2, 7]].into_iter().enumerate() {
        git(server, &["switch", "-q", "-c", &format!("side{nth}")]);
        for day in days {
            commit(server, &format!("side{nth}-{day}.txt"), day);
        }
        git(server, &["switch", "-q", "main"]);
        commit(server, &format!("main{nth}.txt"), 5);
        let merge = ["merge", "-q", "--no-ff", "-m", "merge"];
        git(server, &[&merge[..], &[&format!("side{nth}")]].concat());
    }
    let here = copy_of(server);
    let here = here.path();
    for back in ["HEAD~1", "HEAD^2~1", "HEAD~2", "HEAD~3"] {
        git(here, &["reset", "-q", "--hard", "origin/main"]);
        git(here, &["reset", "-q", "--hard", back]);
        commit(here, "mine.txt", 4);
        assert_eq!(distance(here), Some(as_git_says(here)), "{back}");
    }
}

/// Only the last commits were copied from the server.
#[test]
fn a_cut_off_history_ends_where_it_was_cut() {
    let server = repository(&[]);
    let server = server.path();
    for day in 1..=4 {
        commit(server, &format!("there{day}.txt"), day);
    }
    let made = tempfile::tempdir().unwrap();
    let here = made.path();
    let from = format!("file://{}", server.to_str().unwrap().replace('\\', "/"));
    git(here, &["clone", "-q", "--depth", "2", &from, "."]);
    commit(here, "mine.txt", 5);
    commit(server, "there5.txt", 6);
    git(here, &["fetch", "-q"]);
    assert_eq!(distance(here), Some(as_git_says(here)));
}

#[test]
fn what_is_shown_is_told_by_name() {
    let server = repository(&[]);
    let dir = server.path();
    let shown = place(&dir.join("src"));
    assert_eq!(shown.root, dir);
    assert_eq!(shown.head, GitHead::Branch("main".into()));
    assert!(shown.ends.is_none() && !shown.has_server);

    let here = copy_of(dir);
    let here = here.path();
    assert!(place(here).has_server && place(here).ends.is_some());
    // A name that has to be quoted in the settings, following one of another name.
    git(
        here,
        &["switch", "-q", "-c", "fix/#7", "--track", "origin/main"],
    );
    commit(here, "mine.txt", 1);
    assert_eq!(place(here).head, GitHead::Branch("fix/#7".into()));
    assert_eq!(distance(here), Some(as_git_says(here)));
    // One that follows a branch here.
    git(here, &["switch", "-q", "-c", "more", "--track", "main"]);
    assert_eq!(distance(here), Some(as_git_says(here)));
    // On no branch.
    git(here, &["switch", "-q", "--detach"]);
    let id = git(here, &["rev-parse", "HEAD"]);
    assert_eq!(place(here).head, GitHead::Commit(id[..7].into()));
    assert_eq!(place(here).ends, None);
    // In none at all.
    assert_eq!(git_place(&RealFs, dir.parent().unwrap()), Ok(None));
}

/// A further working copy has a branch of its own, and the server's branches of the first one.
#[test]
fn a_linked_working_copy_follows_its_own_branch() {
    let server = repository(&[]);
    let here = copy_of(server.path());
    let more = tempfile::tempdir().unwrap();
    let linked = more.path().join("linked");
    let to = linked.to_str().unwrap();
    git(
        here.path(),
        &[
            "worktree",
            "add",
            "-q",
            "--track",
            "-b",
            "w",
            to,
            "origin/main",
        ],
    );
    commit(&linked, "mine.txt", 1);
    assert_eq!(place(&linked).head, GitHead::Branch("w".into()));
    assert_eq!(distance(&linked), Some(as_git_says(&linked)));
    let names = |dir: &Path| {
        let branches = git_branches(&RealFs, dir).unwrap().into_iter();
        branches.map(|b| (b.name, b.current)).collect::<Vec<_>>()
    };
    let of_linked = [("w".to_owned(), true), ("main".to_owned(), false)];
    assert_eq!(names(&linked), of_linked);
    assert_eq!(names(here.path())[0], ("main".to_owned(), true));
}

#[test]
fn branches_are_listed_the_current_one_first_and_the_latest_before_the_others() {
    let server = repository(&[]);
    let dir = server.path();
    for (name, day) in [
        ("old", 1),
        ("feature/new", 9),
        ("there-only", 5),
        ("both", 2),
    ] {
        git(dir, &["switch", "-q", "-c", name, "main"]);
        commit(dir, &format!("{day}.txt"), day);
    }
    git(dir, &["switch", "-q", "main"]);
    let here = copy_of(dir);
    let here = here.path();
    for name in ["old", "feature/new"] {
        git(
            here,
            &["branch", "-q", "--track", name, &format!("origin/{name}")],
        );
    }
    // It follows one of another name, which isn't listed again.
    git(here, &["branch", "-q", "--track", "mine", "origin/both"]);
    let listed = || {
        let branches = git_branches(&RealFs, here).unwrap();
        let told = branches.iter().map(|branch: &GitBranch| {
            let day = branch.committed.unwrap();
            let day = day.duration_since(UNIX_EPOCH).unwrap().as_secs();
            let day = day.saturating_sub(1_704_067_200) / 86_400;
            (branch.name.clone(), day, branch.only_on.clone())
        });
        assert!(branches[0].current && !branches[1..].iter().any(|b| b.current));
        // The first commit of all was made when the test ran.
        told.skip(1).collect::<Vec<_>>()
    };
    let told = [
        ("feature/new".to_owned(), 9, None),
        ("mine".to_owned(), 2, None),
        ("old".to_owned(), 1, None),
        ("there-only".to_owned(), 5, Some("origin".to_owned())),
    ];
    assert_eq!(listed(), told);
    git(here, &["pack-refs", "--all"]);
    assert_eq!(listed(), told, "all in one file");
}

#[test]
fn a_branch_without_a_commit_is_listed_too() {
    let made = tempfile::tempdir().unwrap();
    git(made.path(), &["init", "-q", "-b", "first"]);
    let branches = git_branches(&RealFs, made.path()).unwrap();
    let want = GitBranch {
        name: "first".to_owned(),
        current: true,
        committed: None,
        only_on: None,
    };
    assert_eq!(branches, [want]);
}

/// A folder that is only called `.git` makes none of what it is in (#3187); the project above it
/// still counts.
#[test]
fn a_folder_only_called_git_is_no_repository() {
    let made = tempfile::tempdir().unwrap();
    let dir = made.path();
    write(dir, ".git/hooks/note.txt", "x");
    write(dir, "a.txt", "a");
    assert_eq!(git_place(&RealFs, dir), Ok(None));
    assert!(all_marks(dir).is_empty());
    assert_eq!(mark_of(dir), None);

    let project = repository(&[]);
    let inside = project.path().join("docs");
    write(&inside, ".git/hooks/note.txt", "x");
    assert_eq!(place(&inside).root, project.path());
    assert_eq!(unchanged(&inside), ["a.md"]);
}

/// The names of branches lead to no server, and nothing kept in a cloud is fetched for them.
#[test]
fn branches_are_read_without_fetching_anything() {
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    let fs = made_up(&["a.txt"]);
    let records = top().join(".git");
    assert_eq!(
        git_place(&*fs, &top()).unwrap().unwrap().head,
        GitHead::Branch("main".into())
    );
    #[cfg(windows)]
    {
        fs.set_content(records.join("HEAD"), b"ref: //server/share/x\n".to_vec());
        assert_eq!(git_place(&*fs, &top()).unwrap().unwrap().ends, None);
        let asked = fs.read_paths().into_iter().chain(fs.statted());
        assert!(
            !asked
                .into_iter()
                .any(|path| path.starts_with(r"\\server\share"))
        );
    }

    let fs = FakeFs::new();
    let head = Entry::new("HEAD", EntryKind::File, 1, None, RECALL_ON_DATA_ACCESS);
    fs.insert_dir(&records, vec![head]);
    fs.set_content(records.join("HEAD"), b"ref: refs/heads/main\n".to_vec());
    assert_eq!(git_place(&*fs, &top()), Err(Unread));
    let read = fs.read_paths();
    assert!(!read.iter().any(|path| path.ends_with("HEAD")), "{read:?}");
}
