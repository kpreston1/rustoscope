//! Reading PR metadata with `gh` and repository contents with `git`.

pub mod blob;
pub mod gh;
pub mod git;

/// True if `s` looks like a full git object id (SHA-1 or SHA-256, hex).
/// Values from `gh` are checked with this before being passed to `git`.
pub fn is_full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_sha_validation() {
        assert!(is_full_sha("0123456789abcdef0123456789abcdef01234567"));
        assert!(!is_full_sha("0123456"));
        assert!(!is_full_sha("--upload-pack=evil0123456789abcdef01234567"));
    }
}
