// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Which folders the connected user could list themself: the service reads the whole volume, and
//! tells each user only of what is in those ([`Access`]). The same rule as Arke's own walk of a
//! drive, and as the Linux service's (`linux/privacy.rs`).

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Foundation::{HANDLE, LUID};
use windows::Win32::Security::{
    AccessCheck, AdjustTokenPrivileges, DACL_SECURITY_INFORMATION, GENERIC_MAPPING,
    GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity, LABEL_SECURITY_INFORMATION,
    LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, OWNER_SECURITY_INFORMATION, PRIVILEGE_SET,
    PSECURITY_DESCRIPTOR, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_LIST_DIRECTORY,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{BOOL, w};

use crate::mft::FolderRecord;
use crate::sec::OwnedHandle;
use crate::usn::Volume;

/// What one connected user may do, asked of Windows with their token.
pub(crate) struct Access {
    /// Identifies the user (an impersonation token, opened to be asked about only).
    token: OwnedHandle,
    /// Room for a folder's permissions, kept between questions.
    permissions: RefCell<Vec<u64>>,
}

impl Access {
    pub(crate) const fn new(token: OwnedHandle) -> Self {
        Self {
            token,
            permissions: RefCell::new(Vec::new()),
        }
    }

    /// Whether the user could list `folder` (a handle that may read its permissions). `None` when
    /// its permissions can't be read.
    pub(crate) fn may_list(&self, folder: HANDLE) -> Option<bool> {
        let mut permissions = self.permissions.borrow_mut();
        read_permissions(folder, &mut permissions)?;
        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ.0,
            GenericWrite: FILE_GENERIC_WRITE.0,
            GenericExecute: FILE_GENERIC_EXECUTE.0,
            GenericAll: FILE_ALL_ACCESS.0,
        };
        let mut used = PRIVILEGE_SET::default();
        let mut used_len = size_of::<PRIVILEGE_SET>() as u32;
        let (mut granted, mut allowed) = (0u32, BOOL::default());
        // SAFETY: `permissions` holds the self-relative descriptor read above; the token is an
        // impersonation token opened for queries; every pointer is to a live local.
        let asked = unsafe {
            AccessCheck(
                PSECURITY_DESCRIPTOR(permissions.as_mut_ptr().cast()),
                self.token.0,
                FILE_LIST_DIRECTORY.0,
                &raw const mapping,
                Some(&raw mut used),
                &raw mut used_len,
                &raw mut granted,
                &raw mut allowed,
            )
        };
        drop(permissions);
        asked.ok()?;
        Some(allowed.as_bool())
    }
}

/// Reads who may do what with `folder` into `out`, which grows as needed.
fn read_permissions(folder: HANDLE, out: &mut Vec<u64>) -> Option<()> {
    let what = OWNER_SECURITY_INFORMATION
        | GROUP_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | LABEL_SECURITY_INFORMATION;
    loop {
        let room = u32::try_from(out.len() * size_of::<u64>()).ok()?;
        let mut needed = 0u32;
        // SAFETY: `out` is `room` writable bytes, aligned for a descriptor; `needed` is a live
        // local.
        let read = unsafe {
            GetKernelObjectSecurity(
                folder,
                what.0,
                Some(PSECURITY_DESCRIPTOR(out.as_mut_ptr().cast())),
                room,
                &raw mut needed,
            )
        };
        if read.is_ok() {
            return Some(());
        }
        if needed <= room {
            return None;
        }
        out.resize((needed as usize).div_ceil(size_of::<u64>()), 0);
    }
}

/// The folders of one listing the user could list: asked once for each set of permissions, which
/// NTFS keeps once for all the folders that have the same (a whole drive has about a thousand).
pub(crate) struct ListedAccess<'a> {
    volume: &'a Volume,
    access: &'a Access,
    answers: HashMap<u32, bool>,
}

impl<'a> ListedAccess<'a> {
    pub(crate) fn new(volume: &'a Volume, access: &'a Access) -> Self {
        Self {
            volume,
            access,
            answers: HashMap::new(),
        }
    }

    /// Whether the user could list `folder`. Not when that can't be found out.
    pub(crate) fn may_list(&mut self, folder: FolderRecord) -> bool {
        if let Some(&known) = self.answers.get(&folder.permissions) {
            return known;
        }
        let answer = self
            .volume
            .folder(u128::from(folder.frn))
            .and_then(|f| self.access.may_list(f.handle()));
        // Not remembered when it couldn't be read (that one folder is gone, say): another folder
        // with the same permissions is asked. Nor without a number, as on a drive formatted long
        // ago, whose folders each have their own.
        if let Some(known) = answer
            && folder.permissions != 0
        {
            self.answers.insert(folder.permissions, known);
        }
        answer.unwrap_or(false)
    }
}

/// Lets this process read the permissions of folders that keep the system out as well (a folder a
/// user made private to themself), which opening a folder with the backup flag then does. Without
/// it such a folder's contents aren't told even to the user who may list it.
pub(crate) fn read_all_permissions() -> windows::core::Result<()> {
    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess returns a pseudo handle that needs no closing.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: token is a valid out pointer.
    unsafe { OpenProcessToken(process, TOKEN_ADJUST_PRIVILEGES, &raw mut token) }?;
    let token = OwnedHandle(token);
    let mut luid = LUID::default();
    // SAFETY: the name is a NUL-terminated literal; luid is a valid out pointer.
    unsafe { LookupPrivilegeValueW(None, w!("SeBackupPrivilege"), &raw mut luid) }?;
    let on = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    // SAFETY: token may adjust privileges; `on` is a live TOKEN_PRIVILEGES with its one entry.
    unsafe { AdjustTokenPrivileges(token.0, false, Some(&raw const on), 0, None, None) }?;
    // It also succeeds when the process doesn't have the privilege, and says so here.
    let left_out = windows::core::Error::from_thread();
    if left_out.code().is_err() {
        return Err(left_out);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;
    use windows::Win32::Security::{
        CreateRestrictedToken, DuplicateToken, LUA_TOKEN, SecurityIdentification, SetFileSecurityW,
        TOKEN_ALL_ACCESS,
    };
    use windows::core::PCWSTR;

    /// This user without administrator rights, as the token of a connected Arke identifies them.
    pub(crate) fn ordinary_user() -> Access {
        let mut own = HANDLE::default();
        // SAFETY: a pseudo handle that needs no closing.
        let process = unsafe { GetCurrentProcess() };
        // SAFETY: own is a valid out pointer.
        unsafe { OpenProcessToken(process, TOKEN_ALL_ACCESS, &raw mut own) }.unwrap();
        let own = OwnedHandle(own);
        let mut limited = HANDLE::default();
        // SAFETY: own is open with every right; limited is a valid out pointer.
        unsafe { CreateRestrictedToken(own.0, LUA_TOKEN, None, None, None, &raw mut limited) }
            .unwrap();
        let limited = OwnedHandle(limited);
        let mut asked = HANDLE::default();
        // SAFETY: limited is a primary token that may be duplicated; asked is a valid out pointer.
        unsafe { DuplicateToken(limited.0, SecurityIdentification, &raw mut asked) }.unwrap();
        Access::new(OwnedHandle(asked))
    }

    /// Gives `folder` the permissions of the SDDL string `sddl`.
    pub(crate) fn set_permissions(folder: &Path, sddl: &str) {
        let sd = crate::sec::SecurityDescriptor::from_sddl(sddl).unwrap();
        let name = arke_core::wide(folder);
        // SAFETY: name is NUL-terminated; sd is a valid descriptor for the call.
        unsafe { SetFileSecurityW(PCWSTR(name.as_ptr()), DACL_SECURITY_INFORMATION, sd.0) }
            .ok()
            .unwrap();
    }

    /// Needs an elevated run, as the service does: by file ID, with the parent folder, and with
    /// the answer for a folder the user may list, one they may not and one that keeps the system
    /// and the administrators out.
    #[test]
    fn asks_for_the_user_not_for_the_service() {
        let dir = tempfile::tempdir().unwrap();
        let root: std::path::PathBuf = dir.path().components().take(2).collect();
        let Ok(volume) = Volume::open(&root) else {
            return;
        };
        let _ = read_all_permissions();
        let me = crate::sec::current_user_sid().unwrap();
        let access = ordinary_user();
        let (open, closed, own) = (
            dir.path().join("open"),
            dir.path().join("closed"),
            dir.path().join("own"),
        );
        for folder in [&open, &closed, &own] {
            std::fs::create_dir(folder).unwrap();
        }
        set_permissions(&open, &format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{me})"));
        set_permissions(&closed, "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
        set_permissions(&own, &format!("D:P(A;OICI;FA;;;{me})"));
        let place = |path: &Path| {
            let frn = crate::usn::tests::frn_of(path);
            volume.place(frn, &access).unwrap()
        };
        let above = crate::usn::tests::frn_of(dir.path());
        for (folder, listed) in [(&open, true), (&closed, false), (&own, true)] {
            let place = place(folder);
            assert_eq!(place.listed, listed, "{}", folder.display());
            assert_eq!(place.parent, Some(above), "{}", folder.display());
            assert_eq!(place.path.file_name(), folder.file_name());
        }
        set_permissions(&closed, &format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{me})"));
        assert!(place(&closed).listed, "asked again, not remembered");
    }
}
