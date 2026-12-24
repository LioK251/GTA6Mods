use serde::Deserialize;

const REGIONS_JSON: &str = include_str!("../map_regions.json");

#[derive(Debug, Deserialize)]
struct RawRegion(String, i32, String, [f32; 4], Vec<[f32; 2]>);

#[derive(Debug)]
pub struct Region {
    pub label: String,
    pub priority: i32,
    pub bbox: [f32; 4], // [min_x, max_x, min_y, max_y]
    pub poly: Vec<[f32; 2]>,
}

pub struct RegionIndex {
    regions: Vec<Region>,
}

impl RegionIndex {
    pub fn load() -> Self {
        let mut parsed: Vec<Region> = serde_json::from_str::<Vec<RawRegion>>(REGIONS_JSON)
            .unwrap_or_default()
            .into_iter()
            .map(|r| Region {
                label: if r.1 == 2
                    && matches!(
                        r.0.as_str(),
                        "Southwind"
                            | "Grayson"
                            | "Bonanza"
                            | "Watson Bay"
                            | "Hamlet"
                            | "Millport"
                            | "Capri"
                            | "Key Lento"
                            | "Belville"
                            | "Waning Sands"
                    ) {
                    format!("In {}", r.0)
                } else {
                    match r.2.as_str() {
                        "vice_city" => "In Vice City",
                        "port_gellhorn" => "In Port Gellhorn",
                        "ambrosia" => "In Ambrosia",
                        "leonida_keys" => "In Leonida Keys",
                        "mount_kalaga" => "In Mount Kalaga",
                        "grassrivers" => "In Grassrivers",
                        _ => "In Leonida",
                    }
                    .to_owned()
                },
                priority: r.1,
                bbox: r.3,
                poly: r.4,
            })
            .collect();
        // Prefer land over broad water and county polygons.
        parsed.sort_by_key(|r| r.priority);
        Self { regions: parsed }
    }

    pub fn location(&self, x: f32, y: f32) -> Option<&str> {
        if !x.is_finite() || !y.is_finite() || (x == 0.0 && y == 0.0) {
            return None;
        }
        for r in &self.regions {
            if x < r.bbox[0] || x > r.bbox[1] || y < r.bbox[2] || y > r.bbox[3] {
                continue;
            }
            if point_in_polygon(x, y, &r.poly) {
                return Some(&r.label);
            }
        }
        None
    }
}

fn point_in_polygon(x: f32, y: f32, poly: &[[f32; 2]]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = (poly[i][0], poly[i][1]);
        let (xj, yj) = (poly[j][0], poly[j][1]);
        let intersect =
            ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi + f32::EPSILON) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_location_is_shown_across_neighborhoods() {
        let idx = RegionIndex::load();
        assert_eq!(idx.location(-5600., 6900.), Some("In Grayson"));
        assert_eq!(idx.location(-930., 3300.), Some("In Belville"));
        // NINE1NINE & The Vault are in Downtown Vice City
        assert_eq!(idx.location(-679.5, 482.7), Some("In Vice City"));
        assert_eq!(idx.location(-774.3, 467.3), Some("In Vice City"));
        assert_eq!(idx.location(f32::NAN, 0.), None);
        assert_eq!(idx.location(0., 0.), None);
        assert_eq!(idx.location(1641.3, 942.8), Some("In Vice City"));
    }
}
