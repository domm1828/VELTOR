//! Private-key handling (plan §9): validate permissions before use, then load.
//!
//! A private key readable by group or other is a security problem (and OpenSSH
//! itself refuses such a key). [`check_key_permissions`] enforces that on Unix
//! before the key is ever read. On Windows, file-mode bits do not apply; the
//! check passes and access control is left to NTFS ACLs (documented, not
//! silently ignored).

use std::path::Path;
use std::sync::Arc;

use russh::keys::{load_secret_key, PrivateKey, PrivateKeyWithHashAlg};

use crate::error::SshError;

/// Verify that a private key file is not readable by group or other. On Unix a
/// mode with any of the `0o077` bits set is rejected. On other platforms this
/// is a no-op that returns `Ok`.
pub fn check_key_permissions(path: &Path) -> Result<(), SshError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(path)?;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(SshError::InsecureKeyPermissions {
                path: path.to_path_buf(),
                mode,
            });
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        // Confirm the file exists so a missing key is still reported early.
        let _ = std::fs::metadata(path)?;
        Ok(())
    }
}

/// Validate permissions, then load and decode a private key (optionally
/// passphrase-protected). The passphrase is borrowed, used, and never stored.
pub fn load_private_key(path: &Path, passphrase: Option<&str>) -> Result<PrivateKey, SshError> {
    check_key_permissions(path)?;
    load_secret_key(path, passphrase).map_err(|e| SshError::KeyLoad {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })
}

/// Wrap a loaded key for public-key authentication. For RSA keys, `None` maps
/// to the legacy SHA-1 hash; the client can negotiate a better one separately.
pub fn key_for_auth(key: PrivateKey) -> PrivateKeyWithHashAlg {
    PrivateKeyWithHashAlg::new(Arc::new(key), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn write_key(dir: &Path, name: &str) -> std::path::PathBuf {
        use std::io::Write;
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        // Not a real key; permission checks run before any parsing.
        writeln!(f, "-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn rejects_group_or_other_readable_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = write_key(dir.path(), "id_bad");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = check_key_permissions(&path).unwrap_err();
        assert!(matches!(err, SshError::InsecureKeyPermissions { .. }));
    }

    #[cfg(unix)]
    #[test]
    fn accepts_owner_only_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = write_key(dir.path(), "id_ok");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(check_key_permissions(&path).is_ok());
    }

    #[test]
    fn missing_key_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let err = check_key_permissions(&dir.path().join("nope")).unwrap_err();
        assert!(matches!(err, SshError::Io(_)));
    }
}
