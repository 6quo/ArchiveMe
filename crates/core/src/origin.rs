//! Tells whether an archive was made by this Windows account on this computer.
//! Windows encrypts some data for one account only, so names and paths, which
//! can be the same elsewhere, are not enough.

use std::{ffi::c_void, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
    System::{
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

/// Differs from one account or installation of Windows to another. A digest: the
/// archive says nothing more about the person.
pub fn current() -> Option<String> {
    let (account, machine) = (account()?, machine()?);
    // FNV-1a, which will not change with the standard library.
    let digest = account.iter().chain(&machine).fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(format!("{digest:016x}"))
}

/// The security identifier of the account.
fn account() -> Option<Vec<u8>> {
    let mut token: HANDLE = ptr::null_mut();
    // Aligned for the structure that starts it.
    let mut buffer = [0u64; 32];
    let mut size = 0;
    // SAFETY: the token is closed below, and `buffer` has the length given.
    let read = unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let length = size_of_val(&buffer) as u32;
        let read =
            GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), length, &mut size);
        CloseHandle(token);
        read != 0
    };
    if !read {
        return None;
    }
    // SAFETY: Windows wrote a TOKEN_USER, whose identifier follows it in the
    // buffer: 8 bytes, then 4 for each of the parts counted by the second one.
    unsafe {
        let sid = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid.cast::<u8>();
        let length = 8 + 4 * usize::from(*sid.add(1));
        Some(std::slice::from_raw_parts(sid, length).to_vec())
    }
}

/// What Windows drew at random when it was installed.
fn machine() -> Option<Vec<u8>> {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(r"SOFTWARE\Microsoft\Cryptography"), wide("MachineGuid"));
    let mut value = [0u16; 64];
    let mut size = size_of_val(&value) as u32;
    // SAFETY: both names are NUL-terminated, and `size` is that of `value`.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            value.as_mut_ptr().cast::<c_void>(),
            &mut size,
        )
    };
    let used = &value[..(size as usize / 2).min(value.len())];
    (status == 0).then(|| used.iter().flat_map(|unit| unit.to_le_bytes()).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_account_recognises_itself() {
        let origin = super::current().unwrap();
        assert_eq!(origin.len(), 16);
        assert_eq!(super::current(), Some(origin));
    }
}
