// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! SFTP over SSH (russh). Connects with a timeout at every step, checks the host key against
//! Arke's known_hosts, and signs in with a key file, a password or a running SSH agent
//! (Windows OpenSSH agent or Pageant).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use arke_core::remote::RemoteUrl;
use arke_core::{Entry, EntryKind};
use parking_lot::Mutex;
use russh::client::{self, Handle};
use russh::kex;
use russh::keys::{
    Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
};
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::StatusCode;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::error::{HostKey, RemoteError, RemoteResult};
use crate::known_hosts::{KnownHosts, Verdict, host_pattern};
use crate::rsa_key::{self, RsaKey};

/// Name resolution and TCP connect.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// SSH handshake and sign-in.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
/// One SFTP request.
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// How to sign in.
#[derive(Clone, Default)]
pub(crate) struct SshAuth {
    /// Password, or the key file's passphrase when `key_file` is set.
    pub(crate) secret: Option<String>,
    /// Private key in OpenSSH or PEM format.
    pub(crate) key_file: Option<PathBuf>,
    /// With neither of these: key files to try before the SSH agent. One that asks for its
    /// passphrase is passed over, and asked for when nothing else is taken.
    pub(crate) keys: Vec<PathBuf>,
    /// The user allowed a server that proves its key with SHA-1 only.
    pub(crate) allow_sha1: bool,
}

// The secret never appears in logs.
impl std::fmt::Debug for SshAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshAuth")
            .field("secret", &self.secret.as_ref().map(|_| "***"))
            .field("key_file", &self.key_file)
            .field("keys", &self.keys)
            .field("allow_sha1", &self.allow_sha1)
            .finish()
    }
}

/// `HostKey` for a server's public key.
pub(crate) fn host_key(pattern: &str, key: &PublicKey) -> HostKey {
    let openssh = key.to_openssh().unwrap_or_default();
    let mut fields = openssh.split_whitespace();
    HostKey {
        host: pattern.to_owned(),
        algorithm: fields.next().unwrap_or_default().to_owned(),
        key: fields.next().unwrap_or_default().to_owned(),
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
    }
}

/// An RSA host key signed with SHA-1, as SSH names it.
const SHA1_RSA: Algorithm = Algorithm::Rsa { hash: None };

/// The key exchanges on the NIST curves, which russh knows but doesn't offer by itself. Some
/// servers have no other curve, such as older ones written in Java (#1169).
const NIST_CURVES: [kex::Name; 3] = [
    kex::ECDH_SHA2_NISTP256,
    kex::ECDH_SHA2_NISTP384,
    kex::ECDH_SHA2_NISTP521,
];

/// The sizes of prime asked for where the server picks it: from what OpenSSH takes at least, no
/// weaker than the fixed prime of 2048 bits russh offers.
fn primes() -> client::GexParams {
    client::GexParams::new(2048, 8192, 8192).unwrap_or_default()
}

/// What to offer the server: as russh has it, with the NIST curves where OpenSSH has them, before
/// the first exchange without a curve, and the SHA-1 signature (its last choice) only where the
/// user allowed that.
fn offered(allow_sha1: bool) -> russh::Preferred {
    let mut offered = russh::Preferred::DEFAULT;
    let exchanges = offered.kex.to_mut();
    let curveless = exchanges
        .iter()
        .position(|name| *name == kex::DH_GEX_SHA256)
        .unwrap_or(0);
    exchanges.splice(curveless..curveless, NIST_CURVES);
    if !allow_sha1 {
        offered.key.to_mut().retain(|key| *key != SHA1_RSA);
    }
    offered
}

/// Why the SSH handshake failed: a server left with nothing but the SHA-1 signature is one the
/// user can allow.
fn handshake_error(err: &russh::Error) -> RemoteError {
    match err {
        russh::Error::NoCommonAlgo {
            kind: russh::AlgorithmKind::Key,
            theirs,
            ..
        } if theirs.iter().any(|name| name == SHA1_RSA.as_str()) => RemoteError::OldHostKey,
        _ => RemoteError::Server(err.to_string()),
    }
}

struct Client {
    known: Arc<KnownHosts>,
    pattern: String,
    /// Why the host key was refused, read after the handshake fails.
    refused: Arc<Mutex<Option<RemoteError>>>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    #[expect(
        clippy::unused_async_trait_impl,
        reason = "The trait method is async; this check needs no awaiting"
    )]
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            *self.refused.lock() = Some(RemoteError::Server(
                "host certificates are not supported".into(),
            ));
            return Ok(false);
        };
        let host = host_key(&self.pattern, key);
        let refusal = match self.known.verdict(&host) {
            Verdict::Trusted => return Ok(true),
            Verdict::Unknown => RemoteError::HostKeyUnknown(host),
            Verdict::Changed => {
                log::warn!("host key of {} changed: {}", host.host, host.fingerprint);
                RemoteError::HostKeyChanged(host)
            }
        };
        *self.refused.lock() = Some(refusal);
        Ok(false)
    }
}

/// An open SFTP session.
pub(crate) struct SftpConn {
    handle: Handle<Client>,
    pub(crate) sftp: SftpSession,
}

impl SftpConn {
    /// Whether the SSH connection is gone (reconnect before the next request).
    pub(crate) fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }
}

async fn timed<T>(limit: Duration, fut: impl Future<Output = RemoteResult<T>>) -> RemoteResult<T> {
    tokio::time::timeout(limit, fut)
        .await
        .unwrap_or(Err(RemoteError::Timeout))
}

/// Connects and signs in.
pub(crate) async fn connect(
    url: &RemoteUrl,
    auth: &SshAuth,
    known: Arc<KnownHosts>,
) -> RemoteResult<SftpConn> {
    let handle = session(url, auth, known).await?;
    timed(HANDSHAKE_TIMEOUT, async {
        let channel = handle.channel_open_session().await.map_err(ssh_error)?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(ssh_error)?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(sftp_error)?;
        sftp.set_timeout(REQUEST_TIMEOUT_SECS);
        Ok(SftpConn { handle, sftp })
    })
    .await
}

/// A program running on the server. The connection lasts as long as this does.
#[cfg(windows)]
pub(crate) struct Exec {
    _handle: Handle<Client>,
    channel: russh::Channel<client::Msg>,
    /// What it wrote and nobody read yet, from `at` on.
    came: Vec<u8>,
    at: usize,
    ended: bool,
    /// The last it had to say beside its answer (`stderr`): why it won't, when it won't.
    pub(crate) said: String,
}

#[cfg(windows)]
impl Exec {
    /// Connects, signs in and runs `command` there.
    pub(crate) async fn start(
        url: &RemoteUrl,
        auth: &SshAuth,
        known: Arc<KnownHosts>,
        command: &str,
    ) -> RemoteResult<Self> {
        let handle = session(url, auth, known).await?;
        let channel = timed(HANDSHAKE_TIMEOUT, async {
            let channel = handle.channel_open_session().await.map_err(ssh_error)?;
            channel.exec(true, command).await.map_err(ssh_error)?;
            Ok(channel)
        })
        .await?;
        Ok(Self {
            _handle: handle,
            channel,
            came: Vec::new(),
            at: 0,
            ended: false,
            said: String::new(),
        })
    }

    /// The next of what it writes; none once it ended.
    pub(crate) async fn read(&mut self, buf: &mut [u8]) -> usize {
        use russh::ChannelMsg;
        while self.at == self.came.len() && !self.ended {
            match self.channel.wait().await {
                Some(ChannelMsg::Data { data }) => {
                    self.came = data.to_vec();
                    self.at = 0;
                }
                Some(ChannelMsg::ExtendedData { data, .. }) => {
                    let said = String::from_utf8_lossy(&data);
                    if !said.trim().is_empty() {
                        said.trim().clone_into(&mut self.said);
                    }
                }
                Some(ChannelMsg::Eof | ChannelMsg::Close | ChannelMsg::Failure) | None => {
                    self.ended = true;
                }
                Some(_) => {}
            }
        }
        let next = &self.came[self.at..];
        let len = next.len().min(buf.len());
        buf[..len].copy_from_slice(&next[..len]);
        self.at += len;
        len
    }

    /// Gives it more to read.
    pub(crate) async fn write(&self, bytes: &[u8]) -> RemoteResult<()> {
        (self.channel.data_bytes(bytes.to_vec()).await).map_err(ssh_error)
    }
}

/// A connection to the server of `url`, signed in.
async fn session(
    url: &RemoteUrl,
    auth: &SshAuth,
    known: Arc<KnownHosts>,
) -> RemoteResult<Handle<Client>> {
    let user = url.user.clone().ok_or(RemoteError::NeedsLogin)?;
    let host = url.host.clone();
    let addrs: Vec<std::net::SocketAddr> = timed(CONNECT_TIMEOUT, async {
        tokio::net::lookup_host((host.as_str(), url.port))
            .await
            .map(Iterator::collect)
            .map_err(|e| {
                log::info!("sftp: {host} not found: {e}");
                RemoteError::NoSuchHost(host.clone())
            })
    })
    .await?;
    let stream = timed(CONNECT_TIMEOUT, async {
        tokio::net::TcpStream::connect(&addrs[..])
            .await
            .map_err(|e| {
                log::info!("sftp: can't connect to {}: {e}", url.host_port());
                RemoteError::Unreachable(url.host_port())
            })
    })
    .await?;
    let _ = stream.set_nodelay(true);
    let refused = Arc::new(Mutex::new(None));
    let handler = Client {
        known,
        pattern: host_pattern(&url.host, url.port),
        refused: Arc::clone(&refused),
    };
    let config = Arc::new(client::Config {
        inactivity_timeout: None,
        keepalive_interval: Some(Duration::from_secs(30)),
        keepalive_max: 3,
        preferred: offered(auth.allow_sha1),
        gex: primes(),
        ..client::Config::default()
    });
    timed(HANDSHAKE_TIMEOUT, async {
        let mut handle = match client::connect_stream(config, stream, handler).await {
            Ok(handle) => handle,
            Err(err) => {
                let refused = refused.lock().take();
                return Err(refused.unwrap_or_else(|| {
                    log::info!("sftp: no handshake with {}: {err}", url.host_port());
                    handshake_error(&err)
                }));
            }
        };
        sign_in(&mut handle, &user, auth).await?;
        Ok(handle)
    })
    .await
}

/// The private key in the file at `path`, which has this `text`, with the passphrase typed for it.
fn read_key(path: &Path, text: &str, passphrase: Option<&str>) -> RemoteResult<PrivateKey> {
    use russh::keys::Error;
    use russh::keys::ssh_key::Error as KeyError;
    russh::keys::load_secret_key(path, passphrase).map_err(|err| {
        let locked = match &err {
            Error::KeyIsEncrypted => true,
            // What the formats say of a key opened with another passphrase than its own.
            Error::Unpad(_) | Error::SshKey(KeyError::Crypto) => passphrase.is_some(),
            // Its reasons have no name to tell them by. A PuTTY key says itself that it is locked.
            Error::SshKey(KeyError::Ppk(_)) => (text.lines())
                .filter_map(|line| line.strip_prefix("Encryption:"))
                .any(|how| how.trim() != "none"),
            // One in 256 other passphrases opens a PEM key to what only looks padded right: it is
            // then no key.
            _ => passphrase.is_some() && text.contains("ENCRYPTED"),
        };
        match passphrase {
            _ if !locked => RemoteError::BadKey(err.to_string()),
            Some(_) => RemoteError::LoginFailed,
            None => RemoteError::NeedsLogin,
        }
    })
}

fn ssh_error(err: russh::Error) -> RemoteError {
    match err {
        russh::Error::Disconnect | russh::Error::HUP | russh::Error::SendError => RemoteError::Lost,
        other => RemoteError::Server(other.to_string()),
    }
}

/// SFTP status -> error.
pub(crate) fn sftp_error(err: SftpError) -> RemoteError {
    match err {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => RemoteError::NotFound,
            StatusCode::PermissionDenied => RemoteError::Denied,
            StatusCode::ConnectionLost | StatusCode::NoConnection => RemoteError::Lost,
            _ if status.error_message.to_ascii_lowercase().contains("exist") => RemoteError::Exists,
            _ if status.error_message.is_empty() => {
                RemoteError::Server(status.status_code.to_string())
            }
            _ => RemoteError::Server(status.error_message),
        },
        SftpError::Timeout => RemoteError::Timeout,
        SftpError::IO(_) => RemoteError::Lost,
        other => RemoteError::Server(other.to_string()),
    }
}

/// Whether the key file at `path` asks for a passphrase.
#[cfg(windows)]
pub(crate) fn is_locked(path: &Path) -> bool {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    RsaKey::from_pem(&text).is_none()
        && matches!(read_key(path, &text, None), Err(RemoteError::NeedsLogin))
}

/// Signs in with the key file at `path`.
async fn key_sign_in(
    handle: &mut Handle<Client>,
    user: &str,
    path: &Path,
    passphrase: Option<&str>,
) -> RemoteResult<()> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    if let Some(rsa) = RsaKey::from_pem(&text) {
        return rsa_sign_in(handle, user, &rsa?).await;
    }
    let key = read_key(path, &text, passphrase)?;
    if let Some(rsa) = RsaKey::from_openssh(&key) {
        return rsa_sign_in(handle, user, &rsa?).await;
    }
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), None);
    let result = handle
        .authenticate_publickey(user, key)
        .await
        .map_err(ssh_error)?;
    if result.success() {
        Ok(())
    } else {
        Err(RemoteError::LoginFailed)
    }
}

async fn sign_in(handle: &mut Handle<Client>, user: &str, auth: &SshAuth) -> RemoteResult<()> {
    if let Some(path) = &auth.key_file {
        return key_sign_in(handle, user, path, auth.secret.as_deref()).await;
    }
    if let Some(password) = &auth.secret {
        let result = handle
            .authenticate_password(user, password)
            .await
            .map_err(ssh_error)?;
        return if result.success() {
            Ok(())
        } else {
            Err(RemoteError::LoginFailed)
        };
    }
    let mut locked = false;
    for path in &auth.keys {
        match key_sign_in(handle, user, path, None).await {
            Ok(()) => return Ok(()),
            Err(RemoteError::NeedsLogin) => locked = true,
            Err(err) if handle.is_closed() => return Err(err),
            Err(err) => log::info!("ssh: a key file wasn't taken: {err}"),
        }
    }
    // No password and no key file: the SSH agent's keys are all there is to try (#1628), and when
    // none worked the failure says which way, so an empty password isn't taken for the problem.
    match agent_sign_in(handle, user).await {
        AgentTry::Signed => Ok(()),
        _ if locked => Err(RemoteError::NeedsLogin),
        AgentTry::NoKey => {
            log::info!("sftp: no password, and no SSH agent key to try");
            Err(RemoteError::NoAgentKey)
        }
        AgentTry::Refused => {
            log::info!("sftp: the server took none of the SSH agent's keys");
            Err(RemoteError::AgentRefused)
        }
    }
}

/// How signing in with an SSH agent went; the later the variant, the further it got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AgentTry {
    /// No agent to ask, it didn't answer, or it holds no key.
    NoKey,
    /// The server took none of its keys.
    Refused,
    /// A key was taken.
    Signed,
}

/// Signs in with an RSA key file, with each hash the server may take.
async fn rsa_sign_in(handle: &mut Handle<Client>, user: &str, key: &RsaKey) -> RemoteResult<()> {
    // SHA-1 (`None`) isn't signed with: a server that takes nothing newer refuses the key.
    for hash in rsa_hashes(handle).await.iter().flatten() {
        let result = handle
            .authenticate_publickey_with(user, key.public().clone(), Some(*hash), &mut &*key)
            .await?;
        if result.success() {
            return Ok(());
        }
    }
    Err(RemoteError::LoginFailed)
}

async fn rsa_hashes(handle: &Handle<Client>) -> &'static [Option<HashAlg>] {
    rsa_key::hashes(handle.best_supported_rsa_hash().await.ok().flatten())
}

/// Most keys tried from an agent (servers drop the connection after a few failures).
const AGENT_MAX_KEYS: usize = 5;

/// Tries the keys of a running SSH agent: Windows' OpenSSH agent, then Pageant.
#[cfg(windows)]
async fn agent_sign_in(handle: &mut Handle<Client>, user: &str) -> AgentTry {
    use russh::keys::agent::client::AgentClient;
    let mut best = AgentTry::NoKey;
    let pipe =
        tokio::net::windows::named_pipe::ClientOptions::new().open(r"\\.\pipe\openssh-ssh-agent");
    if let Ok(pipe) = pipe {
        let mut agent = AgentClient::connect(pipe);
        best = best.max(try_agent(handle, user, &mut agent).await);
        if best == AgentTry::Signed {
            return best;
        }
    }
    if let Ok(mut agent) = AgentClient::connect_pageant().await {
        best = best.max(try_agent(handle, user, &mut agent).await);
    }
    best
}

/// Tries the keys of the SSH agent `SSH_AUTH_SOCK` names (ssh-agent, GNOME Keyring, KeePassXC...).
#[cfg(not(windows))]
async fn agent_sign_in(handle: &mut Handle<Client>, user: &str) -> AgentTry {
    use russh::keys::agent::client::AgentClient;
    let connect = tokio::time::timeout(Duration::from_secs(3), AgentClient::connect_env());
    let Ok(Ok(mut agent)) = connect.await else {
        log::info!("sftp: no SSH agent to connect to (SSH_AUTH_SOCK)");
        return AgentTry::NoKey;
    };
    try_agent(handle, user, &mut agent).await
}

async fn try_agent<S>(
    handle: &mut Handle<Client>,
    user: &str,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
) -> AgentTry
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use russh::keys::agent::AgentIdentity;
    let Ok(Ok(identities)) =
        tokio::time::timeout(Duration::from_secs(3), agent.request_identities()).await
    else {
        log::info!("sftp: the SSH agent did not list its keys");
        return AgentTry::NoKey;
    };
    let keys: Vec<PublicKey> = identities
        .into_iter()
        .filter_map(|identity| match identity {
            AgentIdentity::PublicKey { key, .. } => Some(key),
            AgentIdentity::Certificate { .. } => None,
        })
        .collect();
    if keys.is_empty() {
        log::info!("sftp: the SSH agent holds no key");
        return AgentTry::NoKey;
    }
    // Every key once, then the RSA ones with what else the server may take.
    let hashes = rsa_hashes(handle).await;
    let tries = hashes.iter().enumerate().flat_map(|(ix, &hash)| {
        keys.iter()
            .filter(move |key| ix == 0 || rsa_key::is_rsa(key))
            .map(move |key| (key.clone(), hash))
    });
    for (key, hash) in tries.take(AGENT_MAX_KEYS) {
        if let Ok(result) = handle
            .authenticate_publickey_with(user, key, hash, agent)
            .await
            && result.success()
        {
            return AgentTry::Signed;
        }
    }
    AgentTry::Refused
}

fn entry_of(
    name: &str,
    meta: &russh_sftp::client::fs::Metadata,
    link_is_dir: Option<bool>,
) -> Entry {
    let modified = meta.modified().ok();
    let ft = meta.file_type();
    if ft.is_symlink() {
        Entry::new(
            name,
            EntryKind::Link {
                is_dir: link_is_dir.unwrap_or(false),
            },
            0,
            modified,
            0,
        )
    } else if ft.is_dir() {
        Entry::new(name, EntryKind::Dir, 0, modified, 0)
    } else {
        Entry::new(name, EntryKind::File, meta.len(), modified, 0)
    }
}

impl SftpConn {
    /// Lists a folder. Symlinks are followed once to tell folders from files.
    pub(crate) async fn list(&self, path: &str) -> RemoteResult<Vec<Entry>> {
        let dir = self.sftp.read_dir(path).await.map_err(sftp_error)?;
        let mut out = Vec::new();
        for item in dir {
            let name = item.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let meta = item.metadata();
            let link_is_dir = if meta.file_type().is_symlink() {
                self.sftp
                    .metadata(item.path())
                    .await
                    .ok()
                    .map(|m| m.file_type().is_dir())
            } else {
                None
            };
            out.push(entry_of(&name, &meta, link_is_dir));
        }
        Ok(out)
    }

    /// One item, without following a final symlink.
    pub(crate) async fn stat(&self, path: &str) -> RemoteResult<Entry> {
        let meta = self.sftp.symlink_metadata(path).await.map_err(sftp_error)?;
        let name = path.rsplit('/').next().unwrap_or_default();
        let link_is_dir = if meta.file_type().is_symlink() {
            self.sftp
                .metadata(path)
                .await
                .ok()
                .map(|m| m.file_type().is_dir())
        } else {
            None
        };
        Ok(entry_of(name, &meta, link_is_dir))
    }

    /// The size of the file at `path`, of what it leads to for a link; `None` when the server
    /// doesn't say.
    pub(crate) async fn size(&self, path: &str) -> RemoteResult<Option<u64>> {
        let meta = self.sftp.metadata(path).await.map_err(sftp_error)?;
        Ok(meta.size)
    }

    /// Opens for reading.
    pub(crate) async fn open(&self, path: &str) -> RemoteResult<russh_sftp::client::fs::File> {
        self.sftp.open(path).await.map_err(sftp_error)
    }

    /// Creates (or truncates) for writing.
    pub(crate) async fn create(&self, path: &str) -> RemoteResult<russh_sftp::client::fs::File> {
        self.sftp.create(path).await.map_err(sftp_error)
    }

    /// Dates an item. SFTP's times are whole seconds since 1970 in 32 bits, and the access time
    /// goes with the other; a time outside that is left alone.
    pub(crate) async fn set_modified(&self, path: &str, time: SystemTime) -> RemoteResult<()> {
        let seconds = |time: SystemTime| {
            let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
            u32::try_from(since.as_secs()).ok()
        };
        let Some(mtime) = seconds(time) else {
            return Ok(());
        };
        let times = russh_sftp::client::fs::Metadata {
            atime: seconds(SystemTime::now()),
            mtime: Some(mtime),
            ..russh_sftp::client::fs::Metadata::default()
        };
        self.sftp
            .set_metadata(path, times)
            .await
            .map_err(sftp_error)
    }

    /// Where the item at `path` really is, every link on the way followed.
    pub(crate) async fn real_path(&self, path: &str) -> RemoteResult<String> {
        self.sftp.canonicalize(path).await.map_err(sftp_error)
    }

    /// Gives the file at `to` the permissions of the one at `from`, where the server says them.
    /// Whether both belong to the same user and group, as far as the server says.
    pub(crate) async fn copy_permissions(&self, from: &str, to: &str) -> RemoteResult<bool> {
        /// What `chmod` sets; the rest of the number says what kind of item it is.
        const MODE: u32 = 0o7777;
        let old = self.sftp.metadata(from).await.map_err(sftp_error)?;
        let new = self.sftp.metadata(to).await.map_err(sftp_error)?;
        let mode = |meta: &russh_sftp::client::fs::Metadata| meta.permissions.map(|p| p & MODE);
        if let Some(wanted) = mode(&old).filter(|wanted| mode(&new) != Some(*wanted)) {
            let wanted = russh_sftp::client::fs::Metadata {
                permissions: Some(wanted),
                ..russh_sftp::client::fs::Metadata::empty()
            };
            self.sftp
                .set_metadata(to, wanted)
                .await
                .map_err(sftp_error)?;
        }
        Ok((old.uid, old.gid) == (new.uid, new.gid))
    }

    /// Up to `len` bytes from the start.
    pub(crate) async fn read_head(&self, path: &str, len: u64) -> RemoteResult<Vec<u8>> {
        let file = self.open(path).await?;
        let mut bytes = Vec::new();
        file.take(len).read_to_end(&mut bytes).await.map_err(lost)?;
        Ok(bytes)
    }

    pub(crate) async fn mkdir(&self, path: &str) -> RemoteResult<()> {
        self.sftp.create_dir(path).await.map_err(sftp_error)
    }

    pub(crate) async fn rename(&self, from: &str, to: &str) -> RemoteResult<()> {
        if self.sftp.try_exists(to).await.unwrap_or(false) {
            return Err(RemoteError::Exists);
        }
        self.sftp.rename(from, to).await.map_err(sftp_error)
    }

    pub(crate) async fn remove_file(&self, path: &str) -> RemoteResult<()> {
        self.sftp.remove_file(path).await.map_err(sftp_error)
    }

    pub(crate) async fn remove_dir(&self, path: &str) -> RemoteResult<()> {
        self.sftp.remove_dir(path).await.map_err(sftp_error)
    }
}

/// The connection broke mid-transfer; the reason goes to the log.
fn lost(e: std::io::Error) -> RemoteError {
    log::warn!("sftp: connection lost: {e}");
    RemoteError::Lost
}

/// Writes all of `bytes` to a remote file.
pub(crate) async fn write_chunk(
    file: &mut russh_sftp::client::fs::File,
    bytes: &[u8],
) -> RemoteResult<()> {
    file.write_all(bytes).await.map_err(lost)
}

/// Flushes and closes a remote file being written.
pub(crate) async fn finish(mut file: russh_sftp::client::fs::File) -> RemoteResult<()> {
    file.shutdown().await.map_err(lost)
}

/// Reads the next chunk (empty at the end).
pub(crate) async fn read_chunk(
    file: &mut russh_sftp::client::fs::File,
    buf: &mut [u8],
) -> RemoteResult<usize> {
    file.read(buf).await.map_err(lost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rsa_key::tests::make;

    /// A key with a passphrase asks for it, and says so when it was another one.
    #[test]
    fn a_wrong_passphrase_is_a_wrong_password() {
        let dir = tempfile::tempdir().unwrap();
        let pass = ["-N", "open sesame"];
        let Some(rsa) = make(dir.path(), "rsa", &pass) else {
            return;
        };
        let pem = make(dir.path(), "pem", &[&pass[..], &["-m", "PEM"]].concat()).unwrap();
        let ecdsa = make(dir.path(), "ecdsa", &[&pass[..], &["-t", "ecdsa"]].concat()).unwrap();
        for file in [rsa, pem, ecdsa] {
            let text = std::fs::read_to_string(&file).unwrap();
            let read = |passphrase| read_key(&file, &text, passphrase);
            assert!(matches!(read(None), Err(RemoteError::NeedsLogin)));
            let wrong = read(Some("open says me"));
            assert!(matches!(wrong, Err(RemoteError::LoginFailed)), "{wrong:?}");
            assert!(read(Some("open sesame")).is_ok());
        }
        // Enough of them that some open the older kind to something that isn't a key.
        let pem = dir.path().join("pem");
        let text = std::fs::read_to_string(&pem).unwrap();
        for n in 0..2000 {
            let wrong = read_key(&pem, &text, Some(&n.to_string()));
            assert!(matches!(wrong, Err(RemoteError::LoginFailed)), "{wrong:?}");
        }

        let read = |text: &str, passphrase| {
            let file = dir.path().join("other");
            std::fs::write(&file, text).unwrap();
            read_key(&file, text, passphrase)
        };
        let putty = "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: aes256-cbc\nComment: x\n";
        assert!(matches!(read(putty, None), Err(RemoteError::NeedsLogin)));
        let wrong = read(putty, Some("x"));
        assert!(matches!(wrong, Err(RemoteError::LoginFailed)));
        // What isn't a key stays one that can't be used, whatever is typed.
        let none = read("not a key", Some("x"));
        assert!(matches!(none, Err(RemoteError::BadKey(_))));
    }
}
