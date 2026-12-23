use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::Result;

pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut hash = [0; 32];
    // SAFETY: Windows always has this algorithm open, and a SHA-256 is 32 bytes long.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.ok()?;
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_known_hash() {
        let start = sha256(b"abc").unwrap()[..4].to_vec();
        assert_eq!(start, [0xba, 0x78, 0x16, 0xbf]);
    }
}
