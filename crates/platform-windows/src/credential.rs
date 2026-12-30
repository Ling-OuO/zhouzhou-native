use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN,
    CRYPT_INTEGER_BLOB,
};

use crate::error::PlatformError;

/// DPAPI protection scope.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DpapiScope {
    /// Only the same Windows user logon can decrypt the blob.
    #[default]
    CurrentUser,
    /// Any local user on this machine can decrypt the blob.
    LocalMachine,
}

/// DPAPI credential protection helper.
///
/// The caller is responsible for storing the returned ciphertext safely and
/// for clearing any plaintext buffers it owns after use.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CredentialProtector {
    scope: DpapiScope,
    entropy: Option<Vec<u8>>,
}

impl CredentialProtector {
    pub fn current_user() -> Self {
        Self::new(DpapiScope::CurrentUser)
    }

    pub fn new(scope: DpapiScope) -> Self {
        Self {
            scope,
            entropy: None,
        }
    }

    /// Add optional application entropy. Empty entropy is treated as absent.
    pub fn with_entropy(scope: DpapiScope, entropy: impl Into<Vec<u8>>) -> Self {
        let entropy = entropy.into();
        Self {
            scope,
            entropy: (!entropy.is_empty()).then_some(entropy),
        }
    }

    pub fn scope(&self) -> DpapiScope {
        self.scope
    }

    /// Encrypt `plaintext` with `CryptProtectData` and `CRYPTPROTECT_UI_FORBIDDEN`.
    pub fn protect(&self, plaintext: &[u8]) -> Result<Vec<u8>, PlatformError> {
        if plaintext.is_empty() {
            return Err(PlatformError::InvalidInput(
                "credential plaintext must not be empty".into(),
            ));
        }
        let plaintext_len = u32::try_from(plaintext.len()).map_err(|_| {
            PlatformError::InvalidInput("credential plaintext is too large for DPAPI".into())
        })?;
        let entropy_blob = self.entropy_blob()?;

        let input = CRYPT_INTEGER_BLOB {
            cbData: plaintext_len,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        let flags = CRYPTPROTECT_UI_FORBIDDEN
            | if self.scope == DpapiScope::LocalMachine {
                CRYPTPROTECT_LOCAL_MACHINE
            } else {
                0
            };
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                entropy_blob.as_ref().map(|blob| blob as *const _),
                None,
                None,
                flags,
                &mut output,
            )
            .map_err(|error| PlatformError::from_windows_error("CryptProtectData", error))?;
            copy_and_free_blob(output)
        }
    }

    /// Decrypt a blob created by `protect`.
    pub fn unprotect(&self, protected: &[u8]) -> Result<Vec<u8>, PlatformError> {
        if protected.is_empty() {
            return Err(PlatformError::InvalidInput(
                "protected credential must not be empty".into(),
            ));
        }
        let protected_len = u32::try_from(protected.len()).map_err(|_| {
            PlatformError::InvalidInput("protected credential is too large for DPAPI".into())
        })?;
        let entropy_blob = self.entropy_blob()?;

        let input = CRYPT_INTEGER_BLOB {
            cbData: protected_len,
            pbData: protected.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                entropy_blob.as_ref().map(|blob| blob as *const _),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|error| PlatformError::from_windows_error("CryptUnprotectData", error))?;
            copy_and_free_blob(output)
        }
    }

    fn entropy_blob(&self) -> Result<Option<CRYPT_INTEGER_BLOB>, PlatformError> {
        let Some(entropy) = self.entropy.as_ref() else {
            return Ok(None);
        };
        let length = u32::try_from(entropy.len())
            .map_err(|_| PlatformError::InvalidInput("DPAPI entropy is too large".into()))?;
        Ok(Some(CRYPT_INTEGER_BLOB {
            cbData: length,
            pbData: entropy.as_ptr() as *mut u8,
        }))
    }
}

unsafe fn copy_and_free_blob(blob: CRYPT_INTEGER_BLOB) -> Result<Vec<u8>, PlatformError> {
    let pointer = blob.pbData;
    if pointer.is_null() {
        if blob.cbData == 0 {
            return Ok(Vec::new());
        }
        return Err(PlatformError::InvalidInput(
            "DPAPI returned a null buffer with non-zero length".into(),
        ));
    }

    let bytes = unsafe { std::slice::from_raw_parts(pointer, blob.cbData as usize).to_vec() };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(pointer as *mut core::ffi::c_void)));
    }
    Ok(bytes)
}

/// Protect a credential for the current user with no extra entropy.
pub fn protect_credential(plaintext: &[u8]) -> Result<Vec<u8>, PlatformError> {
    CredentialProtector::current_user().protect(plaintext)
}

/// Unprotect a current-user credential with no extra entropy.
pub fn unprotect_credential(protected: &[u8]) -> Result<Vec<u8>, PlatformError> {
    CredentialProtector::current_user().unprotect(protected)
}
