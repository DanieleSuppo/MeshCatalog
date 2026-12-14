use std::sync::Mutex;

use super::{DropboxSession, SecretStore};
use crate::error::IpcError;

#[derive(Default)]
pub struct InMemorySecretStore(Mutex<Option<DropboxSession>>);

impl SecretStore for InMemorySecretStore {
    fn load(&self) -> Result<Option<DropboxSession>, IpcError> {
        Ok(self.0.lock().map_err(|_| IpcError::InternalError)?.clone())
    }

    fn save(&self, session: &DropboxSession) -> Result<(), IpcError> {
        *self.0.lock().map_err(|_| IpcError::InternalError)? = Some(session.clone());
        Ok(())
    }

    fn clear(&self) -> Result<(), IpcError> {
        *self.0.lock().map_err(|_| IpcError::InternalError)? = None;
        Ok(())
    }
}

#[cfg(windows)]
pub use windows::DpapiSecretStore;

#[cfg(windows)]
mod windows {
    use std::{
        fs,
        io::{Read, Write},
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::{Path, PathBuf},
        ptr, slice,
    };

    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
        Storage::FileSystem::{FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT},
    };
    use zeroize::{Zeroize, Zeroizing};

    use super::*;
    use crate::{
        db::storage_guard,
        scanner::attr_guard::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
        },
    };

    const MAX_SESSION: u64 = 128 * 1024;

    pub struct DpapiSecretStore(PathBuf);

    impl DpapiSecretStore {
        /// Use the initialized local app data directory, never a catalog source.
        pub fn new(app_local_data_dir: &Path) -> Self {
            Self(app_local_data_dir.join("dropbox-session.dpapi"))
        }

        fn check(&self) -> Result<(), IpcError> {
            storage_guard::check_app_file(&self.0).map_err(|_| IpcError::DropboxAuthFailed)
        }
    }

    impl SecretStore for DpapiSecretStore {
        fn load(&self) -> Result<Option<DropboxSession>, IpcError> {
            self.check()?;
            let file = match fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&self.0)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err(IpcError::DropboxAuthFailed),
            };
            let meta = file.metadata().map_err(|_| IpcError::DropboxAuthFailed)?;
            let unsafe_flags = FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_OPEN
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_REPARSE_POINT;
            if !meta.is_file() || meta.file_attributes() & unsafe_flags != 0 {
                return Err(IpcError::DropboxAuthFailed);
            }
            let mut ciphertext = Vec::new();
            file.take(MAX_SESSION + 1)
                .read_to_end(&mut ciphertext)
                .map_err(|_| IpcError::DropboxAuthFailed)?;
            let plaintext = crypt(&ciphertext, false)?;
            serde_json::from_slice(&plaintext)
                .map(Some)
                .map_err(|_| IpcError::DropboxAuthFailed)
        }

        fn save(&self, session: &DropboxSession) -> Result<(), IpcError> {
            self.check()?;
            let plaintext = Zeroizing::new(
                serde_json::to_vec(session).map_err(|_| IpcError::DropboxAuthFailed)?,
            );
            let ciphertext = crypt(&plaintext, true)?;
            let dir = self.0.parent().ok_or(IpcError::DropboxAuthFailed)?;
            let mut temp =
                tempfile::NamedTempFile::new_in(dir).map_err(|_| IpcError::DropboxAuthFailed)?;
            temp.write_all(&ciphertext)
                .and_then(|()| temp.as_file().sync_all())
                .map_err(|_| IpcError::DropboxAuthFailed)?;
            self.check()?;
            temp.persist(&self.0)
                .map_err(|_| IpcError::DropboxAuthFailed)?;
            Ok(())
        }

        fn clear(&self) -> Result<(), IpcError> {
            self.check()?;
            match fs::remove_file(&self.0) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(IpcError::DropboxAuthFailed),
            }
        }
    }

    struct Output(CRYPT_INTEGER_BLOB);
    impl Drop for Output {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                // DPAPI owns the allocation; wipe plaintext in place before returning it.
                unsafe {
                    slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                    LocalFree(self.0.pbData.cast());
                }
            }
        }
    }

    fn crypt(bytes: &[u8], protect: bool) -> Result<Zeroizing<Vec<u8>>, IpcError> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_SESSION {
            return Err(IpcError::DropboxAuthFailed);
        }
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr().cast_mut(),
        };
        let mut output = Output(CRYPT_INTEGER_BLOB::default());
        // Both functions borrow the input, allocate the output with LocalAlloc, and cannot show UI.
        let result = unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output.0,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output.0,
                )
            }
        };
        if result == 0 || output.0.pbData.is_null() || u64::from(output.0.cbData) > MAX_SESSION {
            return Err(IpcError::DropboxAuthFailed);
        }
        let contents = unsafe { slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) };
        Ok(Zeroizing::new(contents.to_vec()))
    }
}
