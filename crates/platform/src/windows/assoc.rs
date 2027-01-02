// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What Windows' file associations say about a type or a class (`AssocQueryStringW` and
//! `IQueryAssociations`). Reads the registry; nothing is written.

use arke_core::wide;
use windows::Win32::UI::Shell::{
    ASSOCDATA_VALUE, ASSOCF, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NONE, ASSOCSTR, AssocCreate,
    AssocQueryStringW, CLSID_QueryAssociations, IQueryAssociations,
};
use windows::core::{PCWSTR, PWSTR};

/// What is registered as `what` (with its `extra`: a verb, a `ShellEx` key name) for `assoc`, a
/// type (`.txt`) or a class (`txtfile`); `None` for nothing.
pub fn associated(
    assoc: &str,
    flags: ASSOCF,
    what: ASSOCSTR,
    extra: Option<&str>,
) -> Option<String> {
    let assoc = wide(assoc);
    let extra = extra.map(wide);
    // Room for a command line of any length Windows starts.
    let mut buffer = vec![0u16; 32_768];
    let mut len = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `assoc` and `extra` are NUL-terminated; the buffer holds `len` characters.
    let asked = unsafe {
        AssocQueryStringW(
            flags,
            what,
            PCWSTR(assoc.as_ptr()),
            extra
                .as_ref()
                .map_or(PCWSTR::null(), |extra| PCWSTR(extra.as_ptr())),
            Some(PWSTR(buffer.as_mut_ptr())),
            &raw mut len,
        )
    };
    // `len` counts the terminating NUL.
    let text = buffer.get(..(len as usize).checked_sub(1)?)?;
    (asked.is_ok() && !text.is_empty()).then(|| String::from_utf16_lossy(text))
}

/// The text of the value `name` for files of `kind` (`.txt`), looked for where Windows looks: in
/// the class that opens them, then the type's own keys and those of what it counts as (a picture,
/// a video). `Some("")` when it is there and empty, `None` when it is nowhere. COM must be
/// initialized on this thread.
pub fn value(kind: &str, name: &str) -> Option<String> {
    let (kind, name) = (wide(kind), wide(name));
    // SAFETY: COM is initialized on this thread, the caller says.
    let asked: IQueryAssociations = unsafe { AssocCreate(CLSID_QueryAssociations) }.ok()?;
    // SAFETY: `kind` is NUL-terminated and outlives the call.
    unsafe { asked.Init(ASSOCF_INIT_IGNOREUNKNOWN, PCWSTR(kind.as_ptr()), None, None) }.ok()?;
    let mut buffer = vec![0u16; 32_768];
    let mut bytes = u32::try_from(size_of_val(&*buffer)).ok()?;
    // SAFETY: `name` is NUL-terminated; the buffer holds `bytes` bytes.
    unsafe {
        asked.GetData(
            ASSOCF_NONE,
            ASSOCDATA_VALUE,
            PCWSTR(name.as_ptr()),
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut bytes),
        )
    }
    .ok()?;
    let text = buffer.get(..bytes as usize / 2)?;
    let text = text.split(|unit| *unit == 0).next()?;
    Some(String::from_utf16_lossy(text))
}

#[cfg(test)]
mod tests {
    use crate::windows::fileops::Com;

    /// Windows' own pictures say they want no icon of the program over them; a type nobody knows
    /// says nothing.
    #[test]
    fn an_empty_value_is_told_from_none() {
        let _com = Com::init().expect("COM");
        assert_eq!(super::value(".png", "TypeOverlay").as_deref(), Some(""));
        assert_eq!(super::value(".arke-no-such-type", "TypeOverlay"), None);
        assert_eq!(super::value(".png", "ArkeNoSuchValue"), None);
    }
}
