// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Git over Arke's own SSH (`sftp.rs`): libgit2 is given the input and output of the server's
//! `git-upload-pack` or `git-receive-pack`. Servers, users and keys are looked up where OpenSSH
//! has them (`~/.ssh`), so what works for `git` needs no setting up here.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use arke_core::path::JoinName as _;
use arke_core::remote::{RemoteUrl, Scheme};
use git2::transport::{Service, SmartSubtransport, SmartSubtransportStream, Transport};
use git2::{Error, ErrorClass, ErrorCode};

use super::super::Remotes;
use super::{GitRun, GitSignIn, GitStop, server};
use crate::error::RemoteError;
use crate::sftp::{Exec, SshAuth, is_locked};

/// What is being done on this thread: libgit2 calls back on the thread that called it, with
/// nothing of the caller's.
pub(super) struct Talk {
    pub(super) remotes: Arc<Remotes>,
    pub(super) run: Arc<GitRun>,
    /// Why a connection failed: libgit2's errors have room for a text only.
    pub(super) stop: Option<GitStop>,
}

thread_local! {
    pub(super) static TALK: RefCell<Option<Talk>> = const { RefCell::new(None) };
}

/// Keeps why it failed, unless something is known already.
pub(super) fn because(stop: GitStop) {
    TALK.with_borrow_mut(|talk| {
        if let Some(talk) = talk {
            talk.stop.get_or_insert(stop);
        }
    });
}

/// Makes libgit2 use this for `ssh://` and `user@host:path`. Once per process.
pub(super) fn register() -> bool {
    static DONE: OnceLock<bool> = OnceLock::new();
    *DONE.get_or_init(|| {
        // SAFETY: `get_or_init` runs this once, and every use of libgit2 in Arke comes after it.
        let done = unsafe {
            git2::transport::register("ssh", |remote| Transport::smart(remote, false, Ssh))
        };
        done.inspect_err(|err| log::error!("git: no SSH: {err}"))
            .is_ok()
    })
}

struct Ssh;

/// The program on the server.
struct Piped {
    exec: Exec,
    remotes: Arc<Remotes>,
    run: Arc<GitRun>,
    /// It has answered something.
    answered: bool,
}

impl Piped {
    /// Waits for it, unless the user stops it first.
    fn wait<T>(&mut self, what: impl AsyncFnOnce(&mut Exec) -> io::Result<T>) -> io::Result<T> {
        let (exec, run) = (&mut self.exec, &self.run);
        let done = self.remotes.block_on(async {
            tokio::select! {
                done = what(exec) => Ok(done),
                () = async {
                    while !run.is_stopped() {
                        run.told.notified().await;
                    }
                } => Err(RemoteError::Cancelled),
            }
        });
        match done {
            Ok(done) => done,
            Err(err) => Err(io::Error::other(err.to_string())),
        }
    }
}

impl Read for Piped {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = self.wait(async |exec| Ok(exec.read(buf).await))?;
        if len > 0 {
            self.answered = true;
        } else if !self.answered && !self.exec.said.is_empty() {
            // It said why (no such repository, not allowed) and left.
            because(GitStop::Refused(self.exec.said.clone()));
        }
        Ok(len)
    }
}

impl Write for Piped {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.wait(async |exec| exec.write(buf).await.map_err(io::Error::other))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl SmartSubtransport for Ssh {
    fn action(
        &self,
        url: &str,
        service: Service,
    ) -> Result<Box<dyn SmartSubtransportStream>, Error> {
        let program = match service {
            Service::UploadPackLs | Service::UploadPack => "git-upload-pack",
            Service::ReceivePackLs | Service::ReceivePack => "git-receive-pack",
        };
        let failed = |stop: GitStop| {
            let err = Error::new(ErrorCode::Auth, ErrorClass::Ssh, stop.to_string());
            because(stop);
            err
        };
        let (remotes, run) = TALK
            .with_borrow(|talk| {
                (talk.as_ref()).map(|talk| (Arc::clone(&talk.remotes), Arc::clone(&talk.run)))
            })
            .ok_or_else(|| Error::from_str("nothing is being done"))?;
        let folder = std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(".ssh"));
        let Some(place) = Place::of(url, folder.as_deref()) else {
            return Err(failed(GitStop::Failed(url.to_owned())));
        };
        let exec = connect(&remotes, &place, program, folder.as_deref()).map_err(failed)?;
        Ok(Box::new(Piped {
            exec,
            remotes,
            run,
            answered: false,
        }))
    }

    fn close(&self) -> Result<(), Error> {
        Ok(())
    }
}

fn connect(
    remotes: &Arc<Remotes>,
    place: &Place,
    program: &str,
    folder: Option<&Path>,
) -> Result<Exec, GitStop> {
    let command = format!("{program} '{}'", place.path.replace('\'', r"'\''"));
    let known = Arc::new(match folder {
        Some(folder) => remotes.known.beside(folder.join("known_hosts")),
        None => remotes.known.beside(PathBuf::new()),
    });
    let (auth, typed) = auth(remotes, place);
    log::info!("git: connecting to {}", place.url.host_port());
    let exec = remotes.block_on(Exec::start(&place.url, &auth, known, &command));
    match exec {
        Ok(exec) => {
            if let Some(login) = typed.filter(|login| login.remember) {
                remotes.secrets.save(&place.url, &login.secret);
            }
            Ok(exec)
        }
        Err(why) => {
            log::info!("git: {} didn't let us in", place.url.host_port());
            let asks = matches!(
                why,
                RemoteError::NeedsLogin
                    | RemoteError::LoginFailed
                    | RemoteError::NoAgentKey
                    | RemoteError::AgentRefused
                    | RemoteError::BadKey(_)
                    | RemoteError::HostKeyUnknown(_)
                    | RemoteError::HostKeyChanged(_)
                    | RemoteError::OldHostKey
            );
            if !asks {
                return Err(GitStop::Failed(why.to_string()));
            }
            // What was typed is asked for again only when it was wrong, not while the server
            // itself is still to be trusted.
            if matches!(why, RemoteError::LoginFailed | RemoteError::BadKey(_)) {
                remotes.git.0.lock().remove(&server(&place.url));
            }
            Err(GitStop::SignIn(Box::new(GitSignIn {
                key_file: auth.key_file.or_else(|| place.locked_key()),
                url: place.url.clone(),
                why,
            })))
        }
    }
}

/// How to sign in: as typed for it, else as saved, else with the user's own keys.
fn auth(remotes: &Remotes, place: &Place) -> (SshAuth, Option<super::GitLogin>) {
    let typed = (remotes.git.0.lock())
        .get(&server(&place.url))
        .filter(|login| Some(&login.user) == place.url.user.as_ref())
        .cloned();
    let mut auth = remotes.auth(&place.url);
    if let Some(login) = &typed {
        // Without one: only which key to use was said.
        auth.secret = (!login.secret.is_empty()).then(|| login.secret.clone());
        auth.key_file.clone_from(&login.key_file);
    }
    if auth.key_file.is_none() {
        if auth.secret.is_some() {
            // Saved for the key that asks for one, if there is such a key.
            auth.key_file = place.locked_key();
        } else {
            auth.keys.clone_from(&place.keys);
        }
    }
    (auth, typed)
}

/// Where a repository is on a server, and the keys to show there.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) url: RemoteUrl,
    /// The repository's path as the server is asked for it.
    pub(super) path: String,
    pub(super) keys: Vec<PathBuf>,
}

impl Place {
    /// Of `ssh://user@host:port/path` or `user@host:path`, with what OpenSSH's settings in
    /// `folder` have for that host.
    pub(super) fn of(address: &str, folder: Option<&Path>) -> Option<Self> {
        let (login, path, port) = if let Some(rest) = address.strip_prefix("ssh://") {
            let (login, path) = rest.split_once('/')?;
            let (host, port) = split_port(login)?;
            (host, format!("/{path}"), port)
        } else {
            let at = address
                .find("]:")
                .map_or_else(|| address.find(':'), |at| Some(at + 1))?;
            (&address[..at], address[at + 1..].to_owned(), None)
        };
        let (user, host) = match login.rsplit_once('@') {
            Some((user, host)) => (Some(user.to_owned()), host),
            None => (None, login),
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if host.is_empty() || host.starts_with('-') || path.is_empty() {
            return None;
        }
        let text = folder.and_then(|folder| std::fs::read_to_string(folder.join("config")).ok());
        let set = Settings::of(text.as_deref().unwrap_or_default(), host);
        let url = RemoteUrl {
            scheme: Scheme::Sftp,
            user: user.or(set.user).or_else(|| std::env::var("USERNAME").ok()),
            host: set.host.unwrap_or_else(|| host.to_owned()),
            port: port.or(set.port).unwrap_or(Scheme::Sftp.default_port()),
            path: "/".to_owned(),
        };
        // `/C:/repo` and `/~/repo` are written so in an address only.
        let bare = path.trim_start_matches('/');
        let inner = bare.starts_with('~') || bare.as_bytes().get(1) == Some(&b':');
        let path = if inner { bare.to_owned() } else { path };
        let mut keys: Vec<PathBuf> = Vec::new();
        if let Some(folder) = folder {
            let home = folder.parent().unwrap_or(folder);
            keys.extend(set.keys.iter().map(|key| {
                let below_home = key.strip_prefix("~/").or_else(|| key.strip_prefix("%d/"));
                below_home.map_or_else(|| PathBuf::from(key), |rest| home.join_name(rest))
            }));
            if keys.is_empty() {
                keys.extend(
                    ["id_ed25519", "id_ecdsa", "id_rsa"].map(|name| folder.join_name(name)),
                );
            }
            keys.retain(|key| key.is_file());
        }
        Some(Self { url, path, keys })
    }

    /// The first key that asks for a passphrase.
    fn locked_key(&self) -> Option<PathBuf> {
        self.keys.iter().find(|key| is_locked(key)).cloned()
    }
}

/// `user@host:port`, with or without a port; `None` when that is no number.
fn split_port(login: &str) -> Option<(&str, Option<u16>)> {
    // The colons of an address in brackets are its own.
    let after = login.rfind(']').unwrap_or(0);
    match login[after..].find(':') {
        Some(at) => Some((
            &login[..after + at],
            Some(login[after + at + 1..].parse().ok()?),
        )),
        None => Some((login, None)),
    }
}

/// What `~/.ssh/config` has for a host. The first value of each counts, as OpenSSH takes them;
/// what stands under `Match` is passed over, as its conditions aren't looked at.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    host: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    keys: Vec<String>,
}

impl Settings {
    fn of(text: &str, host: &str) -> Self {
        let mut set = Self::default();
        let mut meant = true;
        for line in text.lines().map(str::trim) {
            let Some(at) = line.find([' ', '\t', '=']) else {
                continue;
            };
            let value = line[at..].trim_start_matches([' ', '\t', '=']).trim();
            let plain = || value.trim_matches('"').to_owned();
            match line[..at].to_ascii_lowercase().as_str() {
                "host" => meant = is_meant(value, host),
                "match" => meant = false,
                _ if !meant => {}
                "hostname" => {
                    set.host.get_or_insert_with(|| plain().replace("%h", host));
                }
                "user" => {
                    set.user.get_or_insert_with(plain);
                }
                "port" => set.port = set.port.or_else(|| plain().parse().ok()),
                "identityfile" => set.keys.push(plain().replace('\\', "/")),
                _ => {}
            }
        }
        set
    }
}

/// Whether a `Host` line is for this one: any of its patterns fits, and none with `!`.
fn is_meant(patterns: &str, host: &str) -> bool {
    let mut meant = false;
    for pattern in patterns.split_whitespace() {
        let pattern = pattern.trim_matches('"');
        if let Some(not) = pattern.strip_prefix('!') {
            if fits(not.as_bytes(), host.as_bytes()) {
                return false;
            }
        } else {
            meant |= fits(pattern.as_bytes(), host.as_bytes());
        }
    }
    meant
}

/// `*` stands for any text and `?` for one character.
fn fits(pattern: &[u8], text: &[u8]) -> bool {
    match (pattern, text) {
        ([], []) => true,
        ([b'*', rest @ ..], _) => (0..=text.len()).any(|skip| fits(rest, &text[skip..])),
        ([b'?', rest @ ..], [_, more @ ..]) => fits(rest, more),
        ([one, rest @ ..], [other, more @ ..]) => {
            one.eq_ignore_ascii_case(other) && fits(rest, more)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_as_git_reads_them() {
        let place = |address| Place::of(address, None).unwrap();
        let named = |address| {
            let place = place(address);
            (place.url.origin(), place.path)
        };
        let is = |origin: &str, path: &str| (origin.to_owned(), path.to_owned());
        assert_eq!(
            named("git@github.com:me/it.git"),
            is("sftp://git@github.com", "me/it.git")
        );
        assert_eq!(
            named("ssh://me@nas.local:2222/srv/it.git"),
            is("sftp://me@nas.local:2222", "/srv/it.git")
        );
        assert_eq!(
            named("ssh://me@pc/C:/repos/it"),
            is("sftp://me@pc", "C:/repos/it")
        );
        assert_eq!(named("ssh://me@pc/~/it"), is("sftp://me@pc", "~/it"));
        assert_eq!(
            named("ssh://me@[::1]:2222/it"),
            is("sftp://me@[::1]:2222", "/it")
        );
        assert_eq!(named("me@[::1]:it"), is("sftp://me@[::1]", "it"));
        for none in ["ssh://me@pc", "me@pc", "ssh://me@pc:x/it", "-oProxy=x:it"] {
            assert_eq!(Place::of(none, None), None, "{none}");
        }
    }

    #[test]
    fn openssh_settings_name_the_server_and_the_key() {
        let made = tempfile::tempdir().unwrap();
        let folder = made.path().join(".ssh");
        std::fs::create_dir(&folder).unwrap();
        for key in ["work", "id_rsa", "id_ed25519"] {
            std::fs::write(folder.join(key), "x").unwrap();
        }
        let text = "\
# comment
Host work !other
  HostName git.example.com
  User=me
  Port 2222
  IdentityFile ~/.ssh/work
Host *.example.org
  IdentityFile \"~/.ssh/gone\"
Match user x
  HostName nowhere
Host *
  User everyone
  Port 1
";
        std::fs::write(folder.join("config"), text).unwrap();
        let place = |address| Place::of(address, Some(&folder)).unwrap();
        let work = place("work:it");
        assert_eq!(work.url.origin(), "sftp://me@git.example.com:2222");
        assert_eq!(work.keys, [folder.join("work")]);
        // What the address says counts first.
        assert_eq!(place("you@work:it").url.user.as_deref(), Some("you"));
        let other = place("git@github.com:it");
        assert_eq!(other.url.origin(), "sftp://git@github.com:1");
        assert_eq!(
            other.keys,
            [folder.join("id_ed25519"), folder.join("id_rsa")]
        );
        assert!(place("git@x.example.org:it").keys.is_empty());
        assert!(is_meant("a? *.b", "ab") && is_meant("a? *.b", "x.B"));
        assert!(!is_meant("a?", "a") && !is_meant("* !ab", "ab"));
    }
}
