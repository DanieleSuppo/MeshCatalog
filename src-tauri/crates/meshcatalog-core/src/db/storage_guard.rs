use std::{io, path::Path};

use crate::scanner::attr_guard::{
    check_directory, EntryMetadataInspector, OsMetadataInspector, FILE_ATTRIBUTE_REPARSE_POINT,
};

pub(super) fn check(path: &Path) -> io::Result<()> {
    let guard = &OsMetadataInspector;
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    check_directory(parent, guard)?;

    // Check before recovery can touch sidecars. This is not atomic with later VFS opens.
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut leaf = name.to_os_string();
        leaf.push(suffix);
        check_file(&parent.join(leaf), guard)?;
    }
    Ok(())
}

pub(crate) fn check_app_file(path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    check_directory(parent, &OsMetadataInspector)?;
    check_file(path, &OsMetadataInspector)
}

fn check_file(path: &Path, guard: &impl EntryMetadataInspector) -> io::Result<()> {
    let entry = match guard.inspect(path) {
        Ok(entry) => entry,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    // Writable catalog files must be plain resident files, not even resident cloud reparse points.
    if !entry.is_file
        || !entry.flags.allows_resident_access()
        || entry.flags.file_attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !has_one_link(path)?
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("File del catalogo non sicuro: {}", path.display()),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn has_one_link(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;

    let info = std::fs::symlink_metadata(path)?;
    Ok(info.is_file() && info.nlink() == 1)
}

#[cfg(windows)]
fn has_one_link(path: &Path) -> io::Result<bool> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFileType, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_TYPE_DISK,
    };

    use crate::scanner::attr_guard::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };

    // FindFirstFileW has no link count. Query attributes only, not a data stream.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let handle = file.as_raw_handle();
    if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let unsafe_attributes = FILE_ATTRIBUTE_DIRECTORY
        | FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    Ok(info.nNumberOfLinks == 1
        && info.dwFileAttributes & unsafe_attributes == 0
        && unsafe { GetFileType(handle) } == FILE_TYPE_DISK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::attr_guard::{
        MockMetadataInspector, RawWin32AttrFlags, FILE_ATTRIBUTE_OFFLINE,
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    };

    #[test]
    fn catalog_leaves_reject_windows_recall_and_reparse_attributes() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap().join("catalog.db-wal");
        std::fs::write(&path, b"").unwrap();
        for (file_attributes, reparse_tag) in [
            (FILE_ATTRIBUTE_OFFLINE, None),
            (FILE_ATTRIBUTE_RECALL_ON_OPEN, None),
            (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, None),
            (FILE_ATTRIBUTE_REPARSE_POINT, None),
            (FILE_ATTRIBUTE_REPARSE_POINT, Some(0xa000_0003)), // Junction
            (FILE_ATTRIBUTE_REPARSE_POINT, Some(0xa000_000c)), // Symlink
            (FILE_ATTRIBUTE_REPARSE_POINT, Some(0x9000_001a)), // Resident cloud
        ] {
            let inspector = MockMetadataInspector::new([(
                path.clone(),
                RawWin32AttrFlags {
                    file_attributes,
                    is_symlink: false,
                    reparse_tag,
                },
            )]);
            assert_eq!(
                check_file(&path, &inspector).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied,
                "{file_attributes:#x}, {reparse_tag:?}"
            );
        }
    }
}
