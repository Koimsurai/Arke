// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Copy, cut and paste, with what marks cut and just copied items in the list.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::archive_path::in_archive;
use arke_core::path::JoinName as _;
use arke_core::site::off_disk;
use gpui::{App, Context, Global, Window};

use super::{
    CopyFiles, CutFiles, JobEnv, OpFollowUp, PasteFiles, PasteIntoSelected, job_crashed, made_item,
    stage_and_move_virtual,
};
use crate::explorer::copying::PasteTo;
use crate::explorer::restore_undo::Restoring;
use crate::explorer::{AppEvent, Explorer, spawn_thread};
use crate::finish_first::deliver;
use crate::shell::{ClipboardFiles, FileOp, OpOutcome, OpProgress, RecycledItem, ShellError, Undo};

/// Cut items, shared by all tabs. Invalid once the clipboard sequence number changes (something
/// else was copied, or it was pasted).
pub(crate) struct CutMarks {
    seq: u32,
    parent: PathBuf,
    names: HashSet<Arc<str>>,
}

impl Global for CutMarks {}

impl CutMarks {
    /// Of the items cut as `from`, only those of `left` still are, on the clipboard as `seq`.
    pub(in crate::explorer) fn keep(from: u32, seq: u32, left: &[PathBuf], cx: &mut App) {
        if cx.try_global::<Self>().is_some_and(|m| m.seq == from) {
            let marks = cx.global_mut::<Self>();
            marks.seq = seq;
            let Self { parent, names, .. } = marks;
            names.retain(|name| left.contains(&parent.join_name(&**name)));
        }
    }
}

/// Items just copied to the clipboard, which flash once in the pane that copied them
/// ([`crate::motion::FLASH`] long): a light sign the copy went through, since a copy changes
/// nothing else to look at.
pub(crate) struct CopyFlash {
    /// Differs per copy, so a second copy of the same items flashes again.
    serial: u64,
    /// The pane that copied them: the other side of a split tab doesn't flash.
    view: gpui::EntityId,
    parent: PathBuf,
    names: HashSet<Arc<str>>,
    at: std::time::Instant,
}

impl Global for CopyFlash {}

impl Explorer {
    // ───────────────────────── Clipboard ─────────────────────────

    /// Ctrl+C: the text selected in the preview while there is some (#273), else the files.
    pub(in crate::explorer) fn copy_files(
        &mut self,
        _: &CopyFiles,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.copy_preview_text(cx) {
            return;
        }
        self.put_on_clipboard(false, cx);
    }

    pub(in crate::explorer) fn cut_files(
        &mut self,
        _: &CutFiles,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_on_clipboard(true, cx);
    }

    /// Puts the selected files on the clipboard, to be moved (`cut`) or copied.
    pub(in crate::explorer) fn put_on_clipboard(&mut self, cut: bool, cx: &mut Context<Self>) {
        let targets = self.selected_targets();
        // Moving something out of an archive changes it.
        if targets.is_empty() || (cut && self.refused_in_archive(&targets[0].0, cx)) {
            return;
        }
        // Marked against the folder shown (where the names come from), so items inside expanded
        // tree folders dim too. Search results may come from several folders: the marks are for
        // the first one's, and only its items are marked.
        let parent = if self.search.mode {
            targets[0].0.parent().map(PathBuf::from)
        } else {
            self.targets_dir().map(PathBuf::from)
        }
        .unwrap_or_default();
        let names: HashSet<Arc<str>> = targets
            .iter()
            .filter(|(path, _)| !self.search.mode || path.parent() == Some(parent.as_path()))
            .map(|(_, n)| Arc::clone(n))
            .collect();
        let files = ClipboardFiles {
            paths: targets.into_iter().map(|(p, _)| p).collect(),
            cut,
        };
        self.set_clipboard(files, parent, names, cx);
    }

    /// Puts `paths` on the clipboard to be copied, as Ctrl+C does for the selection: "Copy" in a
    /// sidebar folder's menu (D#774). Copied items in the folder shown flash once.
    pub(crate) fn put_paths_on_clipboard(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(parent) = paths.first().and_then(|p| p.parent()).map(PathBuf::from) else {
            return;
        };
        let names: HashSet<Arc<str>> = paths
            .iter()
            .filter(|p| p.parent() == Some(parent.as_path()))
            .filter_map(|p| p.file_name())
            .map(|n| Arc::from(n.to_string_lossy().as_ref()))
            .collect();
        self.set_clipboard(ClipboardFiles { paths, cut: false }, parent, names, cx);
    }

    pub(in crate::explorer) fn handle_clipboard_set(
        &mut self,
        result: Result<u32, crate::shell::ShellError>,
        cut: bool,
        _count: usize,
        parent: PathBuf,
        names: HashSet<Arc<str>>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(seq) => {
                // No toast: cut items are drawn faded until they are pasted, and copied ones
                // flash once.
                if cut {
                    cx.set_global(CutMarks { seq, parent, names });
                } else {
                    static NEXT_FLASH: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(1);
                    let serial = NEXT_FLASH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let view = cx.entity_id();
                    cx.set_global(CopyFlash {
                        serial,
                        view,
                        parent,
                        names,
                        at: std::time::Instant::now(),
                    });
                }
            }
            // The user said no to the question for an archive's password.
            Err(e) if e.is_cancelled() => {}
            Err(e) => self.error = Some(t!("clip.failed", error = e).into_owned()),
        }
        cx.notify();
    }

    /// Which of these names are currently cut and pending paste (drawn translucent).
    pub(crate) fn cut_flags(&self, names: &[Arc<str>], cx: &App) -> Vec<bool> {
        match self.current_path() {
            Some(dir) => self.cut_flags_in(dir, names, cx),
            None => vec![false; names.len()],
        }
    }

    /// Which of these names of the folder `dir` are cut and pending paste: the folder shown, or
    /// the parent the column view lists beside it, so cut items stay faded there after going
    /// into a folder next to them.
    pub(crate) fn cut_flags_in(&self, dir: &Path, names: &[Arc<str>], cx: &App) -> Vec<bool> {
        let marks = cx
            .try_global::<CutMarks>()
            .filter(|m| m.seq == self.services.shell.clipboard_seq() && m.parent.as_path() == dir);
        names
            .iter()
            .map(|n| marks.is_some_and(|m| m.names.contains(n)))
            .collect()
    }

    /// The copy flash for these names of the folder shown, while it runs in this pane: its
    /// serial, and which of the names flash.
    pub(crate) fn copy_flash_flags(
        &self,
        names: &[Arc<str>],
        cx: &Context<Self>,
    ) -> Option<(u64, Vec<bool>)> {
        let flash = cx.try_global::<CopyFlash>().filter(|f| {
            f.view == cx.entity_id()
                && f.at.elapsed() < crate::motion::FLASH
                && self.current_path() == Some(f.parent.as_path())
        })?;
        Some((
            flash.serial,
            names.iter().map(|n| flash.names.contains(n)).collect(),
        ))
    }

    pub(in crate::explorer) fn paste_files(
        &mut self,
        _: &PasteFiles,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picking().is_some() {
            self.pick_pasted(cx);
            return;
        }
        let Some(dest) = self.current_path().map(PathBuf::from) else {
            return;
        };
        self.paste_into(dest, cx);
    }

    /// Ctrl+Shift+V: pastes into the folder selected, as "Paste" in its menu does. With nothing
    /// selected, or that folder itself on the clipboard (just copied, it is still selected), into
    /// the folder shown, as Ctrl+V.
    pub(in crate::explorer) fn paste_into_selected(
        &mut self,
        _: &PasteIntoSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(here) = self.current_path().map(PathBuf::from) else {
            return;
        };
        let mut picked = self.selected_items(|path, entry| (path, entry.is_dir_like()));
        match picked.pop() {
            None => self.paste_into(here, cx),
            Some((folder, true)) if picked.is_empty() => {
                let to = PasteTo {
                    folder,
                    unless_copied: Some(here),
                };
                self.paste_to(to, cx);
            }
            Some(_) => {
                self.notice.text = Some(t!("ops.paste_into_one").into_owned());
                cx.notify();
            }
        }
    }

    /// Pastes the clipboard's files (or a picture or text, as a new file) into `folder`: the one
    /// shown, or one of its folders from that folder's menu (#1087).
    pub(crate) fn paste_into(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let to = PasteTo {
            folder,
            unless_copied: None,
        };
        self.paste_to(to, cx);
    }

    /// Items cut on the Recycle Bin page, still what the clipboard holds: moved out of the bin into
    /// `dest`, which restores them there (#739). A server's folder takes none.
    fn cut_in_the_bin(&self, dest: &Path, cx: &App) -> Option<Arc<Vec<RecycledItem>>> {
        cx.try_global::<crate::recycle_bin::BinCut>()
            .filter(|cut| cut.seq == self.services.shell.clipboard_seq())
            .filter(|_| !off_disk(dest))
            .map(|cut| Arc::clone(&cut.items))
    }

    /// [`Self::paste_into`], with another folder to go to when the first can't take it.
    pub(in crate::explorer) fn paste_to(&mut self, to: PasteTo, cx: &mut Context<Self>) {
        if self.refused_in_archive(&to.folder, cx) {
            return;
        }
        if Self::paste_after_copying(&to, cx) {
            return;
        }
        let dest = &to.folder;
        if let Some(items) = self.cut_in_the_bin(dest, cx) {
            self.paste_recycled(items, to.folder, cx);
            return;
        }
        // No files, but a picture or text: it becomes a new file here (#675). Only format checks
        // decide it; a server's folder is left out (it can't be filled in).
        if !self.services.shell.clipboard_has_files()
            && self.services.shell.clipboard_has_data()
            && (!off_disk(dest) || in_archive(dest))
        {
            self.paste_data_as_file(dest, cx);
            return;
        }
        if self.services.shell.clipboard_has_files() {
            Self::remember_put_in(dest, cx);
        }
        let shell = Arc::clone(&self.services.shell);
        let env = self.job_env(true, cx);
        let tx = self.events_tx.clone();
        self.running.start();
        let (job, progress) = self.track_op("op.paste", None, true, cx);
        spawn_thread("paste", move || {
            let clipboard = shell.clipboard_files();
            let copied = clipboard.as_ref().ok().and_then(Option::as_ref);
            let dest = to.with_copied(copied.map_or(&[], |(files, _)| &files.paths));
            let mut follow = OpFollowUp {
                dest: Some(dest.clone()),
                job,
                ..OpFollowUp::default()
            };
            let mut verb = "op.paste";
            let result = match clipboard {
                Err(e) => Err(e),
                // No files on disk: it may still hold virtual ones (a Remote Desktop copy, an
                // Outlook attachment), which are saved here like a drop (#221).
                Ok(None) => paste_virtual(&*shell, dest, &env, &progress, &mut follow, &mut verb),
                // Cut and pasted back into the same folder: nothing to do.
                Ok(Some((files, _)))
                    if files.cut && files.paths.iter().all(|p| p.parent() == Some(&*dest)) =>
                {
                    Ok(OpOutcome::Done)
                }
                // Some there, maybe from an earlier copy (#3399): see `paste_the_newest`.
                Ok(Some((files, _)))
                    if may_be_old(&files, || shell.clipboard_files_may_come_later(), &*env.fs) =>
                {
                    verb = "op.copy";
                    paste_the_newest(&files.paths, &dest, &env, &progress, &mut follow)
                }
                // Copied files not there, a virtual machine's (#678): see `paste_not_there`.
                Ok(Some((files, _)))
                    if !files.cut && files.paths.iter().any(|p| absent(&*env.fs, p)) =>
                {
                    verb = "op.copy";
                    let paste = if in_archive(&dest) {
                        paste_not_there_into_zip
                    } else {
                        paste_not_there
                    };
                    paste(&files.paths, &dest, &env, &progress, &mut follow)
                }
                Ok(Some((files, seq))) => {
                    follow.pasting(&files.paths);
                    let cut = files.cut.then(|| files.paths.clone());
                    // Kept until they are copied.
                    let late = crate::explorer::late_files::fetch(&files.paths, &progress.cancel);
                    let op = if cut.is_some() {
                        FileOp::Move {
                            sources: files.paths,
                            dest,
                        }
                    } else {
                        FileOp::Copy {
                            sources: files.paths,
                            dest,
                        }
                    };
                    verb = op.verb();
                    let result = run_pasted(op, &env, &progress, &mut follow);
                    drop(late);
                    // Like Explorer, cut items leave the clipboard once pasted.
                    if let Some(cut) = cut {
                        if matches!(result, Ok(OpOutcome::Done)) {
                            shell.clear_clipboard_if(seq);
                        } else {
                            keep_cut(&cut, seq, &*shell, &*env.fs, &tx);
                        }
                    }
                    result
                }
            };
            let finished = AppEvent::OpFinished {
                verb,
                result,
                follow: Box::new(follow),
            };
            deliver(&tx, finished);
        });
        cx.notify();
    }

    /// Paste of items cut on the Recycle Bin page (#739): they are moved out of the bin into
    /// `dest`, keeping their original names (Windows asks if a name is taken there), and leave
    /// the clipboard once they are. Listed in the operation center like a paste.
    fn paste_recycled(
        &mut self,
        items: Arc<Vec<crate::shell::RecycledItem>>,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let owner = self.owner;
        let subject = items.first().map(|item| (item.name.clone(), items.len()));
        self.running.start();
        let (job, _progress) = self.track_op("recycle.restore", subject.clone(), true, cx);
        spawn_thread("paste-recycled", move || {
            let seq = shell.clipboard_seq();
            let restoring = Restoring::of(&items, Some(&dest), &*shell);
            let result = shell.recycle_restore_to(&items, &dest, owner);
            let follow = OpFollowUp {
                dest: Some(dest),
                job,
                select: items
                    .iter()
                    .map(|item| Arc::from(item.name.as_str()))
                    .collect(),
                subject,
                restore: Some(restoring.over()),
                ..OpFollowUp::default()
            };
            // Like Explorer, cut items leave the clipboard once pasted.
            if matches!(result, Ok(OpOutcome::Done)) {
                shell.clear_clipboard_if(seq);
            }
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb: "recycle.restore",
                    result,
                    follow: Box::new(follow),
                },
            );
        });
        cx.notify();
    }

    /// Paste with a picture or text on the clipboard and no files (#675): makes a `.png` or a
    /// UTF-8 `.txt` in `dest`, named after the date and time, and selects it once it is there if
    /// that is the folder shown. Made like any new file, so Ctrl+Z removes it. The clipboard is
    /// read and the picture encoded on a background thread.
    fn paste_data_as_file(&mut self, dest: &Path, cx: &mut Context<Self>) {
        // Only checks listed items, as for a new text document; another folder is listed on the
        // background thread.
        let listed: Option<HashSet<String>> = self
            .model
            .as_ref()
            .filter(|listing| listing.path == dest)
            .map(|listing| {
                let names = listing.entries.iter().map(|e| e.name.to_lowercase());
                names.collect()
            });
        let word = t!("ops.pasted_name").into_owned();
        let shell = Arc::clone(&self.services.shell);
        let env = self.job_env(false, cx);
        let tx = self.events_tx.clone();
        let dest = dest.to_path_buf();
        self.running.start();
        self.notice.text = None;
        let verb = "op.new_file";
        let (job, progress) = self.track_op(verb, None, false, cx);
        spawn_thread("paste-data", move || {
            let existing = listed.unwrap_or_else(|| {
                let entries = env.fs.read_dir(&dest).into_iter().flatten().flatten();
                entries.map(|e| e.name.to_lowercase()).collect()
            });
            let (name, bytes) =
                match crate::explorer::paste_data::pasted_file(&*shell, &word, &existing) {
                    Ok(made) => made,
                    Err(error) => {
                        deliver(
                            &tx,
                            AppEvent::OpFinished {
                                verb,
                                result: Err(error),
                                follow: Box::new(OpFollowUp {
                                    dest: Some(dest),
                                    job,
                                    ..OpFollowUp::default()
                                }),
                            },
                        );
                        return;
                    }
                };
            let follow = OpFollowUp {
                dest: Some(dest.clone()),
                select: vec![Arc::from(name.as_str())],
                job,
                ..OpFollowUp::default()
            };
            let (result, follow) = if in_archive(&dest) {
                let (result, undo) = new_file_in_zip(&dest, &name, &bytes, &env, &progress);
                (result, OpFollowUp { undo, ..follow })
            } else {
                let made = dest.join_name(&name);
                let op = FileOp::NewFile { parent: dest, name };
                let (result, undo, _, _, reruns) = env.run(&op, &progress);
                // The new file is empty until its bytes are in; if they can't be written, say so
                // (the empty file stays, and Ctrl+Z still removes it).
                let made = made_item(undo.as_ref(), &made);
                let result = match result {
                    Ok(OpOutcome::Done) => shell
                        .fill_new_file(&made, &crate::shell::NewFill::Data(bytes))
                        .map(|()| OpOutcome::Done),
                    other => other,
                };
                let follow = OpFollowUp {
                    undo,
                    op: Some(Box::new(op)),
                    reruns,
                    ..follow
                };
                (result, follow)
            };
            deliver(
                &tx,
                AppEvent::OpFinished {
                    verb,
                    result,
                    follow: Box::new(follow),
                },
            );
        });
        cx.notify();
    }
}

/// Writes virtual files to a folder of Arke's own, then moves them into `dest`: what a drop and
/// a paste of virtual files (#206, #221) share. Background thread with COM.
/// Pastes the virtual files on the clipboard (a Remote Desktop copy, an Outlook attachment), saved
/// into `dest` like a drop (#221); `verb` becomes the copy's when there are some.
fn paste_virtual(
    shell: &dyn crate::shell::Shell,
    dest: PathBuf,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
    verb: &mut &'static str,
) -> Result<OpOutcome, ShellError> {
    // The clipboard's data object may be a proxy to the program that copied the files, so OLE
    // stays up on this thread until they are written.
    let _ole = crate::platform::sys::clipboard_thread();
    // The program that copied them may describe them and hand over their contents only as
    // slowly as it fetches them from another computer: Cancel reaches it meanwhile (#1705).
    // Dropped before OLE is.
    let read = {
        let _calls = crate::platform::sys::cancel_source_calls(progress);
        shell.clipboard_virtual_files()
    };
    match read {
        // Whatever the cancelled calls left is let go of.
        _ if progress.cancel.load(std::sync::atomic::Ordering::Relaxed) => Ok(OpOutcome::Cancelled),
        Err(e) => Err(e),
        Ok(None) => Err(ShellError::ClipboardEmpty),
        Ok(Some(drop)) => {
            *verb = "op.copy";
            follow.subject = drop.subject();
            if !off_disk(&dest) && drop.goes_straight_in(&dest) {
                return write_virtual_into(drop, &dest, env, progress, follow);
            }
            stage_and_move_virtual(drop, dest, env, progress, follow)
        }
    }
}

/// Writes pasted virtual files straight into `dest`, whose program may look for where the paste
/// makes them ([`crate::platform::VirtualDrop::goes_straight_in`], #1705). What is written stays
/// when the paste is cancelled, as File Explorer leaves it: that program may have put files of
/// its own there. Undone like a copy.
fn write_virtual_into(
    mut drop: crate::platform::VirtualDrop,
    dest: &Path,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    let _turn = match env.turn_into(dest, progress) {
        Ok(turn) => turn,
        Err(outcome) => return Ok(outcome),
    };
    log::info!("paste: no sizes described; written straight into the folder");
    let feedback = drop.feedback();
    let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drop.extract_into(dest, progress)
    }))
    .map_err(|_panic| job_crashed())?;
    if !written.top.is_empty() {
        let names = written.top.iter().filter_map(|p| p.file_name());
        follow.arrive = Some((
            dest.to_path_buf(),
            names
                .map(|n| Arc::from(n.to_string_lossy().as_ref()))
                .collect(),
        ));
        follow.undo = Some(Undo::Remove(written.top));
    }
    if written.cancelled {
        return Ok(OpOutcome::Cancelled);
    }
    if let Some(failed) = written.failed {
        return Err(failed.into());
    }
    if let Some(feedback) = feedback {
        feedback.copied();
    }
    Ok(OpOutcome::Done)
}

/// Whether a path the clipboard lists for a paste isn't there: just a name (a virtual machine's
/// tools list only that), or a path to nothing (#678). A place on a server, a phone or in an
/// archive is a whole path too, though Windows doesn't call it absolute. Background thread.
fn absent(fs: &dyn arke_core::Fs, path: &Path) -> bool {
    !(path.is_absolute() || arke_core::site::off_disk(path))
        || fs
            .stat(path)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// After a paste of the items `cut`, on the clipboard as `seq`, that didn't move them all: those
/// still where they were are what stays cut, so pasting again moves them instead of failing on
/// the ones that are gone (#2703). Background thread.
fn keep_cut(
    cut: &[PathBuf],
    seq: u32,
    shell: &dyn crate::shell::Shell,
    fs: &dyn arke_core::Fs,
    tx: &flume::Sender<AppEvent>,
) {
    let left: Vec<PathBuf> = cut.iter().filter(|p| !absent(fs, p)).cloned().collect();
    // None moved, or something else was copied meanwhile.
    if left.len() == cut.len() || shell.clipboard_seq() != seq {
        return;
    }
    if left.is_empty() {
        shell.clear_clipboard_if(seq);
        return;
    }
    let files = ClipboardFiles {
        paths: left,
        cut: true,
    };
    match shell.set_clipboard_files(&files) {
        Ok(now) => {
            let left = AppEvent::CutLeft {
                from: seq,
                seq: now,
                left: files.paths,
            };
            let _ = tx.send(left);
        }
        Err(error) => log::warn!("clipboard: the items still cut can't be kept: {error}"),
    }
}

/// [`paste_not_there`] into a zip, which the clipboard's data object can't be pasted into: the
/// files come to a folder of Arke's own, and go on from there.
fn paste_not_there_into_zip(
    paths: &[PathBuf],
    dest: &Path,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    let stage = crate::explorer::new_drop_folder()?;
    let brought = paste_not_there(paths, &stage, env, progress, follow);
    // What that made is in the folder that goes.
    follow.undo = None;
    let result = if matches!(brought, Ok(OpOutcome::Done)) {
        let items = std::fs::read_dir(&stage).into_iter().flatten().flatten();
        let op = FileOp::Move {
            sources: items.map(|item| item.path()).collect(),
            dest: dest.to_path_buf(),
        };
        run_pasted(op, env, progress, follow)
    } else {
        brought
    };
    let _ = std::fs::remove_dir_all(&stage);
    result
}

/// Makes the file `name` with `bytes` in the folder `dest` of a zip. Nothing there is filled in
/// later, so the file is complete before it goes in. Background thread.
fn new_file_in_zip(
    dest: &Path,
    name: &str,
    bytes: &[u8],
    env: &JobEnv,
    progress: &Arc<OpProgress>,
) -> (Result<OpOutcome, ShellError>, Option<Undo>) {
    let stage = match crate::explorer::new_drop_folder() {
        Ok(stage) => stage,
        Err(error) => return (Err(error.into()), None),
    };
    let file = stage.join_name(name);
    let made = match std::fs::write(&file, bytes) {
        Ok(()) => {
            let op = FileOp::Move {
                sources: vec![file],
                dest: dest.to_path_buf(),
            };
            let (result, undo, ..) = env.run(&op, progress);
            (result, undo)
        }
        Err(error) => (Err(error.into()), None),
    };
    let _ = std::fs::remove_dir_all(&stage);
    made
}

/// Runs `op`, a paste's copy or move, and keeps what the follow-up needs of it: what landed (to
/// select), how to undo it, and the op itself. Background thread.
fn run_pasted(
    op: FileOp,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    let (result, undo, handed_off, landed, reruns) = env.run(&op, progress);
    if let Some(names) = landed {
        follow.select = names;
    }
    follow.undo = undo;
    follow.reruns = reruns;
    follow.op = Some(Box::new(op));
    follow.handed_off = handed_off;
    result
}

/// Pastes files the clipboard lists that aren't there into `dest` (#678), a virtual machine's.
/// Outside it (on the host, of files copied inside), the clipboard's data object goes to the copy
/// engine ([`JobEnv::run_clipboard_object`]), which makes VMware's tools bring them over. Inside
/// it, the engine fails before copying anything: there the tools bring them over only for the
/// shell's own copy ([`crate::platform::sys::bring_over_files`]), and Arke then copies them from
/// where they came like any paste. The listed names are what to select afterwards. Background
/// thread.
fn paste_not_there(
    paths: &[PathBuf],
    dest: &Path,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    log::info!(
        "paste: {} listed, not there; the clipboard's data object goes to the copy engine",
        paths.len()
    );
    follow.pasting(paths);
    let _ole = crate::platform::sys::clipboard_thread();
    let (result, undo) = env.run_clipboard_object(dest, progress);
    let error = match (result, undo) {
        (Err(error), None) => error,
        (result, undo) => {
            follow.undo = undo;
            return result;
        }
    };
    log::info!(
        "paste: the copy engine copied nothing ({error}); the shell's copy brings them over"
    );
    let started = std::time::Instant::now();
    match crate::platform::sys::bring_over_files(paths, dest, progress)? {
        crate::shell::BroughtOver::Cancelled => Ok(OpOutcome::Cancelled),
        crate::shell::BroughtOver::Copied => Ok(OpOutcome::Done),
        crate::shell::BroughtOver::Here(sources) => {
            log::info!(
                "paste: {} brought over in {:?}; copied from there",
                sources.len(),
                started.elapsed()
            );
            copy_brought(sources, dest, env, progress, follow)
        }
    }
}

/// Copies `sources`, which have just been brought over, into `dest`. The bytes brought over were
/// shown as they came; the copy counts its own, and its speed and time left are its own too.
fn copy_brought(
    sources: Vec<PathBuf>,
    dest: &Path,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    progress
        .bytes
        .store(0, std::sync::atomic::Ordering::Relaxed);
    progress
        .restart
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let op = FileOp::Copy {
        sources,
        dest: dest.to_path_buf(),
    };
    run_pasted(op, env, progress, follow)
}

/// Whether `files`, on the clipboard, may be those of an earlier copy (#3399): in the temp folder,
/// one of them there, listed by a program that brings its files over only once they are pasted
/// (`come_later`, [`crate::shell::Shell::clipboard_files_may_come_later`]). Background thread.
fn may_be_old(
    files: &ClipboardFiles,
    come_later: impl FnOnce() -> bool,
    fs: &dyn arke_core::Fs,
) -> bool {
    !files.cut
        && crate::explorer::dnd::in_temp_folder(&files.paths)
        && come_later()
        && files.paths.iter().any(|p| !absent(fs, p))
}

/// Pastes files that [`may_be_old`] into `dest` (#3399). A virtual machine's tools list a new copy
/// where they brought the last one to until the shell copies it, so a file of the same name found
/// there is the old one. They are asked to bring over what is new first
/// ([`crate::platform::sys::bring_over_files`]), and what they list then is copied: the same files
/// for a program that has nothing newer. The shell drops them on a folder of Arke's own, never on
/// `dest`, which may be a server's. When it can't be asked, the listed files are copied as they
/// are. Background thread.
fn paste_the_newest(
    listed: &[PathBuf],
    dest: &Path,
    env: &JobEnv,
    progress: &Arc<OpProgress>,
    follow: &mut OpFollowUp,
) -> Result<OpOutcome, ShellError> {
    follow.pasting(listed);
    let started = std::time::Instant::now();
    let stage = crate::explorer::new_drop_folder();
    let brought = match &stage {
        Ok(stage) => crate::platform::sys::bring_over_files(listed, stage, progress),
        Err(error) => Err(std::io::Error::from(error.kind()).into()),
    };
    let (sources, how) = match brought {
        Ok(crate::shell::BroughtOver::Here(now)) if now == listed => {
            (Some(now), "still the same".to_owned())
        }
        Ok(crate::shell::BroughtOver::Here(now)) => (Some(now), "newer ones came".to_owned()),
        Ok(crate::shell::BroughtOver::Copied) => {
            let items = stage
                .iter()
                .filter_map(|stage| std::fs::read_dir(stage).ok());
            let items = items.flatten().flatten().map(|item| item.path()).collect();
            (Some(items), "copied by the shell".to_owned())
        }
        Ok(crate::shell::BroughtOver::Cancelled) => (None, "cancelled".to_owned()),
        Err(error) => (
            Some(listed.to_vec()),
            format!("copied as listed, since that failed: {error}"),
        ),
    };
    log::info!(
        "paste: files in the temp folder asked for anew in {:?}: {how}",
        started.elapsed()
    );
    let result = sources.map_or(Ok(OpOutcome::Cancelled), |sources| {
        // Kept until they are copied.
        let _late = crate::explorer::late_files::fetch(&sources, &progress.cancel);
        copy_brought(sources, dest, env, progress, follow)
    });
    if let Ok(stage) = stage {
        let _ = std::fs::remove_dir_all(stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #3399: only copied files in the temp folder, one of them there, listed by a program that
    /// brings its files over when they are pasted, are asked for anew. Everything else is pasted as
    /// before, and the clipboard isn't even looked at again for files elsewhere.
    #[test]
    fn only_files_a_program_may_bring_over_anew_may_be_old() {
        let fs = arke_core::fs::RealFs;
        let dir = tempfile::tempdir().unwrap();
        let (here, gone) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        std::fs::write(&here, "of the last copy").unwrap();
        let files = |paths: &[&Path], cut| ClipboardFiles {
            paths: paths.iter().map(|p| p.to_path_buf()).collect(),
            cut,
        };
        assert!(may_be_old(&files(&[&here], false), || true, &fs));
        assert!(may_be_old(&files(&[&gone, &here], false), || true, &fs));
        assert!(!may_be_old(&files(&[&gone], false), || true, &fs), "none");
        assert!(!may_be_old(&files(&[&here], false), || false, &fs));
        assert!(!may_be_old(&files(&[&here], true), || true, &fs), "cut");
        let elsewhere = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(!may_be_old(
            &files(&[elsewhere], false),
            || unreachable!("not in the temp folder"),
            &fs
        ));
    }

    /// #678: a bare name, or a path to nothing, is a file not there; a file that is there isn't.
    #[test]
    fn a_listed_file_not_there_is_absent() {
        let fs = arke_core::fs::RealFs;
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().join("here.txt");
        std::fs::write(&here, "x").unwrap();
        assert!(!absent(&fs, &here));
        assert!(absent(&fs, &dir.path().join("gone.txt")));
        assert!(absent(&fs, Path::new("folder-test")), "just a name");
        assert!(absent(&fs, Path::new("file-test.bin")));
        // A phone's or a server's file copied in Arke: there, though not an absolute path.
        let fake = arke_core::fake::FakeFs::new();
        let photo = arke_core::Entry::new("a.jpg", arke_core::EntryKind::File, 1, None, 0);
        fake.insert_dir("mtp://phone/Internal", vec![photo]);
        assert!(!absent(&*fake, Path::new("mtp://phone/Internal/a.jpg")));
        assert!(absent(&*fake, Path::new("mtp://phone/Internal/gone.jpg")));
    }
}
