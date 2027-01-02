// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! How an item looks, the same whatever view draws it.
//!
//! [`Decoration::of`] works one out from the item, its name as shown and
//! what the view looked up for the items on screen ([`Marks`], once a frame): the name
//! and the words a search found in it, the icon, the shortcut arrow and the default app's badge,
//! the cloud state, what version control says of it and what other programs mark it with, its
//! tags (drawn by `tag_marks.rs`), whether the item is dimmed as hidden or faded as cut or for the
//! tags lit, and the tooltip of a name cut off. A view places
//! these parts and decides none of them, so a mark can't be in one view and missing in another.
//!
//! One is made for every item drawn, in every frame: it only puts together what is known, and
//! reads and asks nothing.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::Entry;
use arke_core::entry::CloudStatus;
use arke_core::filetype::FileKind;
use arke_core::index_query::{Clock, Query};
use arke_core::name_words::NameWords;
use arke_core::path::JoinName as _;
use arke_core::tags::Tag;
use arke_core::vcs::VcsStatus;
use gpui::{
    AnyElement, App, Context, Div, ObjectFit, Pixels, RenderImage, SharedString, Size, Stateful,
    div, img, prelude::*, size, svg,
};

use super::super::Explorer;
use super::super::cloud::States;
use super::super::details::{link_arrow, with_link_badge};
use super::super::ops::CutMarks;
use super::super::program_marks::ProgramMark;
use super::super::tagging::ItemTags;
use super::super::version_marks::Statuses;
use super::cells::{
    app_badge, bands, entry_icon, file_icon, folder_with_pictures, kind_icon, known_folder_icon,
    known_glyph, lists_shares, own_visual, own_visual_side, row_thumbnail, with_app_badge,
    with_thumbnail_badge,
};
use super::name_text::NameText;
use super::shells::in_icon_slot;
use crate::assets::Icon;
use crate::media::{ItemPicture, MediaKey};
use crate::shell::{KnownFolder, SystemIcon};
use crate::theme;

/// How much shows of an item cut and not pasted yet, and of a hidden picture, like Explorer's.
const FADED: f32 = 0.5;

/// What a view looked up for the items it draws, once a frame, in the order it draws them.
#[derive(Default)]
pub(crate) struct Marks {
    /// The folder is a server, and its items are its shares.
    pub(in crate::explorer) shares: bool,
    /// Their thumbnails and own icons, once loaded.
    pub(in crate::explorer) images: Vec<Option<ItemPicture>>,
    /// The icons of the apps that open them ([`Explorer::badges_for`]); none where the icons are
    /// too small to carry one.
    pub(in crate::explorer) apps: Vec<Option<Arc<RenderImage>>>,
    /// What the symbolic links to files among them lead to ([`Explorer::link_targets`]).
    pub(in crate::explorer) targets: Vec<Option<Entry>>,
    /// Which of them are known folders ([`Explorer::known_folders`]).
    pub(in crate::explorer) known: Vec<Option<KnownFolder>>,
    /// Which of them are cut and not pasted yet.
    pub(in crate::explorer) cut: Vec<bool>,
    /// The files among them can't be chosen (a picker of folders).
    pub(in crate::explorer) no_files: bool,
    pub(in crate::explorer) cloud: CloudMarks,
    /// What Git or Subversion says of the items of the folder shown (`version_marks.rs`).
    pub(in crate::explorer) versions: Statuses,
    /// What other programs mark them with (`program_marks.rs`); empty when none does.
    pub(in crate::explorer) programs: Vec<Vec<ProgramMark>>,
    /// Which of them need a password to be taken out of their archive (empty outside of one).
    pub(in crate::explorer) locked: Vec<bool>,
    /// The words searched for, to mark in their names; `None` without a search.
    pub(in crate::explorer) words: Option<NameWords>,
    /// What they show of tags ([`Explorer::tag_marks`]); empty when none does.
    pub(in crate::explorer) tags: Vec<ItemTags>,
}

impl Marks {
    /// Those of a list whose items aren't in a folder: nothing says more of them than their
    /// pictures, which of them are cut, and the words searched for.
    pub(crate) fn plain(
        images: Vec<Option<ItemPicture>>,
        cut: Vec<bool>,
        words: Option<NameWords>,
    ) -> Self {
        Self {
            images,
            cut,
            words,
            ..Self::default()
        }
    }
}

/// Where the items' cloud states come from.
#[derive(Default)]
pub(in crate::explorer) enum CloudMarks {
    /// Nowhere: the column view's levels above, whose folder isn't scanned and whose names have
    /// no room for a badge.
    #[default]
    Unread,
    /// The folder shown: whether it is in a sync root, and what its scan found.
    Listed(bool, States),
    /// The same, for search hits. Only those right in the folder shown were scanned: one from
    /// another folder shows what its attributes alone tell, that it is online-only, and not a
    /// check it may not deserve.
    Found(bool, States),
}

impl CloudMarks {
    fn of(&self, entry: &Entry) -> Option<CloudStatus> {
        let (scanned, states) = match self {
            Self::Unread => return None,
            Self::Listed(in_cloud, states) => (*in_cloud, states),
            Self::Found(in_cloud, states) => (*in_cloud && !is_nested(entry), states),
        };
        entry.cloud_status(scanned, states.get(&entry.name).copied())
    }
}

/// What a file may be read for.
#[derive(Clone, Copy)]
pub(in crate::explorer) struct Reads {
    /// Its thumbnail and its own icon ([`Explorer::media_ok`]).
    pub(in crate::explorer) pictures: bool,
    /// What takes many reads: the pictures a folder holds, every picture's header
    /// ([`Explorer::media_is_local`]).
    pub(in crate::explorer) freely: bool,
    /// It will never be read, so nothing is to be waited for ([`Explorer::network_unread`]).
    pub(in crate::explorer) never: bool,
}

impl Reads {
    const NONE: Self = Self {
        pictures: false,
        freely: false,
        never: true,
    };
}

/// Whether `entry` is named by its path: it is in a folder below the one listed or searched.
fn is_nested(entry: &Entry) -> bool {
    arke_core::tree::parent(&entry.name).is_some()
}

/// The icon an item is drawn with.
enum ItemIcon {
    /// A server's share.
    Share,
    /// A folder with the first pictures it holds (#324).
    Pictures(Arc<RenderImage>),
    /// One of the user's own folders (Desktop, Downloads...), with Arke's icon for it (#915).
    Known(KnownFolder),
    /// A thumbnail, the icon Windows has for its type, or the one the user gave the folder.
    Own(Arc<RenderImage>),
    /// The icon in the file itself, a program's or a shortcut's, drawn as big as a thumbnail
    /// (#2315).
    OwnIcon(Arc<RenderImage>),
    /// Arke's icon for the type of what a symbolic link leads to (#1854).
    Target(Entry),
    /// Arke's icon for its type.
    Type,
}

/// How one item looks (see the module docs).
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent marks of one item, not a state machine"
)]
pub(crate) struct Decoration {
    /// The item, for the marks noted in tests.
    #[cfg(test)]
    item: Arc<str>,
    name: SharedString,
    /// The bytes of `name` that have the words searched for.
    found: Vec<Range<usize>>,
    icon: ItemIcon,
    /// A symlink or junction, which gets Explorer's shortcut arrow.
    link: bool,
    /// A `.lnk`, whose icon has the arrow already, but not its target's thumbnail when it shows that
    /// instead (#1660): then it gets the arrow too ([`Self::shows_target`]).
    shortcut: bool,
    app: Option<Arc<RenderImage>>,
    cloud: Option<CloudStatus>,
    version: Option<VcsStatus>,
    programs: Vec<ProgramMark>,
    locked: bool,
    hidden: bool,
    cut: bool,
    /// Can't be chosen ([`Marks::no_files`]).
    greyed: bool,
    tags: ItemTags,
    /// Told whether the name was drawn whole ([`NameText::telling`]).
    whole: Option<Rc<Cell<bool>>>,
}

impl Explorer {
    /// What the items `items` of the list shown (indexes into `entries`, named `names`) are
    /// decorated by; `images` are their pictures. Their thumbnails and their icons are drawn as
    /// wide as `sizes` says, in that order.
    pub(super) fn marks(
        &mut self,
        entries: &[Entry],
        names: &[Arc<str>],
        items: impl Iterator<Item = usize> + Clone,
        images: Vec<Option<ItemPicture>>,
        sizes: (Pixels, Pixels),
        cx: &mut Context<Self>,
    ) -> Marks {
        let apps = self.badges_for(entries, items.clone(), &images, sizes, cx);
        if self.search.mode {
            let root = self.list_root().map_or_default(Path::to_path_buf);
            let hits: Vec<Entry> = items.filter_map(|ix| entries.get(ix).cloned()).collect();
            return Marks {
                apps,
                ..self.hit_marks(&root, &hits, images, cx)
            };
        }
        let here = self.current_path();
        Marks {
            shares: lists_shares(here),
            images,
            apps,
            targets: self.link_targets(here, entries, items.clone(), cx),
            tags: here.map_or_default(|here| {
                let drawn = items.clone().filter_map(|ix| entries.get(ix));
                self.tag_marks(here, drawn, cx)
            }),
            known: self.known_folders(here, entries, items, cx),
            programs: self.program_marks_of(names),
            cut: self.cut_flags(names, cx),
            no_files: self.greys_files(),
            cloud: CloudMarks::Listed(
                here.is_some_and(|p| self.in_cloud(p)),
                self.cloud.snapshot(),
            ),
            versions: self.version_marks.snapshot(),
            locked: self.locked_flags(names),
            words: self.searched_words(),
        }
    }

    /// How many states `entry` of the list shown has after its name
    /// ([`Decoration::state_badges`]), `in_cloud` when the folder shown is in a sync root.
    pub(super) fn states_of(&self, entry: &Entry, in_cloud: bool) -> usize {
        if self.search.mode {
            // What [`Self::hit_marks`] gives them.
            let here = self.list_root() == self.current_path();
            let scanned = here && in_cloud && !is_nested(entry);
            let version = here && self.version_marks.of(&entry.name).is_some();
            return usize::from(entry.cloud_status(scanned, None).is_some()) + usize::from(version);
        }
        let clouded = entry.cloud_status(in_cloud, None).is_some();
        let ours = self.version_marks.marks(&entry.name);
        usize::from(clouded || self.is_locked(&entry.name))
            + usize::from(self.version_marks.of(&entry.name).is_some())
            + self.program_marks.count(&entry.name, ours, clouded)
    }

    /// What [`Self::states_of`] an item comes from, besides the listing: another number once an
    /// item may have more of them, or fewer.
    pub(super) const fn states_stamp(&self) -> (u64, u64, u64) {
        (
            self.version_marks.revision(),
            self.program_marks.revision(),
            self.facts_revision(),
        )
    }

    /// The words typed in the search box, as they are looked for in names: in the folder's own
    /// filtered list and in search results alike.
    fn searched_words(&self) -> Option<NameWords> {
        if !self.search.mode && !self.is_filtering() {
            return None;
        }
        searched_words(&self.query)
    }

    /// What the search hits `hits`, named by their path below `root`, are decorated by; `images`
    /// are their pictures.
    pub(super) fn hit_marks(
        &mut self,
        root: &Path,
        hits: &[Entry],
        images: Vec<Option<ItemPicture>>,
        cx: &mut Context<Self>,
    ) -> Marks {
        // "Search in this folder" looks in another folder than the one shown, and a search of the
        // whole PC has no root: no hit of theirs was scanned.
        let here = self.current_path() == Some(root);
        if here && self.in_cloud(root) {
            let listed: Vec<Entry> = hits.iter().filter(|e| !is_nested(e)).cloned().collect();
            self.cloud_rows_shown(&listed, 0..listed.len(), cx);
        }
        Marks {
            images,
            targets: self.link_targets(Some(root), hits, 0..hits.len(), cx),
            known: self.known_folders(Some(root), hits, 0..hits.len(), cx),
            cut: self.hits_cut(root, hits, cx),
            no_files: self.greys_files(),
            cloud: CloudMarks::Found(here && self.in_cloud(root), self.cloud.snapshot()),
            versions: if here {
                self.version_marks.snapshot()
            } else {
                Statuses::default()
            },
            words: self.searched_words(),
            tags: self.tag_marks(root, hits.iter(), cx),
            ..Marks::default()
        }
    }

    /// What the files of the list below `root` may be read for, as far as their place says for all
    /// of them: nothing yet for a search of the whole PC (no root), whose hits are on any drive.
    pub(in crate::explorer) fn reads_below(
        &self,
        root: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Reads> {
        (!root.as_os_str().is_empty()).then(|| self.reads_at(root, cx))
    }

    fn reads_at(&self, path: &Path, cx: &mut Context<Self>) -> Reads {
        Reads {
            pictures: self.media_ok(path, cx),
            freely: self.media_is_local(path, cx),
            never: self.network_unread(path, cx),
        }
    }

    /// What `entry`'s file may be read for; `below` is what [`Self::reads_below`] says.
    pub(in crate::explorer) fn reads_of(
        &self,
        root: &Path,
        entry: &Entry,
        below: Option<Reads>,
        cx: &mut Context<Self>,
    ) -> Reads {
        if self.search.mode {
            let path = root.join_name(&*entry.name);
            // The index may be behind on which files are only in the cloud, and reading one for
            // its picture would download it: there only the folder shown is sure.
            if is_nested(entry) && self.in_cloud(&path) {
                return Reads::NONE;
            }
            return below.unwrap_or_else(|| self.reads_at(&path, cx));
        }
        below.unwrap_or(Reads::NONE)
    }

    /// The icons of their own that search hits show once loaded (a program's, the one the user
    /// gave a folder, Windows' for a type), as the rows of their folders do.
    pub(super) fn hit_icons(
        &mut self,
        root: &Path,
        hits: &[Entry],
        cx: &mut Context<Self>,
    ) -> Vec<Option<ItemPicture>> {
        let below = self.reads_below(root, cx);
        let keys: Vec<Option<MediaKey>> = hits
            .iter()
            .map(|hit| {
                let read = self.reads_of(root, hit, below, cx).pictures;
                self.row_icon(root, root.join_name(&*hit.name), hit, read, cx)
            })
            .collect();
        let view = cx.entity_id();
        self.media
            .update(cx, |m, cx| m.pictures(view, &keys, None, cx))
    }

    /// The icon of its own, or the thumbnail where rows have them, that the row of `entry`, at
    /// `path` in or below `root`, shows once it is loaded. Only if the file may be `read` for it,
    /// otherwise its type's, which reads no file.
    pub(in crate::explorer) fn row_icon(
        &self,
        root: &Path,
        path: PathBuf,
        entry: &Entry,
        read: bool,
        cx: &mut Context<Self>,
    ) -> Option<MediaKey> {
        let thumbs = self.row_thumbs();
        let key = if read {
            self.media.update(cx, |media, cx| {
                // A shortcut to a picture shows the picture (#1660).
                let leads_to =
                    thumbs.and_then(|thumbs| media.shortcut_key(&path, entry, thumbs, cx));
                leads_to.or_else(|| media.shown_key(path, entry, thumbs, cx))
            })
        } else {
            let shows = thumbs.is_some_and(|thumbs| thumbs.of(entry).is_some());
            MediaKey::unread(root, entry, shows)
        };
        let side = f32::from(theme::icon());
        let px = crate::media::icon_source_px(side, self.measured.ui_scale);
        key.map(|key| key.with_icon_px(px))
    }

    /// Which of the search hits are cut and not pasted yet: each is asked with its own folder,
    /// which the cut items are marked with. Nothing is, usually, and then none is asked.
    fn hits_cut(&self, root: &Path, hits: &[Entry], cx: &App) -> Vec<bool> {
        if !cx.has_global::<CutMarks>() {
            return Vec::new();
        }
        hits.iter()
            .map(|hit| {
                let name: Arc<str> = Arc::from(arke_core::tree::leaf(&hit.name));
                root.join_name(&*hit.name)
                    .parent()
                    .is_some_and(|dir| self.cut_flags_in(dir, &[name], cx) == [true])
            })
            .collect()
    }

    /// How `entry`, the `k`th item `marks` are of, looks.
    pub(in crate::explorer) fn decoration(
        &self,
        k: usize,
        entry: &Entry,
        marks: &Marks,
    ) -> Decoration {
        Decoration::of(k, entry, self.shown_name_of(entry), marks)
    }
}

/// The words of `query`, typed in a search box, as they are looked for in names.
fn searched_words(query: &str) -> Option<NameWords> {
    // The clock only shifts date ranges, which aren't in the names.
    NameWords::of(&Query::parse(query, Clock::default()).text)
}

/// The bytes of `shown`, `entry`'s name as shown, that have `words`. They are looked for in the
/// whole name, as the search did: a word may run into an extension that is hidden.
fn found_in(words: &NameWords, entry: &Entry, shown: &str) -> Vec<Range<usize>> {
    let whole = arke_core::tree::leaf(entry.shown_name());
    if !whole.starts_with(shown) {
        return words.find(shown);
    }
    words
        .find(whole)
        .into_iter()
        .filter(|found| found.start < shown.len())
        .map(|found| found.start..found.end.min(shown.len()))
        .collect()
}

impl Decoration {
    /// How `entry`, the `k`th item `marks` are of and shown as `name`, looks.
    pub(crate) fn of(k: usize, entry: &Entry, name: SharedString, marks: &Marks) -> Self {
        let image = marks.images.get(k).cloned().flatten();
        let icon = match (image, marks.known.get(k).copied().flatten()) {
            _ if marks.shares => ItemIcon::Share,
            // A plain folder only gets an image for its pictures: a custom icon makes it another
            // kind of folder, and a known folder shows its own icon.
            (Some(pictures), None) if MediaKey::shows_pictures(entry) => {
                ItemIcon::Pictures(pictures.image)
            }
            (Some(own), _) if own.own_icon => ItemIcon::OwnIcon(own.image),
            (Some(own), _) => ItemIcon::Own(own.image),
            (None, Some(kind)) if known_glyph(kind).is_some() => ItemIcon::Known(kind),
            (None, _) => marks
                .targets
                .get(k)
                .cloned()
                .flatten()
                .map_or(ItemIcon::Type, ItemIcon::Target),
        };
        let tags = marks.tags.get(k).cloned().unwrap_or_default();
        let found = marks
            .words
            .as_ref()
            .map_or_default(|words| found_in(words, entry, &name));
        let cloud = marks.cloud.of(entry);
        let programs = marks.programs.get(k).into_iter().flatten();
        let programs = programs.filter(|mark| !(mark.of_cloud && cloud.is_some()));
        Self {
            #[cfg(test)]
            item: Arc::clone(&entry.name),
            name,
            found,
            icon,
            link: entry.is_link(),
            shortcut: entry.extension() == "lnk",
            app: marks.apps.get(k).cloned().flatten(),
            cloud,
            version: marks.versions.get(&entry.name).copied(),
            programs: programs.cloned().collect(),
            locked: marks.locked.get(k).copied().unwrap_or(false),
            hidden: entry.dimmed(),
            cut: marks.cut.get(k).copied().unwrap_or(false),
            greyed: marks.no_files && !entry.is_dir_like(),
            whole: None,
            tags,
        }
    }

    #[cfg(test)]
    fn drew(&self, mark: impl Into<String>) {
        drawn::mark(&self.item, mark);
    }

    /// Told `whole` once the name was drawn whole, for the tip on the item (`hover_info.rs`).
    pub(in crate::explorer) fn telling(mut self, whole: Rc<Cell<bool>>) -> Self {
        self.whole = Some(whole);
        self
    }

    /// Its own tags, which the bookmarks tell by color alone.
    pub(in crate::explorer) fn own_tags(&self) -> &[Tag] {
        &self.tags.tags
    }

    /// What it shows of tags.
    pub(super) fn tags(&self) -> &ItemTags {
        #[cfg(test)]
        {
            if let Some(words) = self.tags.words() {
                self.drew(words);
            }
            if let Some(holds) = &self.tags.holds {
                self.drew(format!("holds {}", holds.count));
            }
        }
        &self.tags
    }

    /// What a screen reader reads of its tags, and of those it is lit for.
    pub(in crate::explorer) fn spoken_tags(&self) -> Vec<String> {
        let holds = self.tags.holds.as_ref().map(|holds| holds.text(true));
        self.tags.words().into_iter().chain(holds).collect()
    }

    /// The name as shown: a folder's localized one (#370), without the extension while they are
    /// hidden, and never a shortcut's (#889).
    pub(in crate::explorer) fn name(&self) -> SharedString {
        #[cfg(test)]
        self.drew(format!("name: {}", self.name));
        self.name.clone()
    }

    /// [`Self::name`] as the views draw it, with the words searched for marked.
    pub(crate) fn name_text(&self) -> NameText {
        self.marked_name(theme::found_wash())
    }

    /// [`Self::name_text`] over the shade on a picture, which is dark in every theme.
    pub(super) fn name_on_picture(&self) -> NameText {
        self.marked_name(theme::video_wash())
    }

    fn marked_name(&self, wash: gpui::Rgba) -> NameText {
        #[cfg(test)]
        if !self.found.is_empty() {
            let words: Vec<&str> = self.found.iter().map(|at| &self.name[at.clone()]).collect();
            self.drew(format!("found: {}", words.join("|")));
        }
        NameText::new(self.name(), self.found.clone(), wash).telling(self.whole.clone())
    }

    /// `el`, the item's row or tile, in a hidden item's color if it is one, translucent while it
    /// is cut or can't be chosen, and faded while tags it doesn't have are lit.
    pub(crate) fn dress<E: Styled>(&self, el: E) -> E {
        #[cfg(test)]
        {
            if self.hidden {
                self.drew("dimmed");
            }
            if self.cut {
                self.drew("cut");
            }
            if self.greyed {
                self.drew("greyed");
            }
            if self.tags.shows.is_some() {
                self.drew("faded for tags");
            }
        }
        let el = el.text_color(if self.hidden {
            theme::text_subtle()
        } else {
            theme::text()
        });
        let cut = (self.cut || self.greyed).then_some(FADED);
        match (cut, self.tags.shows) {
            (None, None) => el,
            (Some(shows), None) | (None, Some(shows)) => el.opacity(shows),
            (Some(cut), Some(shows)) => el.opacity(cut.min(shows)),
        }
    }

    /// `picture`, which fills the item's tile on the photo wall, faded for a hidden item: the name
    /// only shows under the pointer there, so its color says nothing. One that is cut too is faded
    /// with its whole tile already.
    pub(super) fn fade_hidden<E: Styled>(&self, picture: E) -> E {
        if !self.hidden || self.cut || self.greyed {
            return picture;
        }
        #[cfg(test)]
        self.drew("faded picture");
        picture.opacity(FADED)
    }

    /// A link's shortcut arrow over a picture that fills its tile, as big as on an icon `icon`
    /// wide.
    pub(super) fn arrow_on_picture(&self, icon: Pixels) -> Option<Div> {
        // Only asked for an item whose picture fills its tile: a shortcut's is its target's.
        (self.link || self.shortcut).then(|| {
            #[cfg(test)]
            self.drew("link arrow");
            div()
                .absolute()
                .left(theme::s_6())
                .bottom(theme::s_6())
                .child(link_arrow(icon))
        })
    }

    /// The icon of the app that opens it, `side` wide, over a picture that fills its tile (#1864).
    pub(super) fn app_on_picture(&self, side: Pixels) -> Option<Div> {
        let app = self.app.clone()?;
        #[cfg(test)]
        self.drew("app badge");
        Some(app_badge(app, side))
    }

    /// Whether it shows the icon in the file itself ([`ItemIcon::OwnIcon`]).
    pub(super) const fn shows_own_icon(&self) -> bool {
        matches!(self.icon, ItemIcon::OwnIcon(_))
    }

    /// Whether the file's own icon is one Windows has only small, not to be stretched.
    pub(super) fn has_small_icon(&self) -> bool {
        matches!(&self.icon, ItemIcon::OwnIcon(image) if crate::media::is_small_art(image))
    }

    /// The item's own picture, if that is what it shows ([`ItemIcon::Own`]).
    pub(super) fn picture(&self) -> Option<&Arc<RenderImage>> {
        if let ItemIcon::Own(image) = &self.icon {
            Some(image)
        } else {
            None
        }
    }

    /// The item's icon, `icon` wide, or its thumbnail, `image` wide, on a display scaled by
    /// `scale`: with the shortcut arrow of a symlink or junction, and the icon of the app that
    /// opens it on one of Arke's own type icons (#280) or on the thumbnail (#1864).
    pub(crate) fn visual(
        &self,
        entry: &Entry,
        image: Pixels,
        icon: Pixels,
        scale: f32,
    ) -> AnyElement {
        let arrow = self.link || self.shows_target();
        #[cfg(test)]
        self.drew_icon(icon, arrow);
        // How wide it is drawn, for the arrow in its corner.
        let side = match &self.icon {
            ItemIcon::OwnIcon(_) => image,
            _ => icon,
        };
        let visual = match &self.icon {
            ItemIcon::Share => crate::assets::tinted(Icon::NetDrive, icon, theme::text_muted()),
            ItemIcon::Pictures(pictures) => folder_with_pictures(Arc::clone(pictures), icon),
            ItemIcon::Known(kind) => known_visual(entry, *kind, icon),
            ItemIcon::Own(own) => {
                own_visual(Arc::clone(own), own_visual_side(own, image, icon, scale))
            }
            ItemIcon::OwnIcon(own) => file_icon(Arc::clone(own), image),
            ItemIcon::Target(target) => entry_icon(target, icon),
            ItemIcon::Type => entry_icon(entry, icon),
        };
        let own = match &self.icon {
            ItemIcon::Own(own) => Some((own, own_visual_side(own, image, icon, scale))),
            _ => None,
        };
        let visual = if arrow {
            let blank = own.map_or_default(|(own, side)| bands(own, size(side, side)));
            with_link_badge(visual, side, blank)
        } else {
            visual
        };
        let app = self.app.clone();
        match own {
            // A type's own icon from the system shows the app already: it is given none.
            Some((own, side)) => with_thumbnail_badge(visual, app, own, side),
            None => with_app_badge(visual, app, icon),
        }
    }

    /// What a row shows in its `slot` ([`super::shells::icon_slot`]): the item's thumbnail, as big
    /// as fits there, with the arrow a link's or shortcut's has (#1376), or its icon as in
    /// [`Self::visual`].
    pub(crate) fn in_row(&self, entry: &Entry, slot: Size<Pixels>, scale: f32) -> AnyElement {
        let icon = theme::icon();
        let wide = slot.width > icon;
        let thumbnail = self
            .picture()
            .filter(|own| wide && own_visual_side(own, slot.width, icon, scale) > icon);
        let Some(thumbnail) = thumbnail else {
            let visual = self.visual(entry, icon, icon, scale);
            return if wide {
                in_icon_slot(slot, visual).into_any_element()
            } else {
                visual
            };
        };
        let arrow = self.link || self.shows_target();
        #[cfg(test)]
        self.drew_icon(icon, arrow);
        let picture = row_thumbnail(Arc::clone(thumbnail), slot);
        if arrow {
            with_link_badge(picture, icon, bands(thumbnail, slot))
        } else {
            picture
        }
    }

    /// Whether the item is a shortcut that shows its target's thumbnail (#1660) rather than its own
    /// icon. The shortcut's icon has the arrow in it; the thumbnail gets it drawn over it.
    const fn shows_target(&self) -> bool {
        self.shortcut && matches!(&self.icon, ItemIcon::Own(_))
    }

    #[cfg(test)]
    fn drew_icon(&self, icon: Pixels, arrow: bool) {
        match &self.icon {
            ItemIcon::Share => self.drew("icon: share"),
            ItemIcon::Pictures(_) => self.drew("icon: pictures"),
            ItemIcon::Known(kind) => self.drew(format!("icon: {kind:?}")),
            ItemIcon::Own(_) | ItemIcon::OwnIcon(_) => self.drew("icon: own"),
            ItemIcon::Target(target) => self.drew(format!("icon: as {}", target.name)),
            ItemIcon::Type => self.drew("icon: type"),
        }
        if arrow {
            self.drew("link arrow");
        }
        if self.app.is_some() && super::cells::app_badge_side(icon).is_some() {
            self.drew("app badge");
        }
    }

    /// The cloud state after the name, like Explorer: a cloud for online-only; inside sync roots a
    /// check for local files, a filled one for "Always keep on this device", arrows while syncing
    /// and a warning for files that aren't synced. In an archive, which is in no cloud, a lock for
    /// what needs the password.
    fn cloud_badge(&self) -> Option<Badge> {
        use CloudStatus as S;
        Some(if self.locked {
            #[cfg(test)]
            self.drew("locked");
            (Icon::Lock, theme::text_subtle(), t!("archive.locked"))
        } else {
            let status = self.cloud?;
            #[cfg(test)]
            self.drew(format!("cloud: {status:?}"));
            match status {
                S::OnlineOnly => (Icon::Cloud, theme::text_subtle(), t!("cloud.online_only")),
                S::Local => (Icon::CloudLocal, theme::synced(), t!("cloud.local")),
                S::Pinned => (Icon::CheckFill, theme::synced(), t!("cloud.pinned")),
                S::Syncing => (Icon::CloudSyncing, theme::syncing(), t!("cloud.syncing")),
                S::NotSynced => (Icon::CloudError, theme::danger(), t!("cloud.not_synced")),
            }
        })
    }

    /// What Git or Subversion says of the item: that it is as it was committed, was changed, is
    /// new, or has a conflict to solve. An ignored one has no mark, nor has one that can't be told.
    /// The check has no frame, so those that stand out are the work there is.
    fn version_badge(&self) -> Option<Badge> {
        use VcsStatus as V;
        let status = self.version?;
        #[cfg(test)]
        self.drew(format!("version: {status:?}"));
        let (icon, color) = match status {
            V::Unchanged => (Icon::Check, theme::synced()),
            V::Untracked => (Icon::VersionUntracked, theme::text_muted()),
            V::Added => (Icon::VersionAdded, theme::synced()),
            V::Modified => (Icon::VersionModified, theme::diff_changed()),
            V::Conflicted => (Icon::VersionConflict, theme::danger()),
        };
        Some((icon, color, version_words(status)))
    }

    /// The item's states after its name: with version control, in the cloud, then what other
    /// programs mark it with. Hover names each; of a program's, whose it is, as only the picture
    /// is known.
    pub(super) fn state_badges(&self, ix: usize) -> impl Iterator<Item = Stateful<Div>> + use<> {
        let own = [self.version_badge(), self.cloud_badge()]
            .into_iter()
            .flatten()
            .map(|(icon, color, tip)| {
                let picture = svg()
                    .path(icon.path())
                    .size(theme::icon())
                    .text_color(color);
                (
                    SharedString::from(tip.into_owned()),
                    picture.into_any_element(),
                )
            });
        let programs = self.programs.iter().map(|mark| {
            #[cfg(test)]
            self.drew(format!("marked by {}", mark.program));
            let picture = img(Arc::clone(&mark.picture))
                .size(theme::icon())
                .object_fit(ObjectFit::Contain);
            (mark.program.clone(), picture.into_any_element())
        });
        let badges: Vec<(SharedString, AnyElement)> = own.chain(programs).collect();
        badges
            .into_iter()
            .enumerate()
            .map(move |(nth, (tip, picture))| {
                div()
                    .id((SharedString::from(format!("state-badge-{nth}")), ix))
                    .flex_none()
                    .tooltip(crate::workspace::tooltip(tip))
                    .child(picture)
            })
    }

    /// [`Self::state_badges`] for a tile, where a picture may lie under them: each on a small
    /// round surface of its own, as the play mark is, so it reads on any photo.
    pub(super) fn states_on_tile(&self, ix: usize) -> impl Iterator<Item = Stateful<Div>> + use<> {
        self.state_badges(ix).map(|badge| {
            badge
                .size(theme::s_20())
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::R_FULL)
                .bg(theme::overlay())
                .shadow(theme::elev_tooltip())
        })
    }
}

/// A state's icon, its color, and its name.
type Badge = (Icon, gpui::Rgba, Cow<'static, str>);

/// What `status` is called.
pub(super) fn version_words(status: VcsStatus) -> Cow<'static, str> {
    match status {
        VcsStatus::Unchanged => t!("version.unchanged"),
        VcsStatus::Untracked => t!("version.untracked"),
        VcsStatus::Added => t!("version.added"),
        VcsStatus::Modified => t!("version.modified"),
        VcsStatus::Conflicted => t!("version.conflicted"),
    }
}

/// A known folder's icon (#915); the plain folder's for one without an icon of its own.
fn known_visual(entry: &Entry, kind: KnownFolder, icon: Pixels) -> AnyElement {
    let name = Arc::clone(&entry.name);
    let own = move || {
        known_folder_icon(kind, icon).map_or_else(
            || kind_icon(FileKind::Folder, icon),
            |known| {
                known
                    .debug_selector(move || format!("known-icon:{name}:{kind:?}"))
                    .into_any_element()
            },
        )
    };
    crate::system_look::icon(|| SystemIcon::Known(kind), icon, own)
}

/// Tests: the marks the views drew of each item, noted where each is drawn, so a view that leaves
/// one out is told from one that draws it (the window has no text or opacity to read back).
#[cfg(test)]
pub(crate) mod drawn {
    use std::cell::RefCell;
    use std::collections::{BTreeMap, BTreeSet};

    /// The marks drawn, by the item's file name.
    pub(crate) type Drawn = BTreeMap<String, BTreeSet<String>>;

    thread_local! {
        static DRAWN: RefCell<Drawn> = RefCell::default();
    }

    /// `mark` was drawn of the item named `name` (a nested row's path stands for its file).
    pub(in crate::explorer) fn mark(name: &str, mark: impl Into<String>) {
        let item = arke_core::tree::leaf(name).to_owned();
        DRAWN.with_borrow_mut(|drawn| drawn.entry(item).or_default().insert(mark.into()));
    }

    /// What was drawn since it was last taken.
    pub(crate) fn take() -> Drawn {
        DRAWN.take()
    }
}
