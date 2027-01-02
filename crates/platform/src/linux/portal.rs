// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Arke showing the desktop portal's file dialogs: the `org.freedesktop.impl.portal.FileChooser`
//! interface on the session bus, which xdg-desktop-portal calls for the programs that ask it for
//! files, once it is told to (`portal_handler.rs`).
//!
//! Each call is an [`Ask`], answered by a future. A call that ends before its answer (the program
//! took it back or is gone, or the portal itself is) drops the future.

use std::collections::HashMap;
use std::ffi::OsString;
use std::future::{Future, poll_fn};
use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;
use std::pin::{Pin, pin};
use std::task::Poll;

use zbus::blocking::Connection;
use zbus::export::futures_core::Stream;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::names::BusName;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use request::Request;

/// The bus name Arke answers the portal on.
pub const NAME: &str = "org.freedesktop.impl.portal.desktop.arke";

/// The portal itself, which programs call.
pub const FRONTEND: &str = "org.freedesktop.portal.Desktop";

/// Where the object is, as every backend's.
const OBJECT: &str = "/org/freedesktop/portal/desktop";

/// The answers a portal knows.
const CHOSEN: u32 = 0;
const CANCELLED: u32 = 1;
const ENDED: u32 = 2;

/// A type of files: its name, and each pattern of names (0) or MIME type (1) in it.
pub type Filter = (String, Vec<(u32, String)>);

/// What a program asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Files, or folders, that are there.
    Open {
        /// Several of them.
        multiple: bool,
        /// Folders.
        directory: bool,
    },
    /// Where to save a file, with the name it is to have at first.
    Save {
        /// The name.
        name: OsString,
    },
    /// The folder to save files of these names in.
    SaveFiles {
        /// The names.
        names: Vec<OsString>,
    },
}

/// One more thing to choose in the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The program's name for it.
    pub id: String,
    /// What is shown.
    pub label: String,
    /// The options, each with its id and what is shown; none for a check box.
    pub options: Vec<(String, String)>,
    /// The option chosen at first, or `"true"` or `"false"`.
    pub value: String,
}

/// A call of a program for a file dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// What for.
    pub kind: Kind,
    /// The program; empty when the portal can't tell.
    pub app_id: String,
    /// Its window, as `x11:...` or `wayland:...`; empty when it has none.
    pub parent: String,
    /// The dialog's title; may be empty.
    pub title: String,
    /// The text of the button that answers.
    pub accept: Option<String>,
    /// Where to start.
    pub folder: Option<PathBuf>,
    /// The types of files to choose from.
    pub filters: Vec<Filter>,
    /// The one of `filters` to start with.
    pub filter: usize,
    /// More to choose.
    pub choices: Vec<Choice>,
}

/// How an [`Ask`] ended.
pub enum Answer {
    /// The user chose.
    Chosen {
        /// The files or folders.
        paths: Vec<PathBuf>,
        /// The one of [`Ask::filters`] in use.
        filter: Option<usize>,
        /// The value of each of [`Ask::choices`], by its id.
        choices: Vec<(String, String)>,
        /// Dropped once the portal has the answer.
        until_sent: Box<dyn Send>,
    },
    /// The user didn't.
    Cancelled,
    /// No dialog could be shown, or it ended without the user.
    Ended,
}

/// An answer to come. Dropped, nobody wants it any more.
pub type Answering = Pin<Box<dyn Future<Output = Answer> + Send>>;

type Options = HashMap<String, OwnedValue>;
type Results = HashMap<&'static str, Value<'static>>;

/// A [`Choice`] as it is sent: id, label, options, value.
type WireChoice = (String, String, Vec<(String, String)>, String);

/// The value of an option, unless it is missing or of another type.
fn option<T: TryFrom<OwnedValue>>(options: &mut Options, key: &str) -> Option<T> {
    options
        .remove(key)
        .and_then(|value| T::try_from(value).ok())
}

/// Bytes of a name or path, which end with a NUL.
fn os(mut bytes: Vec<u8>) -> Option<OsString> {
    if let Some(end) = bytes.iter().position(|&b| b == 0) {
        bytes.truncate(end);
    }
    (!bytes.is_empty()).then(|| OsString::from_vec(bytes))
}

/// A label without the underscore before its access key; two are one that is meant.
fn without_access_key(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c == '_' {
            out.extend(chars.next());
        } else {
            out.push(c);
        }
    }
    out
}

/// Reads what every call has in common, and `kind` from what is left.
fn read_ask(
    app_id: String,
    parent: String,
    title: String,
    mut options: Options,
    kind: impl FnOnce(&mut Options) -> Kind,
) -> Ask {
    let path = |options: &mut Options, key| option::<Vec<u8>>(options, key).and_then(os);
    let mut folder = path(&mut options, "current_folder").map(PathBuf::from);
    let mut kind = kind(&mut options);
    // The file being saved again says both, where it is and its name.
    if let Kind::Save { name } = &mut kind
        && let Some(file) = path(&mut options, "current_file").map(PathBuf::from)
        && let (Some(dir), Some(own)) = (file.parent(), file.file_name())
    {
        folder = Some(dir.to_path_buf());
        own.clone_into(name);
    }
    let mut filters: Vec<Filter> = option(&mut options, "filters").unwrap_or_default();
    let filter = option::<Filter>(&mut options, "current_filter").map_or(0, |current| {
        let found = filters.iter().position(|filter| *filter == current);
        // One that isn't among them, or alone.
        found.unwrap_or_else(|| {
            filters.push(current);
            filters.len() - 1
        })
    });
    let choices: Vec<WireChoice> = option(&mut options, "choices").unwrap_or_default();
    Ask {
        kind,
        app_id,
        parent,
        title,
        accept: option::<String>(&mut options, "accept_label").map(|l| without_access_key(&l)),
        folder,
        filters,
        filter,
        choices: (choices.into_iter())
            .map(|(id, label, options, value)| Choice {
                id,
                label,
                options,
                value,
            })
            .collect(),
    }
}

/// The reply to `ask` answered with `paths`.
fn results(
    ask: &Ask,
    paths: &[PathBuf],
    filter: Option<usize>,
    choices: Vec<(String, String)>,
) -> Results {
    let uris: Vec<String> = (paths.iter())
        .map(|path| super::file_manager::file_uri(path))
        .collect();
    let mut out = Results::from([("uris", Value::from(uris))]);
    if let Some(filter) = filter.and_then(|at| ask.filters.get(at)) {
        out.insert("current_filter", Value::from(filter.clone()));
    }
    if !choices.is_empty() {
        out.insert("choices", Value::from(choices));
    }
    if matches!(ask.kind, Kind::Open { .. }) {
        // A sandboxed program may write to it, as with the other desktops' dialogs.
        out.insert("writable", Value::from(true));
    }
    out
}

/// The object on the bus.
struct FileChooser {
    show: Box<dyn Fn(&Ask) -> Answering + Send + Sync>,
}

/// The object of one dialog.
mod request {
    use zbus::object_server::SignalEmitter;

    /// One dialog, for the portal to close.
    pub(super) struct Request {
        pub(super) close: flume::Sender<()>,
    }

    #[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
    impl Request {
        /// Takes the dialog away.
        fn close(&self) {
            let _ = self.close.try_send(());
        }

        /// Says the object is there, so that a portal needn't try until it is (version 2).
        #[zbus(signal)]
        pub(super) async fn created(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(property(emits_changed_signal = "const"), name = "version")]
        #[expect(clippy::unused_self, reason = "a property of the object")]
        fn version(&self) -> u32 {
            2
        }
    }
}

impl FileChooser {
    /// Shows the dialog and waits for its end, whichever comes first: an answer, the portal
    /// closing it, or the portal gone.
    async fn answer(
        &self,
        bus: &zbus::Connection,
        header: &zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        ask: Ask,
    ) -> (u32, Results) {
        let (close, closed) = flume::bounded(1);
        if let Err(err) = bus.object_server().at(&handle, Request { close }).await {
            log::warn!("file dialogs: no request object: {err}");
        } else if let Ok(emitter) = SignalEmitter::new(bus, &handle)
            && let Err(err) = Request::created(&emitter).await
        {
            log::debug!("file dialogs: {err}");
        }
        let answer = {
            let mut answering = (self.show)(&ask);
            let mut closed = pin!(closed.recv_async());
            let mut gone = pin!(vanished(bus, header));
            poll_fn(|cx| {
                if let Poll::Ready(answer) = answering.as_mut().poll(cx) {
                    return Poll::Ready(answer);
                }
                if closed.as_mut().poll(cx).is_ready() || gone.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Answer::Ended);
                }
                Poll::Pending
            })
            .await
        };
        if let Err(err) = bus.object_server().remove::<Request, _>(&handle).await {
            log::debug!("file dialogs: the request object stays: {err}");
        }
        match answer {
            Answer::Chosen {
                paths,
                filter,
                choices,
                until_sent,
            } => {
                let results = results(&ask, &paths, filter, choices);
                let_go_when_sent(bus, until_sent);
                (CHOSEN, results)
            }
            Answer::Cancelled => (CANCELLED, Results::new()),
            Answer::Ended => (ENDED, Results::new()),
        }
    }
}

/// Drops `kept` once the reply about to be returned has left: what is asked of the bus after it
/// is answered after it.
fn let_go_when_sent(bus: &zbus::Connection, kept: Box<dyn Send>) {
    let bus = bus.clone();
    let asking = bus.clone();
    bus.executor()
        .spawn(
            async move {
                if let Ok(dbus) = zbus::fdo::DBusProxy::new(&asking).await {
                    // Twice: the first may overtake the reply.
                    for _ in 0..2 {
                        let _ = dbus.get_id().await;
                    }
                }
                drop(kept);
            },
            "file dialog answered",
        )
        .detach();
}

/// Ends when the one who called is no longer on the bus.
async fn vanished(bus: &zbus::Connection, header: &zbus::message::Header<'_>) {
    let changes = async {
        let caller = header.sender()?.to_string();
        let dbus = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        let only = [(0, caller.as_str()), (2, "")];
        (dbus.receive_name_owner_changed_with_args(&only).await).ok()
    };
    let Some(changes) = changes.await else {
        // Can't be told: the answer or `Close` ends it.
        return std::future::pending().await;
    };
    let mut changes = pin!(changes);
    poll_fn(|cx| changes.as_mut().poll_next(cx)).await;
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    async fn open_file(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        let ask = read_ask(app_id, parent_window, title, options, |options| {
            Kind::Open {
                multiple: option(options, "multiple").unwrap_or(false),
                directory: option(options, "directory").unwrap_or(false),
            }
        });
        self.answer(bus, &header, handle, ask).await
    }

    async fn save_file(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        let ask = read_ask(app_id, parent_window, title, options, |options| {
            Kind::Save {
                name: (option::<String>(options, "current_name").unwrap_or_default()).into(),
            }
        });
        self.answer(bus, &header, handle, ask).await
    }

    async fn save_files(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        title: String,
        options: Options,
    ) -> (u32, Results) {
        let ask = read_ask(app_id, parent_window, title, options, |options| {
            let names: Vec<Vec<u8>> = option(options, "files").unwrap_or_default();
            Kind::SaveFiles {
                names: names.into_iter().filter_map(os).collect(),
            }
        });
        self.answer(bus, &header, handle, ask).await
    }
}

/// Arke's file dialogs on a session bus connection of its own; the portal finds them once the
/// connection owns [`NAME`] ([`Self::own`]).
pub struct Service {
    bus: Connection,
}

impl Service {
    /// Serves the object; `show` starts a dialog, on the bus's thread. The name isn't taken yet.
    /// Connects to the bus: not for the UI thread.
    pub fn start(show: impl Fn(&Ask) -> Answering + Send + Sync + 'static) -> zbus::Result<Self> {
        let bus = Connection::session()?;
        let chooser = FileChooser {
            show: Box::new(show),
        };
        bus.object_server().at(OBJECT, chooser)?;
        Ok(Self { bus })
    }

    /// Takes the name; whether Arke has it.
    pub fn own(&self) -> zbus::Result<bool> {
        let flags = RequestNameFlags::DoNotQueue.into();
        let reply = self.bus.request_name_with_flags(NAME, flags)?;
        log::info!("file dialogs: asked for the name: {reply}");
        Ok(matches!(
            reply,
            RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner
        ))
    }

    /// Gives the name up; `false` when it didn't have it.
    pub fn release(&self) -> zbus::Result<bool> {
        self.bus.release_name(NAME)
    }
}

/// Whether some Arke answers the portal now. Asks the session bus.
pub fn is_served() -> zbus::Result<bool> {
    let bus = Connection::session()?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
    Ok(dbus.name_has_owner(BusName::try_from(NAME)?)?)
}

/// Has the portal read its configuration again, by starting it anew: it reads it at its start only.
/// What programs have going through it ends, a screen being shared too. Asks the session bus: not
/// for the UI thread.
pub fn restart() -> zbus::Result<()> {
    let bus = Connection::session()?;
    let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
    // One that is starting has read its configuration, but has no name yet: this waits for it.
    match dbus.start_service_by_name(FRONTEND.try_into()?, 0) {
        Ok(_) => {}
        Err(zbus::fdo::Error::ServiceUnknown(_)) => return Ok(()),
        Err(err) => return Err(err.into()),
    }
    let pid = dbus.get_connection_unix_process_id(BusName::try_from(FRONTEND)?)?;
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return Ok(());
    };
    let mut gone = dbus.receive_name_owner_changed_with_args(&[(0, FRONTEND), (2, "")])?;
    // SAFETY: only sends a signal, to the process the bus named, of this user.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    gone.next();
    // At once, for the programs that only look whether it is there.
    dbus.start_service_by_name(FRONTEND.try_into()?, 0)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(entries: Vec<(&str, Value<'static>)>) -> Options {
        (entries.into_iter())
            .map(|(key, value)| (key.to_owned(), value.try_to_owned().unwrap()))
            .collect()
    }

    fn ask(entries: Vec<(&str, Value<'static>)>, kind: Kind) -> Ask {
        let (app, parent, title) = ("a.b".to_owned(), "x11:1f".to_owned(), "T".to_owned());
        read_ask(app, parent, title, options(entries), |_| kind)
    }

    const OPEN: Kind = Kind::Open {
        multiple: false,
        directory: false,
    };

    fn filter(name: &str, glob: &str) -> Filter {
        (name.to_owned(), vec![(0, glob.to_owned())])
    }

    #[test]
    fn a_call_is_read_whole() {
        let options_ = vec![("utf8".to_owned(), "UTF-8".to_owned())];
        let choice = (
            "enc".to_owned(),
            "Encoding".to_owned(),
            options_,
            "utf8".to_owned(),
        );
        let ask = ask(
            vec![
                ("accept_label", "_Open__it".into()),
                ("current_folder", b"/tmp/\xff\0".to_vec().into()),
                (
                    "filters",
                    vec![filter("A", "*.a"), filter("B", "*.b")].into(),
                ),
                ("current_filter", filter("B", "*.b").into()),
                ("choices", vec![choice].into()),
                ("modal", true.into()),
            ],
            OPEN,
        );
        assert_eq!(ask.accept.as_deref(), Some("Open_it"));
        assert_eq!(ask.folder, os(b"/tmp/\xff".to_vec()).map(PathBuf::from));
        assert_eq!((ask.filters.len(), ask.filter), (2, 1));
        assert_eq!(ask.choices[0].options, [("utf8".into(), "UTF-8".into())]);
        assert_eq!(ask.choices[0].value, "utf8");
    }

    #[test]
    fn a_current_filter_alone_is_the_one() {
        let ask = ask(vec![("current_filter", filter("B", "*.b").into())], OPEN);
        assert_eq!((ask.filters, ask.filter), (vec![filter("B", "*.b")], 0));
    }

    #[test]
    fn a_file_saved_again_says_its_folder_and_name() {
        let ask = ask(
            vec![
                ("current_folder", b"/elsewhere\0".to_vec().into()),
                ("current_file", b"/w/notes.txt\0".to_vec().into()),
            ],
            Kind::Save { name: "x".into() },
        );
        assert_eq!(ask.folder.as_deref(), Some(std::path::Path::new("/w")));
        let name = "notes.txt".into();
        assert_eq!(ask.kind, Kind::Save { name });
    }

    #[test]
    fn an_option_of_the_wrong_type_is_as_if_it_was_missing() {
        let ask = ask(
            vec![("filters", 5u32.into()), ("choices", "x".into())],
            OPEN,
        );
        assert!(ask.filters.is_empty() && ask.choices.is_empty());
    }

    #[test]
    fn a_reply_has_uris_and_what_was_asked() {
        let ask = ask(vec![("filters", vec![filter("A", "*.a")].into())], OPEN);
        let paths = [
            PathBuf::from("/a b/ü"),
            os(b"/\xff".to_vec()).unwrap().into(),
        ];
        let out = results(&ask, &paths, Some(0), vec![("c".into(), "true".into())]);
        let uris = vec!["file:///a%20b/%C3%BC".to_owned(), "file:///%FF".to_owned()];
        assert_eq!(out["uris"], Value::from(uris));
        assert_eq!(out["current_filter"], Value::from(filter("A", "*.a")));
        assert_eq!(out["writable"], Value::from(true));
        assert_eq!(out["choices"].value_signature().to_string(), "a(ss)");
        // Nothing the program didn't ask for.
        let bare = results(&ask, &paths, None, Vec::new());
        assert!(!bare.contains_key("choices") && !bare.contains_key("current_filter"));
    }
}
