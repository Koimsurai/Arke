// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! "Choose files in Arke" on Linux: programs that ask the desktop for a file dialog, through its
//! portal, get Arke's picker (`picker.rs`) while the setting is on.
//!
//! The resident Arke answers on the session bus (`arke_platform::linux::portal`), and the desktop
//! is told by files of the user's (`portal_handler.rs` there), which go again with the setting.
//! With no Arke running the bus starts one for the dialog (`arke --portal-service`), which opens
//! no window but that.
//!
//! What a dialog asks for goes to the UI thread as it is, not over the integration API: names on
//! Linux needn't be text.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use arke_platform::linux::portal::{self, Answer, Answering, Ask, Kind, Service};
use arke_platform::linux::portal_handler::{self, Changed, Places, Support};
use gpui::{App, Entity};

use crate::picker::{self, Choice, Filter, Mode, Outcome, Request};
use crate::settings::SettingsStore;
use crate::shell::{FileOp, OpOutcome, OpProgress, SettledOp, ShellError};

/// `arke --portal-service`: how the session bus starts Arke for a dialog.
const SERVICE_ARG: &str = "--portal-service";

/// Arke's record of what it replaced, in its settings folder.
const BACKUP_FILE: &str = "file-dialogs.json";

/// How long an Arke the bus started, though another one is resident, waits for that one to take
/// the name.
const NAME_WAIT: Duration = Duration::from_secs(20);

/// Whether `arg` is how the session bus starts Arke for a dialog.
pub(super) fn is_server_start_arg(arg: &str) -> bool {
    arg == SERVICE_ARG
}

/// Whether the session bus started this process for a dialog.
pub(super) fn started_for_one() -> bool {
    std::env::args().any(|arg| is_server_start_arg(&arg))
}

/// The bus started this Arke for a dialog though another one is resident, which was about to take
/// the name: the call goes to that one, once it has. The bus wants the one it started to stay
/// until then.
pub(super) fn wait_for_resident() {
    let until = Instant::now() + NAME_WAIT;
    while Instant::now() < until && !portal::is_served().unwrap_or(true) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn places() -> Option<Places> {
    let dir = crate::paths::roaming_root()?.join(crate::paths::APP_DIR);
    Places::user(dir.join(BACKUP_FILE))
}

/// What Settings shows about "Choose files in Arke".
#[derive(Clone, Debug, Default)]
pub(crate) struct Status {
    /// How the desktop can be told; `None` until it was looked at.
    support: Option<Support>,
    /// Being turned on or off.
    pub(crate) busy: bool,
    trouble: Option<Trouble>,
    /// The thread that knows.
    work: Option<flume::Sender<Wish>>,
}

impl gpui::Global for Status {}

/// Why turning it on or off didn't go all the way.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Trouble {
    /// The password wasn't given, so nothing changed.
    Refused,
    /// Arke's file in the system's folder is still there, for want of the password.
    Left(PathBuf),
    /// Something couldn't be written, or asked.
    Failed(String),
}

impl Status {
    /// Whether it can be turned on here, as far as is known.
    pub(crate) fn available(&self) -> bool {
        use Support::{Fixed, NoPortal, SystemFolder, TooOld, UserFolder};
        match self.support {
            None | Some(UserFolder | SystemFolder) => true,
            Some(NoPortal | TooOld(_) | Fixed) => false,
        }
    }

    /// The line under the setting's title.
    pub(crate) fn says(&self) -> String {
        match (&self.trouble, &self.support) {
            (Some(Trouble::Left(file)), _) => {
                t!("settings.choose_files_left", file = file.display())
            }
            (Some(Trouble::Failed(why)), _) => t!("settings.choose_files_failed", why = why),
            (_, Some(Support::NoPortal)) => t!("settings.choose_files_no_portal"),
            (_, Some(Support::TooOld(_))) => t!("settings.choose_files_old"),
            (_, Some(Support::Fixed)) => t!("settings.choose_files_fixed"),
            (Some(Trouble::Refused), _) => {
                t!(
                    "settings.choose_files_password",
                    folder = portal_handler::SYSTEM_PORTALS
                )
            }
            _ => t!("settings.choose_files_desc"),
        }
        .into_owned()
    }
}

/// Has [`Status`] say whether it can be on here, for Settings, which shows it. It takes running
/// the portal's program, so Arke doesn't do it at every start.
pub(crate) fn look(cx: &App) {
    if let Some(status) = cx.try_global::<Status>()
        && status.support.is_none()
        && let Some(work) = &status.work
    {
        let _ = work.send(Wish::Look);
    }
}

/// What the thread that does the work is told.
#[derive(Clone, Copy, Debug)]
enum Wish {
    Look,
    /// `by_hand`: the user turned the switch just now, so they may be asked for the password.
    Be {
        on: bool,
        by_hand: bool,
    },
}

/// What that thread reports.
enum Report {
    Support(Support),
    Busy(bool),
    /// It stays off, or something of it stays.
    Trouble(Trouble),
    /// It can't be on.
    Off,
}

/// Has the resident Arke answer the desktop's file dialogs while the setting is on, each with a
/// picker asked for through `picks`, and keeps what tells the desktop so in step with it. The bus
/// name is taken at once where the bus knows Arke already: it may have started this one for a
/// dialog that waits.
pub(crate) fn follow_setting(
    store: &Entity<SettingsStore>,
    picks: flume::Sender<picker::Asked>,
    cx: &mut App,
) {
    if !super::takeover::registration_allowed() {
        return;
    }
    let (Some(places), Some(exe)) = (places(), super::takeover::own_exe()) else {
        return;
    };
    let (wishes, told) = flume::unbounded::<Wish>();
    cx.set_global(Status {
        work: Some(wishes.clone()),
        ..Status::default()
    });
    let (reports, reported) = flume::unbounded::<Report>();
    crate::platform::spawn_thread("file-dialogs", move || {
        let mut work = Work {
            places,
            exe,
            picks,
            service: None,
            reports,
        };
        if portal_handler::is_registered(&work.places) {
            work.serve();
        }
        while let Ok(wish) = told.recv() {
            // Only the last of several counts.
            let mut last = None;
            for wish in std::iter::once(wish).chain(told.drain()) {
                match wish {
                    Wish::Look => drop(work.looks()),
                    Wish::Be { .. } => last = Some(wish),
                }
            }
            if let Some(Wish::Be { on, by_hand }) = last {
                work.does(on, by_hand);
            }
        }
    });

    // What the thread was told last, or found out itself.
    let applied: Rc<Cell<Option<bool>>> = Rc::default();
    let is_off = Rc::clone(&applied);
    let weak = store.downgrade();
    cx.spawn(async move |cx| {
        while let Ok(report) = reported.recv_async().await {
            cx.update(|cx| match report {
                Report::Support(support) => {
                    cx.global_mut::<Status>().support = Some(support);
                }
                Report::Busy(busy) => {
                    let status = cx.global_mut::<Status>();
                    status.busy = busy;
                    if busy {
                        status.trouble = None;
                    }
                }
                Report::Trouble(trouble) => cx.global_mut::<Status>().trouble = Some(trouble),
                Report::Off => {
                    is_off.set(Some(false));
                    let _ = weak.update(cx, |store, cx| {
                        store.update(|s| s.choose_files_in_arke = false, cx);
                    });
                }
            });
        }
    })
    .detach();

    let follow = move |store: &SettingsStore| {
        // Before settings load the values are defaults.
        if !store.loaded {
            return;
        }
        let on = store.settings.choose_files_in_arke;
        let before = applied.replace(Some(on));
        if before != Some(on) {
            let by_hand = before.is_some();
            let _ = wishes.send(Wish::Be { on, by_hand });
        }
    };
    follow(store.read(cx));
    cx.observe(store, move |store, cx| follow(store.read(cx)))
        .detach();
}

/// The thread that tells the desktop, and has the bus.
struct Work {
    places: Places,
    exe: PathBuf,
    picks: flume::Sender<picker::Asked>,
    /// Arke's object on the bus, from the first time it is wanted.
    service: Option<Service>,
    reports: flume::Sender<Report>,
}

impl Work {
    fn says(&self, report: Report) {
        let _ = self.reports.send(report);
    }

    fn looks(&self) -> Support {
        let support = portal_handler::support(&self.places);
        self.says(Report::Support(support.clone()));
        support
    }

    fn does(&mut self, on: bool, by_hand: bool) {
        self.says(Report::Busy(true));
        let done = if on {
            let support = self.looks();
            self.turn_on(&support, by_hand)
        } else {
            self.turn_off(by_hand)
        };
        if let Err(trouble) = done {
            log::warn!("file dialogs: {trouble:?}");
            self.says(Report::Trouble(trouble));
        }
        self.says(Report::Busy(false));
    }

    /// Answers on the bus from now on. Whether Arke has the name.
    fn serve(&mut self) -> bool {
        if self.service.is_none() {
            let picks = self.picks.clone();
            match Service::start(move |ask| show(&picks, ask)) {
                Ok(service) => self.service = Some(service),
                Err(err) => log::warn!("file dialogs: cannot serve: {err}"),
            }
        }
        let owned = self.service.as_ref().map(Service::own);
        match owned {
            Some(Ok(owned)) => owned,
            Some(Err(err)) => {
                log::warn!("file dialogs: cannot ask for the name: {err}");
                false
            }
            None => false,
        }
    }

    fn turn_on(&mut self, support: &Support, by_hand: bool) -> Result<(), Trouble> {
        let ready = match support {
            Support::UserFolder => Ok(true),
            Support::SystemFolder => match portal_handler::system_file() {
                Some(_) => Ok(true),
                // Never asked for out of the blue, when Arke starts.
                None if by_hand => self.install_system_file(),
                None => Err(Trouble::Refused),
            },
            // Settings says why.
            Support::NoPortal | Support::TooOld(_) | Support::Fixed => Ok(false),
        };
        // Before the desktop is told: it may ask at once.
        let ready = ready.and_then(|ready| match ready {
            true if !self.serve() => Err(Trouble::Failed(
                t!("settings.choose_files_no_bus").into_owned(),
            )),
            ready => Ok(ready),
        });
        let told = ready.and_then(|ready| {
            if !ready {
                return Ok(false);
            }
            let changed = portal_handler::register(&self.places, &self.exe, SERVICE_ARG);
            tell_desktop("register", changed).map(|()| true)
        });
        // What fails as Arke starts may work the next time, or another Arke answers already (one on
        // another screen): the setting stays, and what the desktop was told before.
        let passes = !by_hand && matches!(told, Err(Trouble::Failed(_)));
        if !matches!(told, Ok(true)) && !passes {
            // Nothing half done stays.
            if let Err(also) = self.turn_off(false) {
                log::warn!("file dialogs: {also:?}");
            }
            self.says(Report::Off);
        }
        told.map(|_| ())
    }

    fn turn_off(&self, by_hand: bool) -> Result<(), Trouble> {
        let changed = portal_handler::unregister(&self.places);
        tell_desktop("restore", changed)?;
        if let Some(service) = &self.service
            && let Err(err) = service.release()
        {
            log::warn!("file dialogs: cannot give the name up: {err}");
        }
        match portal_handler::system_file() {
            Some(file) if by_hand => {
                let paths = vec![file.clone()];
                let delete = FileOp::Delete {
                    paths,
                    recycle: false,
                };
                match as_administrator(SettledOp::plain(delete)) {
                    Ok(true) => Ok(()),
                    Ok(false) | Err(_) => Err(Trouble::Left(file)),
                }
            }
            _ => Ok(()),
        }
    }

    /// Copies Arke's file to where an older portal looks. Whether it is there then.
    fn install_system_file(&self) -> Result<bool, Trouble> {
        let failed = |err: String| Trouble::Failed(err);
        let file = portal_handler::write_portal_file(&self.places);
        let file = file.map_err(|err| failed(err.to_string()))?;
        let copy = SettledOp::unchecked(FileOp::Copy {
            sources: vec![file],
            dest: PathBuf::from(portal_handler::SYSTEM_PORTALS),
        });
        match as_administrator(copy) {
            Ok(true) => Ok(true),
            Ok(false) => Err(Trouble::Refused),
            Err(err) => Err(failed(err.to_string())),
        }
    }
}

/// Has the bus and the portal read what `changed` says was written.
fn tell_desktop(what: &str, changed: std::io::Result<Changed>) -> Result<(), Trouble> {
    let failed = |err: &dyn std::fmt::Display| Trouble::Failed(err.to_string());
    let changed = changed.map_err(|err| failed(&err))?;
    log::info!("file dialogs: {what}: {} files written", changed.files);
    if changed.files > 0
        && let Err(err) = super::takeover::reload_bus_config()
    {
        log::info!("file dialogs: the bus did not reload its configuration: {err}");
    }
    if changed.portal {
        portal::restart().map_err(|err| failed(&err))?;
    }
    Ok(())
}

/// Runs `op` as administrator, which asks for the password. `false`: the user said no.
fn as_administrator(op: SettledOp) -> Result<bool, ShellError> {
    let progress = Arc::new(OpProgress::default());
    let outcome = super::admin::run(&op, &progress);
    if progress.refused.load(Ordering::Relaxed) {
        return Ok(false);
    }
    outcome.map(|outcome| outcome == OpOutcome::Done)
}

/// Shows a picker for `ask`. On the bus's thread.
fn show(picks: &flume::Sender<picker::Asked>, ask: &Ask) -> Answering {
    // The portal hands no activation token on: the program's window is what lets this one come
    // to the front.
    let asking = picker::ask(picks, request(ask), None);
    Box::pin(async move {
        let Some(asking) = asking else {
            return Answer::Ended;
        };
        // `asking` lives until the answer: dropped before, its window goes.
        match asking.answers.recv_async().await {
            Ok((Outcome::Chosen(answer), on_the_way)) => Answer::Chosen {
                paths: answer.paths,
                filter: answer.filter,
                choices: answer.choices,
                until_sent: Box::new(on_the_way),
            },
            Ok((Outcome::Cancelled, _)) => Answer::Cancelled,
            Ok((Outcome::Failed, _)) | Err(_) => Answer::Ended,
        }
    })
}

/// `ask` as the picker takes it.
fn request(ask: &Ask) -> Request {
    let mode = match &ask.kind {
        Kind::Open {
            multiple: several,
            directory: false,
        } => Mode::Open { several: *several },
        Kind::Open {
            multiple: several, ..
        } => Mode::Folder {
            several: *several,
            names: Vec::new(),
        },
        Kind::Save { name } => Mode::Save {
            name: only_name(Path::new(name)).to_string_lossy().into_owned(),
            extension: None,
            confirm_replace: true,
        },
        Kind::SaveFiles { names } => Mode::Folder {
            several: false,
            names: names
                .iter()
                .map(|name| only_name(Path::new(name)))
                .collect(),
        },
    };
    let filters = ask.filters.iter().map(|(name, rules)| {
        let of = |wanted: u32| {
            let rules = rules.iter().filter(move |(kind, _)| *kind == wanted);
            rules.map(|(_, rule)| rule.clone()).collect()
        };
        Filter {
            name: name.clone(),
            patterns: of(0),
            mime: of(1),
        }
    });
    let choices = ask.choices.iter().cloned();
    Request {
        mode,
        app: ask.app_id.clone(),
        title: Some(ask.title.clone()),
        parent: picker::parent_window(&ask.parent),
        folder: ask.folder.clone().filter(|folder| folder.is_absolute()),
        filters: filters.collect(),
        filter: ask.filter,
        choices: choices
            .map(|c| Choice::new(c.id, c.label, c.value, c.options))
            .collect(),
        accept: ask.accept.clone(),
    }
}

/// The last part of `name`: a program that gives a path doesn't choose the folder with it.
fn only_name(name: &Path) -> PathBuf {
    if picker::is_name(name) {
        return name.to_path_buf();
    }
    name.file_name().map_or_default(PathBuf::from)
}

/// `arke --restore-explorer`: takes away what tells the desktop about Arke, and turns the setting
/// off so it isn't told again at the next start. Whether everything worked.
pub(super) fn restore() -> bool {
    let Some(places) = places() else {
        return false;
    };
    match portal_handler::unregister(&places) {
        Ok(changed) => {
            if changed.portal
                && let Err(err) = portal::restart()
            {
                log::warn!("file dialogs: the portal did not start again: {err}");
            }
            true
        }
        Err(err) => {
            log::warn!("file dialogs: cannot restore: {err}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(kind: Kind) -> Ask {
        Ask {
            kind,
            app_id: "org.example.App".into(),
            parent: "x11:1f".into(),
            title: "Pick".into(),
            accept: None,
            folder: Some("/w".into()),
            filters: vec![(
                "Pictures".into(),
                vec![(0, "*.png".into()), (1, "image/*".into())],
            )],
            filter: 0,
            choices: vec![portal::Choice {
                id: "c".into(),
                label: "C".into(),
                options: Vec::new(),
                value: String::new(),
            }],
        }
    }

    #[test]
    fn a_dialog_asks_the_picker_for_the_same() {
        let open = request(&ask(Kind::Open {
            multiple: true,
            directory: false,
        }));
        assert_eq!(open.mode, Mode::Open { several: true });
        assert_eq!(open.parent, Some(gpui::ForeignParent::X11(0x1f)));
        assert_eq!(open.filters[0].patterns, ["*.png"]);
        assert_eq!(open.filters[0].mime, ["image/*"]);
        // An empty list is a check box, without a value not checked.
        assert_eq!(open.choices[0].value, "false");

        let folder = request(&ask(Kind::Open {
            multiple: false,
            directory: true,
        }));
        let names = Vec::new();
        assert_eq!(
            folder.mode,
            Mode::Folder {
                several: false,
                names
            }
        );
    }

    #[test]
    fn names_with_a_path_lose_it() {
        let name = "../../etc/notes.txt".into();
        let Mode::Save { name, .. } = request(&ask(Kind::Save { name })).mode else {
            panic!("saves");
        };
        assert_eq!(name, "notes.txt");
        let names = vec!["a".into(), "/b/c".into()];
        let Mode::Folder { names, .. } = request(&ask(Kind::SaveFiles { names })).mode else {
            panic!("a folder for them");
        };
        assert_eq!(names, [PathBuf::from("a"), PathBuf::from("c")]);
    }

    #[test]
    fn settings_say_why_it_cannot_be_on() {
        let with = |support, trouble| Status {
            support: Some(support),
            trouble,
            ..Status::default()
        };
        assert!(Status::default().available());
        assert!(with(Support::SystemFolder, None).available());
        for support in [Support::NoPortal, Support::TooOld(None), Support::Fixed] {
            let status = with(support, None);
            assert!(!status.available());
            assert_ne!(status.says(), t!("settings.choose_files_desc"));
        }
        let refused = with(Support::SystemFolder, Some(Trouble::Refused));
        assert!(refused.says().contains(portal_handler::SYSTEM_PORTALS));
    }
}
