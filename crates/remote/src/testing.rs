// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A small SFTP server for tests (russh's own server side) serving a folder on 127.0.0.1, so
//! remote locations can be checked end to end without installing anything.

// The server traits' methods are async; most handlers here do plain file I/O.
#![expect(
    clippy::unwrap_used,
    clippy::unused_async_trait_impl,
    reason = "test support: a failure should stop the test; server trait methods are async but do plain file I/O"
)]

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use arke_core::remote::RemoteUrl;
use russh::client::GexParams;
use russh::kex::dh::groups::{DH_GROUP1, DH_GROUP14, DH_GROUP16, DhGroup};
use russh::keys::PrivateKey;
use russh::server::{Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode, Version,
};

/// The only account.
pub const USER: &str = "arke";
/// Its password.
pub const PASSWORD: &str = "correct horse";

struct Ssh {
    root: PathBuf,
    channels: HashMap<ChannelId, Channel<Msg>>,
    /// The only prime it has for a group exchange; russh's own choice when there is none.
    group: Option<DhGroup>,
    limits: Limits,
}

/// What the server doesn't do as asked.
#[derive(Clone)]
struct Limits {
    /// Files read and written end after this many bytes, as if nothing was wrong.
    ends_at: Arc<AtomicU64>,
    /// Files there can be written, but none can be added, renamed or deleted: the folders belong
    /// to someone else.
    closed: bool,
}

impl russh::server::Handler for Ssh {
    type Error = russh::Error;

    async fn lookup_dh_gex_group(
        &mut self,
        asked: &GexParams,
    ) -> Result<Option<DhGroup>, Self::Error> {
        let fits = |group: &&DhGroup| {
            (asked.min_group_size()..=asked.max_group_size()).contains(&group.bit_size())
        };
        Ok(Some(self.group.clone().unwrap_or_else(|| {
            [&DH_GROUP14, &DH_GROUP16]
                .into_iter()
                .find(fits)
                .unwrap_or(&DH_GROUP14)
                .clone()
        })))
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match self.channels.remove(&id) {
            Some(channel) if name == "sftp" => {
                session.channel_success(id)?;
                let sftp = Sftp {
                    root: self.root.clone(),
                    handles: HashMap::new(),
                    next: 0,
                    limits: self.limits.clone(),
                };
                russh_sftp::server::run(channel.into_stream(), sftp).await;
            }
            _ => session.channel_failure(id)?,
        }
        Ok(())
    }

    /// `git-upload-pack 'path'` and `git-receive-pack 'path'`, done by the `git` of this PC on a
    /// repository in the served folder. Nothing else is run.
    async fn exec_request(
        &mut self,
        id: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(command).into_owned();
        let asked = (command.strip_prefix("git-")).and_then(|rest| rest.split_once(" '"));
        let (Some((what, path)), Some(mut channel)) = (asked, self.channels.remove(&id)) else {
            return session.channel_failure(id);
        };
        assert!(matches!(what, "upload-pack" | "receive-pack"), "{what}");
        let path = self.root.join(path.trim_matches(['/', '\'']));
        session.channel_success(id)?;
        let mut program = std::process::Command::new("git")
            .arg(what)
            .arg(path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = program.stdin.take();
        tokio::spawn(async move {
            while let Some(message) = channel.wait().await {
                match message {
                    russh::ChannelMsg::Data { data } => {
                        let written = input.as_mut().map(|input| input.write_all(&data));
                        // It has ended.
                        if !matches!(written, Some(Ok(()))) {
                            break;
                        }
                    }
                    russh::ChannelMsg::Eof => input = None,
                    _ => {}
                }
            }
        });
        let answers = session.handle();
        let rt = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            let (mut out, mut said) = (program.stdout.take().unwrap(), Vec::new());
            let mut part = vec![0; 32 * 1024];
            while let Ok(len @ 1..) = out.read(&mut part) {
                let _ = rt.block_on(answers.data(id, part[..len].to_vec()));
            }
            let _ = program.stderr.take().unwrap().read_to_end(&mut said);
            let _ = program.wait();
            if !said.is_empty() {
                let _ = rt.block_on(answers.extended_data(id, 1, said));
            }
            let _ = rt.block_on(answers.eof(id));
            let _ = rt.block_on(answers.close(id));
        });
        Ok(())
    }
}

enum Open {
    File(std::fs::File),
    Dir(Option<Vec<File>>),
}

struct Sftp {
    root: PathBuf,
    handles: HashMap<String, Open>,
    next: u32,
    limits: Limits,
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn code(err: &std::io::Error) -> StatusCode {
    match err.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

impl Sftp {
    fn local(&self, path: &str) -> PathBuf {
        let mut out = self.root.clone();
        for part in path.split('/').filter(|p| !p.is_empty() && *p != ".") {
            out.push(part);
        }
        out
    }

    /// How many of `len` bytes at `offset` are before the place where files end.
    fn before_end(&self, offset: u64, len: usize) -> usize {
        let left = (self.limits.ends_at.load(Ordering::SeqCst)).saturating_sub(offset);
        usize::try_from(left).map_or(len, |left| left.min(len))
    }

    /// Refuses what changes which files there are ([`Limits::closed`]).
    const fn changes_names(&self) -> Result<(), StatusCode> {
        if self.limits.closed {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(())
    }

    fn handle(&mut self, open: Open) -> String {
        self.next += 1;
        let h = self.next.to_string();
        self.handles.insert(h.clone(), open);
        h
    }
}

fn attrs(path: &Path) -> Result<FileAttributes, StatusCode> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| code(&e))?;
    Ok(FileAttributes::from(&meta))
}

impl russh_sftp::server::Handler for Sftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.local(&filename);
        if flags.contains(OpenFlags::CREATE) && !path.exists() {
            self.changes_names()?;
        }
        let file = std::fs::File::options()
            .read(flags.contains(OpenFlags::READ))
            .write(flags.contains(OpenFlags::WRITE))
            .create(flags.contains(OpenFlags::CREATE))
            .truncate(flags.contains(OpenFlags::TRUNCATE))
            .open(path)
            .map_err(|e| code(&e))?;
        Ok(Handle {
            id,
            handle: self.handle(Open::File(file)),
        })
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<Status, Self::Error> {
        self.handles.remove(&handle);
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let len = self.before_end(offset, len as usize);
        let Some(Open::File(file)) = self.handles.get_mut(&handle) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset)).map_err(|e| code(&e))?;
        let mut data = vec![0; len];
        let n = file.read(&mut data).map_err(|e| code(&e))?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(n);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        mut data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        data.truncate(self.before_end(offset, data.len()));
        let Some(Open::File(file)) = self.handles.get_mut(&handle) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset)).map_err(|e| code(&e))?;
        file.write_all(&data).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        if attrs.mtime.is_some() {
            let time = attrs.modified().map_err(|e| code(&e))?;
            arke_core::fs::set_modified(&self.local(&path), time).map_err(|e| code(&e))?;
        }
        Ok(ok(id))
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        Ok(Attrs {
            id,
            attrs: attrs(&self.local(&path))?,
        })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.lstat(id, path).await
    }

    async fn fstat(&mut self, id: u32, handle: String) -> Result<Attrs, Self::Error> {
        let Some(Open::File(file)) = self.handles.get(&handle) else {
            return Err(StatusCode::Failure);
        };
        let meta = file.metadata().map_err(|e| code(&e))?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&meta),
        })
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let dir = self.local(&path);
        let mut files = Vec::new();
        for item in std::fs::read_dir(&dir).map_err(|e| code(&e))? {
            let item = item.map_err(|e| code(&e))?;
            files.push(File::new(
                item.file_name().to_string_lossy(),
                attrs(&item.path())?,
            ));
        }
        Ok(Handle {
            id,
            handle: self.handle(Open::Dir(Some(files))),
        })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, Self::Error> {
        match self.handles.get_mut(&handle) {
            Some(Open::Dir(files)) => match files.take() {
                Some(files) if !files.is_empty() => Ok(Name { id, files }),
                _ => Err(StatusCode::Eof),
            },
            _ => Err(StatusCode::Failure),
        }
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        self.changes_names()?;
        std::fs::remove_file(self.local(&filename)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _: FileAttributes,
    ) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.local(&path)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.local(&path)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let url = RemoteUrl::from_path(Path::new(&format!("sftp://h/{path}"))).unwrap();
        Ok(Name {
            id,
            files: vec![File::dummy(url.path)],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        self.changes_names()?;
        std::fs::rename(self.local(&oldpath), self.local(&newpath)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }
}

/// Serves `root` over SFTP on 127.0.0.1 from its own runtime thread; returns the port. The
/// host key comes from `seed`.
pub fn serve_sftp(root: PathBuf, seed: u8) -> u16 {
    let key = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[seed; 32]);
    serve_with(
        root,
        key.into(),
        russh::Preferred::DEFAULT,
        None,
        no_limits(),
    )
}

/// [`serve_sftp`] whose files, read and written, end after `ends_at` bytes, as if nothing was
/// wrong; their sizes are given as they are. The number may be changed at any time.
pub fn serve_sftp_ending(root: PathBuf, ends_at: Arc<AtomicU64>) -> u16 {
    let key = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[11; 32]);
    let offered = russh::Preferred::DEFAULT;
    let limits = Limits {
        ends_at,
        closed: false,
    };
    serve_with(root, key.into(), offered, None, limits)
}

/// [`serve_sftp`] that lets the files there be written, and no other be put beside them.
pub fn serve_sftp_closed(root: PathBuf) -> u16 {
    let key = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[12; 32]);
    let limits = Limits {
        closed: true,
        ..no_limits()
    };
    let offered = russh::Preferred::DEFAULT;
    serve_with(root, key.into(), offered, None, limits)
}

/// Files are whole, and it does all it is asked to.
fn no_limits() -> Limits {
    Limits {
        ends_at: Arc::new(AtomicU64::new(u64::MAX)),
        closed: false,
    }
}

/// [`serve_sftp`] with the key exchanges `kex` alone, in its order. In a "group exchange", where
/// the server picks the prime, it has just the one of 1024 bits (`small`) or 2048, whatever is
/// asked for.
pub fn serve_sftp_kex(root: PathBuf, kex: &'static [russh::kex::Name], small: bool) -> u16 {
    let key = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[8; 32]);
    let offered = russh::Preferred {
        kex: kex.into(),
        ..russh::Preferred::DEFAULT
    };
    let group = if small { DH_GROUP1 } else { DH_GROUP14 };
    serve_with(root, key.into(), offered, Some(group), no_limits())
}

/// [`serve_sftp`] with an RSA host key alone, made for the test; with `sha1`, one it signs with in
/// SHA-1 only, as old servers do.
pub fn serve_sftp_rsa(root: PathBuf, sha1: bool) -> u16 {
    let rsa = |hash| russh::keys::Algorithm::Rsa { hash };
    let key = PrivateKey::random(&mut russh::keys::key::safe_rng(), rsa(None)).unwrap();
    let mut offered = russh::Preferred::DEFAULT;
    if sha1 {
        offered.key = vec![rsa(None)].into();
    }
    serve_with(root, key, offered, None, no_limits())
}

fn serve_with(
    root: PathBuf,
    key: PrivateKey,
    preferred: russh::Preferred,
    group: Option<DhGroup>,
    limits: Limits,
) -> u16 {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            let config = Arc::new(russh::server::Config {
                keys: vec![key],
                preferred,
                auth_rejection_time: std::time::Duration::from_millis(10),
                auth_rejection_time_initial: Some(std::time::Duration::ZERO),
                ..Default::default()
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap().port()).unwrap();
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let handler = Ssh {
                    root: root.clone(),
                    channels: HashMap::new(),
                    group: group.clone(),
                    limits: limits.clone(),
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, stream, handler).await {
                        let _ = session.await;
                    }
                });
            }
        });
    });
    rx.recv().unwrap()
}
