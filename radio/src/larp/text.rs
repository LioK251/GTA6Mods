use super::hash::name_hash;
use super::vise;

const FIRST_ID: u32 = 1_986_625_000;

pub fn show_song(id: u32, title: &str, artist: &str) -> bool {
    vise::set_text(name_hash(&format!("{id}S")), title)
        && vise::set_text(name_hash(&format!("{id}A")), artist)
}

pub fn next_song_id(station: u32, shown: u32) -> u32 {
    let id = FIRST_ID + 2 * station;
    if shown == id { id + 1 } else { id }
}

pub fn show_name(station: u32, name: &str) -> bool {
    vise::set_text(name_label(station), name)
}

pub fn name_label(station: u32) -> u32 {
    name_hash(&format!("{}N", FIRST_ID + 2 * station))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_songs_in_a_row_never_share_a_label_nor_do_two_stations() {
        for station in 0..300 {
            let first = next_song_id(station, 0);
            let second = next_song_id(station, first);
            assert_ne!(first, second);
            assert_eq!(next_song_id(station, second), first);
            assert!(second < next_song_id(station + 1, 0));
        }
    }
}
