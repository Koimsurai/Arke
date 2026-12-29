// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Another program's Open or Save window, taken to a folder (#1740).
//!
//! The window is Windows' own, whichever program shows it, and it has an address bar. This does
//! what a person does there: a click on the bar's empty end, the folder's path, Enter, and back to
//! where the cursor was. Everything is a window message, so nothing is loaded into the program,
//! the clipboard stays as it is, and keys still held from the shortcut don't mix in. The box with
//! the file's name is never written to: what was typed there stays, and nothing is opened or saved.
//!
//! Left alone: windows without that address bar (the old Open window, a tree of folders, a window
//! a program draws itself), and those of a program running as administrator, which Windows lets
//! no ordinary program write to.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use arke_core::wide;
use parking_lot::Mutex;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GUITHREADINFO, GW_HWNDNEXT, GetClientRect, GetForegroundWindow,
    GetGUIThreadInfo, GetParent, GetWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SetForegroundWindow,
    WM_GETTEXT, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NEXTDLGCTL, WM_NULL,
    WM_SETTEXT,
};
use windows::core::BOOL;

use super::takeover::{class_name, cloaked, window_pid};

/// The class of every dialog window.
const DIALOG: &str = "#32770";
/// The address bar as folders to click on, and what it lies in.
const CRUMBS: &str = "ToolbarWindow32";
const CRUMBS_PARENT: &str = "Breadcrumb Parent";
/// What the address bar lies in as a whole, as folders or as a box to type in.
const ADDRESS_BAND: &str = "msctls_progress32";
const EDIT: &str = "Edit";

/// How long the program gets for each step. It answers in milliseconds; one that is busy for
/// longer than this is left as it is.
const PATIENCE: Duration = Duration::from_secs(2);
/// Between two looks at whether the program has done a step.
const LOOK_AGAIN: Duration = Duration::from_millis(5);

/// Set while a dialog is being taken somewhere: a second press meanwhile does nothing.
static UNDER_WAY: Mutex<()> = Mutex::new(());

/// Why a dialog stayed where it is.
#[derive(Debug, PartialEq, Eq)]
pub enum Stayed {
    /// There is no such folder (any more), or its drive can't be reached.
    NoFolder,
    /// Windows doesn't let Arke write to the program: it runs as administrator.
    NotAllowed,
    /// The address bar didn't open or didn't take the path.
    NoAnswer,
    /// The last press is still being carried out.
    UnderWay,
}

/// An Open or Save window with an address bar.
#[derive(Debug)]
pub struct FileDialog {
    window: isize,
    /// It lies behind Arke's window, and comes to the front to show the folder.
    behind: bool,
}

/// The Open or Save window in use: the window in front or, when that is Arke's, the one right
/// behind it, which the user left to pick a folder in Arke. `None` when it isn't such a window.
pub fn in_use() -> Option<FileDialog> {
    // SAFETY: nothing is passed.
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return None;
    }
    let (window, behind) = if class_name(front) != DIALOG && ours(front) {
        (next_behind(front)?, true)
    } else {
        (front, false)
    };
    (class_name(window) == DIALOG && crumbs(window).is_some()).then_some(FileDialog {
        window: window.0.expose_provenance().cast_signed(),
        behind,
    })
}

impl FileDialog {
    /// Shows `folder` in the dialog. May take a while (a slow drive, a busy program): not for the
    /// UI thread.
    ///
    /// # Errors
    /// Why the dialog stayed where it is.
    pub fn go_to(&self, folder: &Path) -> Result<(), Stayed> {
        let _under_way = UNDER_WAY.try_lock().ok_or(Stayed::UnderWay)?;
        // Asked first: the dialog would put up an error message of its own.
        if !folder.is_dir() {
            return Err(Stayed::NoFolder);
        }
        let dialog = self.window();
        // Asks for nothing, only whether it may be asked.
        post(dialog, WM_NULL, WPARAM(0), LPARAM(0))?;
        if self.behind {
            // To the front first: a window behind has no cursor, and puts it back where it was
            // only as it comes to the front. Windows says no when the user went to another window
            // meanwhile, and the dialog then stays behind.
            // SAFETY: plain Win32 call; a window that is gone is refused.
            if unsafe { SetForegroundWindow(dialog) }.as_bool() {
                wait(|| focus_of(dialog));
            }
        }
        let cursor = Cursor::of(dialog);
        let address = open_address(dialog)?;
        let path = wide(folder);
        let text = LPARAM(path.as_ptr() as isize);
        // SAFETY: the text is NUL-terminated and outlives the call, which copies it over.
        let set = unsafe { send(address, WM_SETTEXT, WPARAM(0), text) };
        if set.is_none() || text_of(address).as_deref() != path.split_last().map(|(_, text)| text) {
            return Err(Stayed::NoAnswer);
        }
        // Enter with its scan code, down and up.
        let enter = WPARAM(usize::from(VK_RETURN.0));
        post(address, WM_KEYDOWN, enter, LPARAM(0x001C_0001))?;
        let up = 0xC01C_0001_u32.cast_signed() as isize;
        post(address, WM_KEYUP, enter, LPARAM(up))?;
        wait(|| address_box(dialog).is_none().then_some(()));
        cursor.put_back(dialog);
        Ok(())
    }

    const fn window(&self) -> HWND {
        HWND(std::ptr::with_exposed_provenance_mut(
            self.window.cast_unsigned(),
        ))
    }
}

/// Where the cursor is in a dialog, and what it has selected there.
struct Cursor {
    at: Option<HWND>,
    text: Option<Vec<u16>>,
    selected: Option<(usize, usize)>,
}

impl Cursor {
    fn of(dialog: HWND) -> Self {
        let at = focus_of(dialog);
        let edit = at.filter(|&at| class_name(at) == EDIT);
        Self {
            at,
            text: edit.and_then(text_of),
            // Both ends come packed in the answer, 16 bits each: more than a name can have.
            // SAFETY: with no pointers passed, the ends are only in the answer.
            selected: edit
                .and_then(|edit| unsafe { send(edit, EM_GETSEL, WPARAM(0), LPARAM(0)) })
                .map(|ends| {
                    let ends = ends.0.cast_unsigned();
                    (ends & 0xFFFF, (ends >> 16) & 0xFFFF)
                }),
        }
    }

    /// Puts it back, as dialogs are told to: the box then selects all of its text, so what was
    /// selected before is again, unless the dialog wrote something else there.
    fn put_back(&self, dialog: HWND) {
        // SAFETY: plain Win32 call; one that is gone counts as hidden.
        let Some(at) = self
            .at
            .filter(|&at| unsafe { IsWindowVisible(at) }.as_bool())
        else {
            return;
        };
        // SAFETY: the message carries a window, no pointer.
        unsafe { send(dialog, WM_NEXTDLGCTL, WPARAM(at.0.addr()), LPARAM(1)) };
        if let Some((from, to)) = self.selected
            && self.text.is_some()
            && text_of(at) == self.text
        {
            // SAFETY: the message carries two numbers.
            unsafe { send(at, EM_SETSEL, WPARAM(from), LPARAM(to.cast_signed())) };
        }
    }
}

/// Turns the address bar into the box to type in, as a click on its empty end does.
fn open_address(dialog: HWND) -> Result<HWND, Stayed> {
    // Open already: the user was about to type there.
    if let Some(open) = address_box(dialog) {
        return Ok(open);
    }
    let bar = crumbs(dialog).ok_or(Stayed::NoAnswer)?;
    let mut area = RECT::default();
    // SAFETY: area is a valid out pointer.
    unsafe { GetClientRect(bar, &raw mut area) }.map_err(|_gone| Stayed::NoAnswer)?;
    // The last pixels of the bar are never a folder's.
    let at = LPARAM((((area.bottom / 2) << 16) | (area.right - 4)) as isize);
    post(bar, WM_LBUTTONDOWN, WPARAM(1), at)?;
    post(bar, WM_LBUTTONUP, WPARAM(0), at)?;
    wait(|| address_box(dialog)).ok_or(Stayed::NoAnswer)
}

/// The address bar's folders.
fn crumbs(dialog: HWND) -> Option<HWND> {
    children(dialog).into_iter().find(|&child| {
        class_name(child) == CRUMBS
            && parent(child).is_some_and(|parent| class_name(parent) == CRUMBS_PARENT)
    })
}

/// The address bar's box to type in, while it is shown.
fn address_box(dialog: HWND) -> Option<HWND> {
    children(dialog).into_iter().find(|&child| {
        class_name(child) == EDIT
            // SAFETY: plain Win32 call.
            && unsafe { IsWindowVisible(child) }.as_bool()
            && std::iter::successors(parent(child), |&above| parent(above))
                .take_while(|&above| above != dialog)
                .any(|above| class_name(above) == ADDRESS_BAND)
    })
}

/// The window right behind `front` that isn't Arke's and can be seen.
fn next_behind(front: HWND) -> Option<HWND> {
    // SAFETY: plain Win32 call; a window that is gone has no next.
    let next = |window: &HWND| unsafe { GetWindow(*window, GW_HWNDNEXT) }.ok();
    let mut walked = HashSet::new();
    std::iter::successors(next(&front), next)
        // The order can change while it is walked: not in circles.
        .take_while(|window| walked.insert(window.0))
        .find(|&window| can_be_seen(window) && !ours(window) && !cloaked(window))
}

fn can_be_seen(window: HWND) -> bool {
    // SAFETY: plain Win32 call.
    let shown = unsafe { IsWindowVisible(window) }.as_bool();
    // SAFETY: plain Win32 call.
    shown && !unsafe { IsIconic(window) }.as_bool() && has_area(window)
}

/// Whether the window covers anything: programs keep windows of no size, which count as shown.
fn has_area(window: HWND) -> bool {
    let mut area = RECT::default();
    // SAFETY: area is a valid out pointer.
    unsafe { GetWindowRect(window, &raw mut area) }.is_ok()
        && area.right > area.left
        && area.bottom > area.top
}

fn ours(window: HWND) -> bool {
    window_pid(window) == std::process::id()
}

/// Every window in `dialog`, at any depth.
fn children(dialog: HWND) -> Vec<HWND> {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: the &mut Vec passed below, valid until EnumChildWindows returns.
        unsafe { &mut *(found.0 as *mut Vec<HWND>) }.push(window);
        BOOL(1)
    }
    let mut found: Vec<HWND> = Vec::new();
    // Ignored: its answer means nothing.
    // SAFETY: the callback only uses the address of `found` while the call runs.
    let _ =
        unsafe { EnumChildWindows(Some(dialog), Some(each), LPARAM((&raw mut found) as isize)) };
    found
}

fn parent(window: HWND) -> Option<HWND> {
    // SAFETY: plain Win32 call; a window that is gone has none.
    unsafe { GetParent(window) }.ok()
}

/// The part of the dialog that has the keyboard.
fn focus_of(dialog: HWND) -> Option<HWND> {
    // SAFETY: plain Win32 call; the process isn't asked for.
    let thread = unsafe { GetWindowThreadProcessId(dialog, None) };
    // None is asked about as the thread in front, whichever that is.
    if thread == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..GUITHREADINFO::default()
    };
    // SAFETY: info is a valid out pointer with its size set.
    unsafe { GetGUIThreadInfo(thread, &raw mut info) }.ok()?;
    (!info.hwndFocus.is_invalid()).then_some(info.hwndFocus)
}

/// The text of a box in another program.
fn text_of(edit: HWND) -> Option<Vec<u16>> {
    // The longest path Windows knows.
    let mut text = vec![0u16; 32_768];
    // SAFETY: the buffer is writable for the length passed.
    let len = unsafe {
        send(
            edit,
            WM_GETTEXT,
            WPARAM(text.len()),
            LPARAM(text.as_mut_ptr() as isize),
        )
    }?;
    text.truncate(usize::try_from(len.0).ok()?);
    Some(text)
}

/// Sends a message and waits for its answer, but not for a program that hangs.
///
/// # Safety
/// What the numbers point to must be what the message asks for, and outlive the call.
unsafe fn send(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let mut answer = 0usize;
    // SAFETY: the caller's promise; answer is a valid out pointer.
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            message,
            w,
            l,
            SMTO_ABORTIFHUNG,
            PATIENCE.as_millis() as u32,
            Some(&raw mut answer),
        )
    };
    (sent.0 != 0).then_some(LRESULT(answer.cast_signed()))
}

fn post(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> Result<(), Stayed> {
    // SAFETY: only messages that carry numbers are posted.
    unsafe { PostMessageW(Some(window), message, w, l) }.map_err(|err| {
        if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
            Stayed::NotAllowed
        } else {
            Stayed::NoAnswer
        }
    })
}

/// What `look` finds, looked for until the program's time is up.
fn wait<T>(look: impl Fn() -> Option<T>) -> Option<T> {
    let until = Instant::now() + PATIENCE;
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(LOOK_AGAIN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_gone_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        // No window has this handle: 0 would stand for the desktop.
        let dialog = FileDialog {
            window: 0x7FFF_FFF0,
            behind: false,
        };
        let gone = dir.path().join("gone");
        assert_eq!(dialog.go_to(&gone), Err(Stayed::NoFolder));
        // Nor to a dialog that was closed meanwhile.
        assert_eq!(dialog.go_to(dir.path()), Err(Stayed::NoAnswer));
    }
}
