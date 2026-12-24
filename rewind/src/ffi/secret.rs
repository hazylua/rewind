use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::{PCWSTR, Result};

pub fn protect(secret: &[u8]) -> Result<Vec<u8>> {
    let mut protected = CRYPT_INTEGER_BLOB::default();
    // SAFETY: the first pointer describes a live slice that is only read, the last one a
    // live local, and the others may be left out.
    unsafe {
        CryptProtectData(
            &blob(secret),
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut protected,
        )?;
        Ok(taken(protected))
    }
}

pub fn unprotect(protected: &[u8]) -> Result<Vec<u8>> {
    let mut secret = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(
            &blob(protected),
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &raw mut secret,
        )?;
        Ok(taken(secret))
    }
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

unsafe fn taken(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    // SAFETY: both callers pass what a successful call of Windows allocated with LocalAlloc
    // for them to free, and nothing uses it after that.
    unsafe {
        let bytes = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(blob.pbData.cast())));
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_protected_comes_back() {
        let protected = protect(b"a token").unwrap();
        assert!(!protected.windows(7).any(|part| part == b"a token"));
        assert_eq!(unprotect(&protected).unwrap(), b"a token");
        assert!(unprotect(b"a token").is_err());
    }
}
