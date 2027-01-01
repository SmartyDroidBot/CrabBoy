//! Texture packs: replace a game's decoded texture with the user's own
//! image, keyed by a hash of the original texture's bytes. The pack table is
//! plain data in the core; reading pack files from disk belongs to the
//! frontend. Hashing is FNV-1a over the texture bytes, so every host agrees
//! on the key.

use std::collections::BTreeMap;

/// A replacement image, row-major RGBA8.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Replacement {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

impl Replacement {
    pub fn new(width: u16, height: u16, rgba: Vec<u8>) -> Self {
        Replacement {
            width,
            height,
            rgba,
        }
    }

    /// Whether the pixel buffer is exactly `width * height * 4` bytes.
    pub fn is_valid(&self) -> bool {
        self.rgba.len() == self.width as usize * self.height as usize * 4
    }

    /// The colour at `(x, y)`, clamped to the image.
    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let x = x.min(self.width.saturating_sub(1) as u32) as usize;
        let y = y.min(self.height.saturating_sub(1) as u32) as usize;
        let at = (y * self.width as usize + x) * 4;
        if at + 4 <= self.rgba.len() {
            [
                self.rgba[at],
                self.rgba[at + 1],
                self.rgba[at + 2],
                self.rgba[at + 3],
            ]
        } else {
            [0; 4]
        }
    }
}

/// FNV-1a hash of a texture's bytes, the pack key.
pub fn hash_texture(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A table of replacement textures by hash.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct TexturePack {
    entries: BTreeMap<u64, Replacement>,
}

impl TexturePack {
    pub fn new() -> Self {
        TexturePack::default()
    }

    /// Add a replacement, refusing an invalid pixel buffer.
    pub fn insert(&mut self, hash: u64, replacement: Replacement) -> Result<(), String> {
        if !replacement.is_valid() {
            return Err(format!(
                "replacement is {} bytes, expected {}x{}x4",
                replacement.rgba.len(),
                replacement.width,
                replacement.height
            ));
        }
        self.entries.insert(hash, replacement);
        Ok(())
    }

    /// The replacement for a texture hash, if the pack has one.
    pub fn get(&self, hash: u64) -> Option<&Replacement> {
        self.entries.get(&hash)
    }

    /// Number of replacements.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_deterministic_and_sensitive_to_one_bit() {
        let a = hash_texture(b"crab");
        assert_eq!(a, hash_texture(b"crab"));
        assert_ne!(a, hash_texture(b"crad"));
    }

    #[test]
    fn a_pack_returns_replacements_by_texture_hash() {
        let mut pack = TexturePack::new();
        assert!(pack.is_empty());
        let original = [1u8, 2, 3, 4, 5, 6];
        let key = hash_texture(&original);
        let image = Replacement::new(2, 1, vec![10, 20, 30, 40, 50, 60, 70, 80]);
        pack.insert(key, image.clone()).unwrap();
        assert_eq!(pack.len(), 1);
        assert_eq!(pack.get(key), Some(&image));
        assert_eq!(pack.get(key ^ 1), None);
        assert_eq!(image.texel(1, 0), [50, 60, 70, 80]);
        assert_eq!(image.texel(9, 9), [50, 60, 70, 80]);
    }

    #[test]
    fn an_invalid_replacement_is_refused() {
        let mut pack = TexturePack::new();
        assert!(pack.insert(1, Replacement::new(2, 2, vec![0; 15])).is_err());
        assert!(pack.is_empty());
    }
}
