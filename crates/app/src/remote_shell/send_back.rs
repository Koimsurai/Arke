// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Sends what a program saved in the copy of a server's file back to the server (#2920, #381).
//! `save_back.rs` says when.

use arke_core::remote::RemoteUrl;
use arke_remote::hub::NoProgress;
use arke_remote::hub::opened::{OpenedCopy, Stamp};
use arke_remote::{RemoteError, Remotes};

use super::{Sink, free_name, put_beside, upload_tree};
use crate::shell::OpProgress;

/// What to do where the file on the server isn't the one the copy was made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    /// Nothing yet: the user is asked ([`Sent::Changed`]).
    Ask,
    /// Written over it, as long as it is still this one, which the user was asked about.
    Replace(Stamp),
    /// Sent under a name of its own beside it, where later changes go too.
    KeepBoth,
}

/// How sending a copy back ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// The server has what the copy had when it started.
    Done,
    /// The server's file was changed since the copy was made, and is this now. Nothing was
    /// written.
    Changed(Stamp),
}

/// Sends the copy `copy` to its server, as it was at `now`. Written over there only the file the
/// copy was made of, or what `taken` says. Background thread.
pub(crate) fn send_back(
    remotes: &Remotes,
    copy: &OpenedCopy,
    now: Stamp,
    taken: Taken,
    progress: &OpProgress,
) -> Result<Sent, RemoteError> {
    let sink = Sink(progress);
    let Some(there) = remotes.stamp_at(&copy.at)? else {
        // Deleted since: saving makes it again.
        write_into(remotes, copy, &sink)?;
        return done(remotes, copy, &copy.at, now);
    };
    let known = copy.server.is(there) || matches!(taken, Taken::Replace(asked) if asked.is(there));
    if known {
        if let Some(changed) = replace(remotes, copy, there, &sink)? {
            return Ok(Sent::Changed(changed));
        }
        return done(remotes, copy, &copy.at, now);
    }
    if now.is(there) {
        // Sent before, by a try that didn't hear so.
        remotes.opened().is_sent(&copy.local, &copy.at, there, now);
        return Ok(Sent::Done);
    }
    if taken != Taken::KeepBoth {
        return Ok(Sent::Changed(there));
    }
    let at = beside_it(remotes, &copy.at)?;
    sink.add_total(now.size);
    if let Err(err) = upload_tree(remotes, &copy.local, &at, &sink, true) {
        let _ = remotes.delete(&at, &NoProgress);
        return Err(err);
    }
    done(remotes, copy, &at, now)
}

/// The server has the copy at `at`.
fn done(
    remotes: &Remotes,
    copy: &OpenedCopy,
    at: &RemoteUrl,
    now: Stamp,
) -> Result<Sent, RemoteError> {
    let there = remotes.stamp_at(at)?.ok_or(RemoteError::NotFound)?;
    remotes.opened().is_sent(&copy.local, at, there, now);
    Ok(Sent::Done)
}

/// Writes the copy over the file it was made of, which is there as `there`. What is there now when
/// that changed while it was sent: nothing is written over then.
fn replace(
    remotes: &Remotes,
    copy: &OpenedCopy,
    there: Stamp,
    sink: &Sink<'_>,
) -> Result<Option<Stamp>, RemoteError> {
    // The server takes the file as a new version of the one it has, which keeps what it knows of
    // that: earlier versions, who it is shared with.
    if copy.at.scheme.is_dav() {
        return write_into(remotes, copy, sink).map(|()| None);
    }
    let mut changed = None;
    let result = put_beside(remotes, &copy.at, |part| {
        sink.add_total(std::fs::metadata(&copy.local)?.len());
        let whole = upload_tree(remotes, &copy.local, part, sink, true)?;
        changed = remotes.stamp_at(&copy.at)?.filter(|now| !there.is(*now));
        if changed.is_some() {
            return Err(RemoteError::Exists);
        }
        if !remotes.keep_permissions(&copy.at, part) {
            // It would belong to someone else from now on.
            return Err(RemoteError::Denied);
        }
        Ok(whole)
    });
    match result {
        Err(_) if changed.is_some() => Ok(changed),
        // The user may write this file, but not put another in its place.
        Err(RemoteError::Denied) => {
            log::info!("{}: written into the file itself", copy.at.host);
            write_into(remotes, copy, sink).map(|()| None)
        }
        other => other.map(|_| None),
    }
}

/// Writes the copy into the file it was made of itself. The copy here is whole, whatever happens
/// on the way.
fn write_into(remotes: &Remotes, copy: &OpenedCopy, sink: &Sink<'_>) -> Result<(), RemoteError> {
    let mut file = std::fs::File::open(&copy.local)?;
    let len = file.metadata()?.len();
    sink.add_total(len);
    let written = remotes.upload_file(&copy.local, &copy.at, &mut file, len, sink);
    let there = remotes.stamp_at(&copy.at);
    if let Ok(Some(there)) = &there {
        // Cut off, that is the half of it: the next try needn't ask about it.
        remotes.opened().left(&copy.local, *there);
    }
    written?;
    // More is fine: some servers write into documents they are given.
    if there?.is_none_or(|there| there.size < len) {
        return Err(RemoteError::Incomplete);
    }
    sink.item_done();
    Ok(())
}

/// A free name beside `url` for a copy to keep with it.
fn beside_it(remotes: &Remotes, url: &RemoteUrl) -> Result<RemoteUrl, RemoteError> {
    let folder = url.parent().ok_or(RemoteError::NotFound)?;
    let taken = remotes.list(&folder)?;
    let taken = taken.iter().map(|e| e.name.to_lowercase()).collect();
    let name = url.name().unwrap_or_default();
    Ok(folder.join(&free_name(name, false, &taken)))
}
