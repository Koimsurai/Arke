// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Moves to, from and between servers: an original goes only once its copy is whole. Against a
//! real SFTP server on 127.0.0.1 whose files end early for a while, as if nothing was wrong.

use std::sync::atomic::{AtomicU64, Ordering};

use super::archive_out::{PLAIN, World};
use super::*;
use crate::shell::{Landing, OpProgress, Placed, Seen, SettledOp};
use arke_core::path::JoinName as _;
use arke_core::remote::RemoteUrl;
use arke_remote::testing::{PASSWORD, USER, serve_sftp_ending};
use arke_remote::{RemoteError, Remotes};

const TEXT: &str = "0123456789";

/// A server on a folder of its own.
struct Server {
    root: PathBuf,
    url: RemoteUrl,
    ends_at: Arc<AtomicU64>,
}

impl Server {
    /// One signed in to, whose folder in `world` is `name`.
    fn new(world: &World, name: &str) -> Self {
        let root = world.folder(name);
        let ends_at = Arc::new(AtomicU64::new(u64::MAX));
        let port = serve_sftp_ending(root.clone(), Arc::clone(&ends_at));
        let url = format!("sftp://{USER}@127.0.0.1:{port}/");
        let url = RemoteUrl::from_path(Path::new(&url)).unwrap();
        let remotes: &Remotes = &world.remotes;
        match remotes.list(&url) {
            Err(RemoteError::HostKeyUnknown(key)) => remotes.trust(&key).unwrap(),
            other => panic!("expected an unknown host key, got {other:?}"),
        }
        remotes.sign_in(&url, Some(PASSWORD.into()), false).unwrap();
        Self { root, url, ends_at }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.url.join(name).to_path()
    }

    /// Its files end after `bytes` from now on.
    fn ends_after(&self, bytes: u64) {
        self.ends_at.store(bytes, Ordering::SeqCst);
    }
}

/// Moves `sources` into the folder `dest` through what the app gives its operations to.
fn move_all(world: &World, sources: &[PathBuf], dest: &Path) -> Result<OpOutcome, ShellError> {
    let op = FileOp::Move {
        sources: sources.to_vec(),
        dest: dest.to_path_buf(),
    };
    world.system().file_op_undoable(&op, None).0
}

fn stopped_short(result: &Result<OpOutcome, ShellError>) {
    assert!(
        matches!(result, Err(ShellError::Remote(RemoteError::Incomplete))),
        "{result:?}"
    );
}

fn done(result: &Result<OpOutcome, ShellError>) {
    assert!(matches!(result, Ok(OpOutcome::Done)), "{result:?}");
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn count(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

/// The file on the server stays, and so does the one here it was to take the place of.
#[test]
fn a_file_moved_off_a_server_replaces_one_here_only_once_it_is_whole() {
    let world = World::new();
    let server = Server::new(&world, "server");
    std::fs::write(server.root.join("a.txt"), TEXT).unwrap();
    let here = world.folder("here");
    let target = here.join("a.txt");
    std::fs::write(&target, "mine").unwrap();
    let meta = std::fs::metadata(&target).unwrap();
    let agreed = SettledOp {
        items: vec![Placed {
            source: server.at("a.txt"),
            folder: here.clone(),
            landing: Landing::Replaces,
        }],
        replaced: vec![Seen {
            path: target.clone(),
            size: meta.len(),
            modified: meta.modified().ok(),
        }],
        ..SettledOp::plain(FileOp::Move {
            sources: vec![server.at("a.txt")],
            dest: here.clone(),
        })
    };
    let run = || {
        let progress = Arc::new(OpProgress::default());
        world.system().file_op_settled(&agreed, None, &progress).0
    };
    server.ends_after(4);
    stopped_short(&run());
    assert_eq!(read(target.clone()), "mine");
    assert_eq!(count(&here), 1, "nothing is left beside it");
    assert_eq!(read(server.root.join("a.txt")), TEXT);
    server.ends_after(u64::MAX);
    done(&run());
    assert_eq!(read(target), TEXT);
    assert_eq!(count(&server.root), 0);
}

/// One file of it that comes short keeps the whole folder on the server.
#[test]
fn a_folder_moved_off_a_server_goes_only_once_all_of_it_is_here() {
    let world = World::new();
    let server = Server::new(&world, "server");
    let album = server.root.join("album");
    std::fs::create_dir(&album).unwrap();
    std::fs::write(album.join("a.txt"), "a").unwrap();
    std::fs::write(album.join("b.txt"), TEXT).unwrap();
    std::fs::write(album.join("empty"), "").unwrap();
    server.ends_after(4);
    let sources = [server.at("album")];
    stopped_short(&move_all(&world, &sources, &world.folder("here")));
    assert_eq!(count(&album), 3);
    server.ends_after(u64::MAX);
    let whole = world.folder("whole");
    done(&move_all(&world, &sources, &whole));
    assert_eq!(count(&whole.join("album")), 3);
    assert!(!album.exists());
}

/// The original goes to the Recycle Bin only once the server has all of it.
#[test]
fn a_file_moved_to_a_server_goes_only_once_it_is_there() {
    let world = World::new();
    let server = Server::new(&world, "server");
    let source = world.path("a.txt");
    std::fs::write(&source, TEXT).unwrap();
    let sources = [source.clone()];
    server.ends_after(4);
    stopped_short(&move_all(&world, &sources, &server.url.to_path()));
    assert_eq!(world.shell.ops(), [], "the original stays");
    assert_eq!(count(&server.root), 0, "the short copy is gone");
    server.ends_after(u64::MAX);
    done(&move_all(&world, &sources, &server.url.to_path()));
    assert_eq!(read(server.root.join("a.txt")), TEXT);
    let recycled = FileOp::Delete {
        paths: vec![source],
        recycle: true,
    };
    assert_eq!(world.shell.ops(), [recycled]);
}

/// Either of the two may be the one that ends early.
#[test]
fn a_file_moved_between_servers_goes_only_once_the_other_has_it() {
    let world = World::new();
    let (from, to) = (Server::new(&world, "from"), Server::new(&world, "to"));
    std::fs::write(from.root.join("a.txt"), TEXT).unwrap();
    let sources = [from.at("a.txt")];
    for short in [&from, &to] {
        short.ends_after(4);
        stopped_short(&move_all(&world, &sources, &to.url.to_path()));
        short.ends_after(u64::MAX);
        assert_eq!(read(from.root.join("a.txt")), TEXT);
        assert_eq!(count(&to.root), 0);
    }
    done(&move_all(&world, &sources, &to.url.to_path()));
    assert_eq!(read(to.root.join("a.txt")), TEXT);
    assert_eq!(count(&from.root), 0);
}

/// Into a zip and out of one, by way of the staging folder.
#[test]
fn what_moves_between_a_server_and_a_zip_goes_only_once_it_is_whole() {
    let world = World::new();
    let server = Server::new(&world, "server");
    std::fs::write(server.root.join("new.txt"), TEXT).unwrap();
    let zip = world.root(PLAIN[0]);
    let held = |name: &str| {
        let place = arke_core::archive_path::ArchivePath::from_path(&zip.join_name(name)).unwrap();
        arke_core::archive_fs::ArchiveFs::stat(&*world.archives(), &place).is_ok()
    };
    server.ends_after(4);
    stopped_short(&move_all(&world, &[server.at("new.txt")], &zip));
    assert!(!held("new.txt"));
    assert_eq!(read(server.root.join("new.txt")), TEXT);
    let note = zip.join_name("note.txt");
    stopped_short(&move_all(
        &world,
        std::slice::from_ref(&note),
        &server.url.to_path(),
    ));
    assert!(held("note.txt"));
    assert_eq!(count(&server.root), 1);
    server.ends_after(u64::MAX);
    done(&move_all(&world, &[server.at("new.txt")], &zip));
    assert!(held("new.txt"));
    done(&move_all(&world, &[note], &server.url.to_path()));
    assert!(!held("note.txt"));
    assert_eq!(read(server.root.join("note.txt")), "hello");
    assert_eq!(count(&server.root), 1);
}
