//! Immutable pixel storage shared between the Shell worker and UI renderer.
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Deref,
    sync::OnceLock,
};

#[derive(Debug)]
pub struct IconPixels {
    data: Vec<u8>,
    fingerprint: OnceLock<u64>,
}

impl From<Vec<u8>> for IconPixels {
    fn from(data: Vec<u8>) -> Self {
        Self {
            data,
            fingerprint: OnceLock::new(),
        }
    }
}

impl Deref for IconPixels {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl IconPixels {
    /// A process-local texture cache key. The renderer also checks the shape.
    /// No mutable access is exposed after the pixel vector is transferred.
    pub fn fingerprint(&self) -> u64 {
        *self.fingerprint.get_or_init(|| Self::hash_bytes(self))
    }

    pub fn hash_bytes(pixels: &[u8]) -> u64 {
        let mut hash = DefaultHasher::new();
        pixels.hash(&mut hash);
        hash.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_copies_share_a_key_and_replacements_do_not() {
        let first = IconPixels::from(vec![10; 64]);
        assert!(first.fingerprint.get().is_none());
        let key = first.fingerprint();
        assert_eq!(first.fingerprint.get(), Some(&key));
        assert_eq!(key, IconPixels::from(first.to_vec()).fingerprint());
        let mut pixels = first.to_vec();
        pixels[63] += 1;
        assert_ne!(key, IconPixels::from(pixels).fingerprint());
        assert_eq!(key, first.fingerprint());
    }
}
