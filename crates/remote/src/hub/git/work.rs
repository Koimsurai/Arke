// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The work itself. In each of them everything that may stop it comes first, then the files, then
//! the branch: whatever goes wrong on the way, the branch still says what the files are.

use std::path::Path;
use std::sync::Arc;

use arke_core::remote::RemoteUrl;
use git2::build::CheckoutBuilder;
use git2::{
    Branch, BranchType, CheckoutNotificationType, Commit, Cred, CredentialType, Error, ErrorClass,
    ErrorCode, FetchOptions, ProxyOptions, PushOptions, RemoteCallbacks, RemoteRedirect,
    Repository,
};

use super::super::Remotes;
use super::checks::{
    at_rest, is_on, is_whole, no_hooks, not_used_elsewhere, setting, writes_as_git,
};
use super::ssh::{self, TALK, Talk, because};
use super::{GitDone, GitLogin, GitRun, GitSignIn, GitStop, GitTask, server};
use crate::creds::TARGET_PREFIX;
use crate::dav::is_loopback;
use crate::error::RemoteError;

impl From<Error> for GitStop {
    fn from(err: Error) -> Self {
        match err.code() {
            ErrorCode::Owner => Self::NotYours,
            ErrorCode::Locked => Self::Busy,
            ErrorCode::NotFastForward => Self::Behind,
            ErrorCode::Certificate => Self::Failed(RemoteError::Certificate.to_string()),
            _ => Self::Failed(err.message().to_owned()),
        }
    }
}

pub(super) fn run(
    remotes: &Arc<Remotes>,
    root: &Path,
    task: &GitTask,
    run: &Arc<GitRun>,
) -> Result<GitDone, GitStop> {
    ssh::register();
    TALK.set(Some(Talk {
        remotes: Arc::clone(remotes),
        run: Arc::clone(run),
        stop: None,
    }));
    let done = Repository::open(root)
        .map_err(GitStop::from)
        .and_then(|repo| Work { remotes, repo, run }.go(task));
    let why = TALK.take().and_then(|talk| talk.stop);
    done.map_err(|stop| match (stop, why) {
        _ if run.is_stopped() => GitStop::Cancelled,
        (GitStop::Failed(_), Some(why)) => why,
        (stop, _) => stop,
    })
    .inspect_err(|stop| log::info!("git: not done: {}", kind(stop)))
}

/// What the log says of a stop: which one, without names of files, branches and servers.
fn kind(stop: &GitStop) -> String {
    let told = format!("{stop:?}");
    told.split(['(', ' ', '{'])
        .next()
        .unwrap_or_default()
        .into()
}

struct Work<'a> {
    remotes: &'a Remotes,
    repo: Repository,
    run: &'a GitRun,
}

/// The branch the working copy is on.
struct Here {
    /// `refs/heads/name`.
    full: String,
    name: String,
}

/// The branch on the server it follows.
struct Followed {
    remote: String,
    /// `refs/heads/name` there.
    there: String,
}

impl Work<'_> {
    fn go(&self, task: &GitTask) -> Result<GitDone, GitStop> {
        let none = GitDone::default();
        match task {
            GitTask::Switch { name, only_on } => {
                self.switch(name, only_on.as_deref()).map(|()| none)
            }
            GitTask::Create { name } => self.create(name).map(|()| none),
            GitTask::Delete { name, unmerged } => self.delete(name, *unmerged).map(|()| none),
            GitTask::Check => self.check().map(|()| none),
            GitTask::Pull => {
                self.check()?;
                Ok(GitDone {
                    pulled: self.take_in()?,
                    ..none
                })
            }
            GitTask::Push => Ok(GitDone {
                pushed: self.push()?,
                ..none
            }),
            GitTask::Sync => {
                let pulled = if self.followed()?.is_some() {
                    self.check()?;
                    self.take_in()?
                } else {
                    0
                };
                Ok(GitDone {
                    pulled,
                    pushed: self.push()?,
                })
            }
        }
    }

    /// The commit the working copy is at; none before the first one.
    fn at(&self) -> Result<Option<Commit<'_>>, GitStop> {
        match self.repo.head() {
            Ok(head) => Ok(Some(head.peel_to_commit()?)),
            Err(err) if err.code() == ErrorCode::UnbornBranch => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn here(&self) -> Result<Here, GitStop> {
        let head = self.repo.find_reference("HEAD")?;
        let full = head.symbolic_target()?.ok_or(GitStop::Detached)?;
        let name = full.strip_prefix("refs/heads/").ok_or(GitStop::Detached)?;
        Ok(Here {
            full: full.to_owned(),
            name: name.to_owned(),
        })
    }

    fn followed(&self) -> Result<Option<Followed>, GitStop> {
        let here = self.here()?;
        let of = |key| setting(&self.repo, &format!("branch.{}.{key}", here.name));
        Ok(match (of("remote"), of("merge")) {
            (Some(remote), Some(there)) if remote != "." => Some(Followed { remote, there }),
            _ => None,
        })
    }

    /// The server a branch that follows none belongs to.
    fn usual_server(&self) -> Result<String, GitStop> {
        let remotes = self.repo.remotes()?;
        let names: Vec<&str> = remotes.iter().flatten().collect();
        let usual = names.iter().find(|name| **name == "origin");
        match (usual, names.as_slice()) {
            (Some(name), _) | (None, [name]) => Ok((*name).to_owned()),
            _ => Err(GitStop::NoServer),
        }
    }

    /// Makes the files here those of `to`, unless one that isn't saved in a commit would go. The
    /// branch is moved after it.
    fn write(&self, to: &Commit<'_>) -> Result<(), GitStop> {
        let from = self.at()?.map(|commit| commit.tree()).transpose()?;
        let tree = to.tree()?;
        if from.as_ref().is_some_and(|from| from.id() == tree.id()) {
            return Ok(());
        }
        writes_as_git(&self.repo, from.as_ref(), &tree)?;
        if self.run.is_stopped() {
            return Err(GitStop::Cancelled);
        }
        let mut in_the_way = Vec::new();
        let written = {
            let mut options = CheckoutBuilder::new();
            options
                .safe()
                .notify_on(CheckoutNotificationType::CONFLICT)
                .notify(|_, path, _, _, _| {
                    in_the_way.extend(path.map(|path| path.display().to_string()));
                    true
                });
            self.repo
                .checkout_tree(tree.as_object(), Some(&mut options))
        };
        match written {
            Err(_) if !in_the_way.is_empty() => Err(GitStop::InTheWay(in_the_way)),
            other => Ok(other?),
        }
    }

    fn switch(&self, name: &str, only_on: Option<&str>) -> Result<(), GitStop> {
        at_rest(&self.repo)?;
        no_hooks(&self.repo, &["post-checkout"])?;
        not_used_elsewhere(&self.repo, name)?;
        let there = only_on.map(|server| format!("{server}/{name}"));
        let branch = match &there {
            Some(there) => self.repo.find_branch(there, BranchType::Remote)?,
            None => self.repo.find_branch(name, BranchType::Local)?,
        };
        let commit = branch.get().peel_to_commit()?;
        self.write(&commit)?;
        if let Some(there) = &there {
            let mut made = self.repo.branch(name, &commit, false)?;
            made.set_upstream(Some(there))?;
        }
        Ok(self.repo.set_head(&format!("refs/heads/{name}"))?)
    }

    fn create(&self, name: &str) -> Result<(), GitStop> {
        if !Branch::name_is_valid(name)? {
            return Err(GitStop::BadName(name.to_owned()));
        }
        at_rest(&self.repo)?;
        no_hooks(&self.repo, &["post-checkout"])?;
        if self.repo.find_branch(name, BranchType::Local).is_ok() {
            return Err(GitStop::Exists(name.to_owned()));
        }
        if let Some(commit) = self.at()? {
            self.repo.branch(name, &commit, false)?;
        }
        Ok(self.repo.set_head(&format!("refs/heads/{name}"))?)
    }

    fn delete(&self, name: &str, unmerged: bool) -> Result<(), GitStop> {
        let mut branch = self.repo.find_branch(name, BranchType::Local)?;
        if branch.is_head() {
            return Err(GitStop::UsedElsewhere(name.to_owned()));
        }
        not_used_elsewhere(&self.repo, name)?;
        if !unmerged {
            // As `git branch -d` has it: in the one it follows, else in the one shown.
            let tip = branch.get().peel_to_commit()?.id();
            let into = match branch.upstream() {
                Ok(followed) => Some(followed.get().peel_to_commit()?.id()),
                Err(_none) => self.at()?.map(|commit| commit.id()),
            };
            let merged = match into {
                Some(into) => into == tip || self.repo.graph_descendant_of(into, tip)?,
                None => false,
            };
            if !merged {
                return Err(GitStop::Unmerged(name.to_owned()));
            }
        }
        Ok(branch.delete()?)
    }

    fn check(&self) -> Result<(), GitStop> {
        let remote = match self.followed() {
            Ok(Some(followed)) => followed.remote,
            _ => self.usual_server()?,
        };
        let mut remote = self.repo.find_remote(&remote)?;
        let mut options = FetchOptions::new();
        options
            .remote_callbacks(self.callbacks())
            .proxy_options(proxy())
            // Within the same server only: the sign-in would go along to another one.
            .follow_redirects(RemoteRedirect::None);
        remote.fetch::<&str>(&[], Some(&mut options), None)?;
        keep(self.remotes, remote.url()?);
        Ok(())
    }

    /// Puts what the server had when it was last asked in the branch the working copy is on; how
    /// many commits that were.
    fn take_in(&self) -> Result<usize, GitStop> {
        at_rest(&self.repo)?;
        let here = self.here()?;
        self.followed()?.ok_or(GitStop::NoServer)?;
        let followed = self.repo.branch_upstream_name(&here.full)?;
        let theirs = self.repo.find_reference(followed.as_str()?)?;
        let theirs = theirs.peel_to_commit()?;
        let Some(mine) = self.at()? else {
            no_hooks(&self.repo, &["post-merge"])?;
            self.write(&theirs)?;
            let log = "pull: initial";
            self.repo.reference(&here.full, theirs.id(), false, log)?;
            return Ok(1);
        };
        let (ahead, behind) = self.repo.graph_ahead_behind(mine.id(), theirs.id())?;
        if behind == 0 {
            return Ok(0);
        }
        no_hooks(&self.repo, &["post-merge"])?;
        let (next, log) = if ahead == 0 {
            (theirs, "pull: Fast-forward")
        } else {
            let short = followed.as_str()?.trim_start_matches("refs/remotes/");
            let merged = self.merge(&here, &mine, &theirs, short)?;
            (merged, "pull: Merge made by Arke.")
        };
        self.write(&next)?;
        // Only from where it was: another program may have moved it meanwhile.
        (self.repo).reference_matching(&here.full, next.id(), true, mine.id(), log)?;
        Ok(behind)
    }

    /// The commit that joins the two, made beside the working copy: whether it fits is known
    /// before anything there is touched.
    fn merge(
        &self,
        here: &Here,
        mine: &Commit<'_>,
        theirs: &Commit<'_>,
        short: &str,
    ) -> Result<Commit<'_>, GitStop> {
        let repo = &self.repo;
        let own = format!("branch.{}.rebase", here.name);
        let rebases = setting(repo, &own).or_else(|| setting(repo, "pull.rebase"));
        let forward_only = ["pull.ff", "merge.ff"]
            .iter()
            .any(|name| setting(repo, name).is_some_and(|how| how == "only"));
        if forward_only || rebases.is_some_and(|how| !matches!(&*how, "false" | "no" | "off" | "0"))
        {
            return Err(GitStop::OtherWay);
        }
        if is_on(repo, "commit.gpgsign") {
            return Err(GitStop::Signed);
        }
        no_hooks(
            repo,
            &["pre-merge-commit", "prepare-commit-msg", "commit-msg"],
        )?;
        let me = repo.signature().map_err(|_none| GitStop::NoName)?;
        let mut merged = repo.merge_commits(mine, theirs, None)?;
        if merged.has_conflicts() {
            let mut names: Vec<String> = (merged.conflicts()?.flatten())
                .filter_map(|conflict| conflict.our.or(conflict.their).or(conflict.ancestor))
                .map(|entry| String::from_utf8_lossy(&entry.path).into_owned())
                .collect();
            names.dedup();
            return Err(GitStop::Conflicts(names));
        }
        let tree = repo.find_tree(merged.write_tree_to(repo)?)?;
        let text = format!("Merge remote-tracking branch '{short}'");
        let made = repo.commit(None, &me, &me, &text, &tree, &[mine, theirs])?;
        Ok(repo.find_commit(made)?)
    }

    /// Sends the branch the working copy is on; how many commits that were.
    fn push(&self) -> Result<usize, GitStop> {
        let repo = &self.repo;
        let here = self.here()?;
        let followed = self.followed()?;
        let own = format!("branch.{}.pushRemote", here.name);
        let remote = setting(repo, &own)
            .or_else(|| setting(repo, "remote.pushDefault"))
            .or_else(|| followed.as_ref().map(|followed| followed.remote.clone()));
        let remote = match remote {
            Some(remote) => remote,
            None => self.usual_server()?,
        };
        let there = match &followed {
            Some(followed) if followed.remote == remote => {
                let sends_there = setting(repo, "push.default")
                    .is_some_and(|how| matches!(&*how, "upstream" | "tracking"));
                if followed.there != here.full && !sends_there {
                    return Err(GitStop::OtherName {
                        mine: here.name,
                        theirs: followed.there.trim_start_matches("refs/heads/").to_owned(),
                    });
                }
                followed.there.clone()
            }
            _ => here.full.clone(),
        };
        let count = self.to_send(&remote)?;
        if count == 0 && followed.is_some() {
            return Ok(0);
        }
        no_hooks(repo, &["pre-push"])?;
        if is_on(repo, "push.gpgSign") {
            return Err(GitStop::Signed);
        }
        self.send(&remote, &format!("{}:{there}", here.full))?;
        if followed.is_none() {
            let name = there.trim_start_matches("refs/heads/");
            let mut branch = repo.find_branch(&here.name, BranchType::Local)?;
            branch.set_upstream(Some(&format!("{remote}/{name}")))?;
        }
        Ok(count)
    }

    /// How many commits of the branch the server doesn't have, as far as is known here.
    fn to_send(&self, remote: &str) -> Result<usize, GitStop> {
        let mut commits = self.repo.revwalk()?;
        commits.push_head()?;
        commits.hide_glob(&format!("refs/remotes/{remote}/*"))?;
        let mut count = 0;
        for id in commits {
            if self.run.is_stopped() {
                return Err(GitStop::Cancelled);
            }
            is_whole(&self.repo, &self.repo.find_commit(id?)?)?;
            count += 1;
        }
        Ok(count)
    }

    fn send(&self, remote: &str, what: &str) -> Result<(), GitStop> {
        let mut refused = None;
        {
            let mut remote = self.repo.find_remote(remote)?;
            let mut callbacks = self.callbacks();
            callbacks.push_update_reference(|_, why| {
                refused = why.map(str::to_owned);
                Ok(())
            });
            let mut options = PushOptions::new();
            options
                .remote_callbacks(callbacks)
                .proxy_options(proxy())
                .follow_redirects(RemoteRedirect::None);
            remote.push(&[what], Some(&mut options))?;
            keep(
                self.remotes,
                remote.pushurl()?.map_or_else(|| remote.url(), Ok)?,
            );
        }
        match refused {
            // Git's own words for it, whichever server says them.
            Some(why) if why.contains("fast-forward") || why.contains("fetch first") => {
                Err(GitStop::Behind)
            }
            Some(why) => Err(GitStop::Refused(why)),
            None => Ok(()),
        }
    }

    fn callbacks(&self) -> RemoteCallbacks<'_> {
        let mut callbacks = RemoteCallbacks::new();
        let mut web = WebLogin::default();
        callbacks.credentials(move |url, user, may| web.next(url, user, may));
        callbacks.transfer_progress(|_| !self.run.is_stopped());
        callbacks.sideband_progress(|_| !self.run.is_stopped());
        callbacks
    }
}

fn proxy<'a>() -> ProxyOptions<'a> {
    let mut proxy = ProxyOptions::new();
    proxy.auto();
    proxy
}

/// Signs in to a server over `https`: asked for again each time one is refused.
#[derive(Default)]
struct WebLogin {
    /// What there is to try, the best last; none before the first time.
    left: Option<Vec<(String, String)>>,
    tried: bool,
}

impl WebLogin {
    fn next(&mut self, url: &str, user: Option<&str>, may: CredentialType) -> Result<Cred, Error> {
        let stop = |stop: GitStop| {
            let err = Error::new(ErrorCode::Auth, ErrorClass::Http, stop.to_string());
            because(stop);
            Err(err)
        };
        let Some(place) = RemoteUrl::parse_input(url) else {
            return stop(GitStop::Failed(url.to_owned()));
        };
        let place = RemoteUrl {
            user: user.map(str::to_owned).or(place.user),
            ..place
        };
        // Not with the user's Windows sign-in, which is all some servers take: any repository
        // could name a server that only collects those.
        if !may.contains(CredentialType::USER_PASS_PLAINTEXT) {
            return stop(GitStop::Failed(RemoteError::LoginFailed.to_string()));
        }
        if place.scheme.is_unencrypted() && !is_loopback(&place.host) {
            return stop(GitStop::Failed(RemoteError::Insecure.to_string()));
        }
        let left = self.left.get_or_insert_with(|| logins(&place));
        if let Some((user, secret)) = left.pop() {
            self.tried = true;
            return Cred::userpass_plaintext(&user, &secret);
        }
        TALK.with_borrow(|talk| {
            if let Some(talk) = talk {
                talk.remotes.git.0.lock().remove(&server(&place));
            }
        });
        stop(GitStop::SignIn(Box::new(GitSignIn {
            url: place,
            key_file: None,
            why: if self.tried {
                RemoteError::LoginFailed
            } else {
                RemoteError::NeedsLogin
            },
        })))
    }
}

/// What Arke saves a sign-in for a Git server under.
fn saved_name(place: &RemoteUrl) -> String {
    format!("{TARGET_PREFIX}git:{}", server(place))
}

/// The sign-ins there are for the server of `place`, the best last: the one typed, Arke's own, and
/// those Git for Windows has saved.
fn logins(place: &RemoteUrl) -> Vec<(String, String)> {
    let talk = TALK.with_borrow(|talk| talk.as_ref().map(|talk| Arc::clone(&talk.remotes)));
    let Some(remotes) = talk else {
        return Vec::new();
    };
    let server = server(place);
    let typed = remotes.git.0.lock().get(&server).cloned();
    if let Some(GitLogin { user, secret, .. }) = typed {
        return vec![(user, secret)];
    }
    // As Git Credential Manager names them: by server, by user, and by the first folder where the
    // server is many (Azure DevOps).
    let (scheme, host) = server.split_once("://").unwrap_or(("https", &server));
    let first = place.path.split('/').find(|part| !part.is_empty());
    let mut names = vec![format!("git:{scheme}://{host}")];
    names.extend(first.map(|first| format!("git:{scheme}://{host}/{first}")));
    names.extend((place.user.as_ref()).map(|user| format!("git:{scheme}://{user}@{host}")));
    names.push(saved_name(place));
    let fits = |user: &str| place.user.as_deref().is_none_or(|named| named == user);
    let mut found: Vec<(String, String)> = Vec::new();
    for (user, secret) in names.iter().filter_map(|name| remotes.secrets.login(name)) {
        // A token's user name may be anything, so one of another name comes last, not never.
        let at = if fits(&user) { found.len() } else { 0 };
        if !found.contains(&(user.clone(), secret.clone())) {
            found.insert(at, (user, secret));
        }
    }
    found
}

/// Saves the sign-in typed for the server of `address`, now that it was taken.
fn keep(remotes: &Remotes, address: &str) {
    let Some(place) = RemoteUrl::parse_input(address).filter(|place| place.scheme.is_dav()) else {
        return;
    };
    let mut typed = remotes.git.0.lock();
    let Some(login) = typed.get_mut(&server(&place)) else {
        return;
    };
    if std::mem::take(&mut login.remember) {
        let login = login.clone();
        drop(typed);
        (remotes.secrets).save_login(&saved_name(&place), &login.user, &login.secret);
    }
}
