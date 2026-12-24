use gta6_common::natives::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ClubId {
    Nine1Nine = 1,
    TheVault,
}

#[derive(Debug, Clone, Copy)]
pub struct ClubPalette {
    pub primary: (i32, i32, i32),
    pub secondary: (i32, i32, i32),
    pub accent: (i32, i32, i32),
    pub strobe: (i32, i32, i32),
}

#[derive(Debug, Clone, Copy)]
pub struct ClubDef {
    pub id: ClubId,
    pub folder: &'static str,
    pub center: Vec3,
    pub interior_radius: f32,
    pub exterior_hear_radius: f32,
    pub palette: ClubPalette,
}

/// Verified Downtown Vice City coordinates from Kerosene `locations.txt`:
/// - NINE1NINE: (-679.5, 482.7)
/// - The Vault: (-774.3, 467.3)
pub const CLUBS: [ClubDef; 2] = [
    ClubDef {
        id: ClubId::Nine1Nine,
        folder: "NINE1NINE",
        center: Vec3::new(-679.5, 482.7, 15.0),
        interior_radius: 36.0,
        exterior_hear_radius: 38.0,
        // Opium / Vamp aesthetic: crimson red, deep violet, hot magenta, stark white strobes
        palette: ClubPalette {
            primary: (255, 18, 45),
            secondary: (155, 20, 255),
            accent: (255, 0, 120),
            strobe: (255, 240, 245),
        },
    },
    ClubDef {
        id: ClubId::TheVault,
        folder: "THE_VAULT",
        center: Vec3::new(-774.3, 467.3, 15.0),
        interior_radius: 36.0,
        exterior_hear_radius: 38.0,
        // Underground luxury vault aesthetic: electric cyan, vault gold, crimson drop, ice-white strobes
        palette: ClubPalette {
            primary: (0, 225, 255),
            secondary: (255, 175, 20),
            accent: (255, 30, 80),
            strobe: (230, 250, 255),
        },
    },
];

pub fn detect_club(
    pos: Vec3,
    interior: i32,
    at: impl Fn(Vec3) -> i32,
) -> Option<(&'static ClubDef, bool, f32)> {
    if !pos.is_finite() {
        return None;
    }
    for club in &CLUBS {
        let dist = pos.dist2d(club.center);
        if dist > club.exterior_hear_radius || (pos.z - club.center.z).abs() > 25.0 {
            continue;
        }
        let probe = Vec3::new(club.center.x, club.center.y, pos.z);
        let inside = interior != 0 && dist <= club.interior_radius && at(probe) == interior;
        if inside || interior == 0 {
            return Some((club, inside, dist));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_only_the_club_interior() {
        for club in &CLUBS {
            let (found, inside, _) = detect_club(club.center, 42, |p| {
                assert_eq!(p, club.center);
                42
            })
            .unwrap();
            assert_eq!(found.id, club.id);
            assert!(inside);
            assert!(!detect_club(club.center, 0, |_| 42).unwrap().1);
            assert!(detect_club(club.center, 9, |_| 42).is_none());
            assert!(
                detect_club(
                    Vec3 {
                        z: 90.,
                        ..club.center
                    },
                    0,
                    |_| 0
                )
                .is_none()
            );
        }
    }
}
