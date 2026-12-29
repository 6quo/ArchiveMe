//! The Recycle Bin, where files that a restore replaces go.
//!
//! Nothing may be deleted for good unless the person was told, so every doubt
//! ends with the file left where it is.

use crate::{destination::volume_root, paths::move_new};
use std::{
    ffi::OsStr,
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr, thread,
};
use windows::{
    Win32::{
        Foundation::E_ABORT,
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
            CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::Shell::{
            FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
            FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{HRESULT, HSTRING, PCWSTR, Ref, Result as ComResult, implement},
};
use windows_sys::Win32::{
    Foundation::MAX_PATH,
    Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW},
    System::{
        Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW},
        WindowsProgramming::DRIVE_FIXED,
    },
};

pub trait RecycleBin: Send + Sync {
    /// Whether a file of this size would be kept rather than deleted for good.
    /// For a folder, `file` is the longest path in it. Only looks.
    fn takes(&self, file: &Path, size: u64) -> bool;

    /// Moves a file or a folder to the bin and says where it is now. On error,
    /// it has not moved.
    fn recycle(&self, file: &Path) -> io::Result<PathBuf>;

    /// Takes a file back out, unless its place was taken.
    fn put_back(&self, recycled: &Path, place: &Path) -> io::Result<()> {
        move_new(recycled, place)
    }
}

/// A plain folder that stands in for the Recycle Bin in tests.
pub struct FolderBin(pub PathBuf);

impl RecycleBin for FolderBin {
    fn takes(&self, _: &Path, _: u64) -> bool {
        true
    }

    fn recycle(&self, file: &Path) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.0)?;
        let to = self.0.join(file.file_name().unwrap_or_default());
        move_new(file, &to).map(|()| to)
    }
}

/// The Recycle Bin of the person who runs ArchiveMe.
pub struct WindowsBin;

impl RecycleBin for WindowsBin {
    /// Reads the settings of the bin rather than asking the shell, which only
    /// answers when it is told to delete.
    fn takes(&self, file: &Path, size: u64) -> bool {
        let existing = file.ancestors().find(|p| p.exists());
        let Some(root) = existing.and_then(volume_root) else { return false };
        // SAFETY: the string is NUL-terminated.
        let fixed = unsafe { GetDriveTypeW(wide(root.as_os_str()).as_ptr()) } == DRIVE_FIXED;
        if !fixed || shell_path(file).as_os_str().encode_wide().count() >= MAX_PATH as usize {
            return false;
        }
        let policy = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
        let on = |value| matches!(value, Some(1..));
        if [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .iter()
            .any(|&hive| on(setting(hive, policy, "NoRecycleFiles")))
        {
            return false;
        }
        // Written once the bin of a drive was used or set up.
        let Some(volume) = volume_id(&root) else { return false };
        let bin = format!(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{volume}"
        );
        !on(setting(HKEY_CURRENT_USER, &bin, "NukeOnDelete"))
            && setting(HKEY_CURRENT_USER, &bin, "MaxCapacity")
                .is_none_or(|megabytes| size <= u64::from(megabytes) << 20)
    }

    fn recycle(&self, file: &Path) -> io::Result<PathBuf> {
        let path = HSTRING::from(shell_path(file).as_os_str());
        // The shell wants a thread set up its own way.
        let run = || {
            // SAFETY: balanced below, on the same thread.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .ok()?;
            let recycled = recycle(&path);
            // SAFETY: every COM object was released when `recycle` returned.
            unsafe { CoUninitialize() };
            recycled
        };
        let recycled =
            thread::scope(|scope| scope.spawn(run).join()).unwrap_or_else(|_| Err(E_ABORT.into()));
        recycled.map_err(|error| match error.code().0 as u32 {
            // An ordinary Windows error in COM clothing.
            code @ 0x8007_0000..=0x8007_FFFF => io::Error::from_raw_os_error(code as i32 & 0xFFFF),
            _ => io::Error::other(error.to_string()),
        })
    }

    fn put_back(&self, recycled: &Path, place: &Path) -> io::Result<()> {
        move_new(recycled, place)?;
        // The bin describes `$Rxyz.txt` in `$Ixyz.txt`, now about nothing.
        let name = recycled.file_name().unwrap_or_default().to_string_lossy();
        if let Some(rest) = name.strip_prefix("$R") {
            let _ = fs::remove_file(recycled.with_file_name(format!("$I{rest}")));
        }
        Ok(())
    }
}

fn recycle(path: &HSTRING) -> ComResult<PathBuf> {
    // SAFETY: COM is initialised, and every pointer comes from the shell or
    // outlives the call.
    unsafe {
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // Should Windows still be about to delete for good, it has to ask.
        operation.SetOperationFlags(
            FOF_ALLOWUNDO
                | FOFX_RECYCLEONDELETE
                | FOF_NOCONFIRMATION
                | FOF_WANTNUKEWARNING
                | FOF_SILENT
                | FOF_NOERRORUI
                | FOFX_EARLYFAILURE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(path, None)?;
        let (outcome, sent) = std::sync::mpsc::channel();
        let watcher: IFileOperationProgressSink = Watcher { outcome }.into();
        // Given with the item: it cannot be deleted without being watched.
        operation.DeleteItem(&item, &watcher)?;
        operation.PerformOperations()?;
        match sent.try_iter().last() {
            Some(outcome) => outcome,
            None => Err(E_ABORT.into()),
        }
    }
}

/// Allows a file to be recycled, never to be deleted, and learns where it went.
#[implement(IFileOperationProgressSink)]
struct Watcher {
    outcome: std::sync::mpsc::Sender<ComResult<PathBuf>>,
}

type Item<'a> = Ref<'a, IShellItem>;

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Watcher_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Item) -> ComResult<()> {
        // Not set for what cannot be recycled.
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(&self, _: u32, _: Item, result: HRESULT, recycled: Item) -> ComResult<()> {
        let outcome = result.ok().and_then(|()| {
            // SAFETY: the shell allocates the string, which is freed once copied.
            unsafe {
                let name = recycled.ok()?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
                CoTaskMemFree(Some(name.0 as *const _));
                Ok(path)
            }
        });
        let _ = self.outcome.send(outcome);
        Ok(())
    }

    fn StartOperations(&self) -> ComResult<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> ComResult<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> ComResult<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> ComResult<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> ComResult<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Item,
        _: Item,
        _: &PCWSTR,
        _: HRESULT,
        _: Item,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> ComResult<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Item,
        _: Item,
        _: &PCWSTR,
        _: HRESULT,
        _: Item,
    ) -> ComResult<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> ComResult<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Item,
    ) -> ComResult<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> ComResult<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> ComResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> ComResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> ComResult<()> {
        Ok(())
    }
}

/// The shell does not understand the `\\?\` form.
fn shell_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match (text.strip_prefix(r"\\?\UNC\"), text.strip_prefix(r"\\?\")) {
        (Some(share), _) => PathBuf::from(format!(r"\\{share}")),
        (_, Some(plain)) => PathBuf::from(plain),
        _ => path.to_path_buf(),
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// `{…}` in the `\\?\Volume{…}\` name of a drive.
fn volume_id(root: &Path) -> Option<String> {
    let mut name = [0u16; 64];
    // SAFETY: the root is NUL-terminated and `name` has the length given.
    let found = unsafe {
        GetVolumeNameForVolumeMountPointW(
            wide(root.as_os_str()).as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    let name = String::from_utf16_lossy(&name);
    let id = &name[name.find('{')?..=name.find('}')?];
    (found != 0).then(|| id.to_owned())
}

fn setting(hive: windows_sys::Win32::System::Registry::HKEY, key: &str, name: &str) -> Option<u32> {
    let (key, name) = (wide(OsStr::new(key)), wide(OsStr::new(name)));
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: both names are NUL-terminated, and `size` is that of `value`.
    let status = unsafe {
        RegGetValueW(
            hive,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(value)
}
