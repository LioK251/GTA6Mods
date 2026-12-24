pub mod audio;
pub mod ini;
pub mod memory;
pub mod multiplayer;
pub mod music;
pub mod natives;
pub mod vicehook;

/// Case-insensitive 32-bit JOAAT hash (used by GTA VI for audio, weather, camera shakes, etc.).
pub fn joaat32(text: &str) -> u32 {
    let mut hash: u32 = 0;
    for b in text.bytes() {
        let lower = b.to_ascii_lowercase();
        hash = hash.wrapping_add(u32::from(lower));
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash = hash.wrapping_add(hash << 15);
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joaat32_known_values() {
        assert_eq!(joaat32(""), 0);
        assert_eq!(
            joaat32("SMALL_EXPLOSION_SHAKE"),
            joaat32("small_explosion_shake")
        );
    }
}
