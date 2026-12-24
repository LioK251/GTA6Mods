use crate::vicehook::native;

/// 16-byte GTA VI entity/ped/vehicle handle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Handle {
    pub lo: u64,
    pub hi: u64,
}

impl Handle {
    pub fn from_cells(cells: [u64; 2]) -> Self {
        Self {
            lo: cells[0],
            hi: cells[1],
        }
    }

    pub fn valid(self) -> bool {
        self.lo != 0 || self.hi != 0
    }
}

/// 3D vector packed into 2 u64 cells (16 bytes) per GTA VI ABI.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn pack(self) -> [u64; 2] {
        let lo = u64::from(self.x.to_bits()) | (u64::from(self.y.to_bits()) << 32);
        let hi = u64::from(self.z.to_bits());
        [lo, hi]
    }

    pub fn unpack(cells: [u64; 2]) -> Self {
        let x = f32::from_bits(cells[0] as u32);
        let y = f32::from_bits((cells[0] >> 32) as u32);
        let z = f32::from_bits(cells[1] as u32);
        Self { x, y, z }
    }

    pub fn dist2d(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn dist3d(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        let dz = self.z - other.z;
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

#[inline]
fn f32_cell(v: f32) -> u64 {
    u64::from(v.to_bits())
}

#[inline]
fn as_bool(cells: [u64; 2]) -> bool {
    (cells[0] & 0xFFFF_FFFF) != 0
}

#[inline]
fn as_i32(cells: [u64; 2]) -> i32 {
    cells[0] as i32
}

#[inline]
fn as_f32(cells: [u64; 2]) -> f32 {
    f32::from_bits(cells[0] as u32)
}

// --- Binary-verified GTA VI Native Hashes ---
pub mod hash {
    pub const GET_CURRENT_LANGUAGE: u64 = 0x397CA033246E825A;

    pub const GET_IS_INITIAL_LOADING_SCREEN_ACTIVE: u64 = 0x24BA3073F323F757;
    pub const GET_IS_LOADING_SCREEN_ACTIVE: u64 = 0x6F9A64F38E2B40A7;
    pub const IS_CUTSCENE_PLAYING: u64 = 0x5729033625EDA6F2;
    pub const IS_SCREEN_FADED_IN: u64 = 0x0430B50DC8065BD9;

    pub const PLAYER_PED_ID: u64 = 0x6471F11FF69D8A77;
    pub const DOES_ENTITY_EXIST: u64 = 0xD1F0E9882BD42914;
    pub const GET_ENTITY_COORDS: u64 = 0x6C660BB25792A0F9;
    pub const GET_ENTITY_HEADING: u64 = 0x91D0AAF83DCF226A;
    pub const GET_ENTITY_SPEED: u64 = 0x5ACC207E04945AEF;
    pub const IS_ENTITY_IN_AIR: u64 = 0xB68DFF497791C813;

    pub const IS_PED_DEAD_OR_DYING: u64 = 0x7736AFC7CCE82124;
    pub const IS_PED_IN_ANY_VEHICLE: u64 = 0xE2DA35F466854298;
    pub const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D157829F6B52FE;
    pub const GET_PED_IN_VEHICLE_SEAT: u64 = 0x8F49AC9944BF22DD;
    pub const GET_VEHICLE_CLASS: u64 = 0xB9A1D69F41F0839E;
    pub const GET_IS_VEHICLE_ENGINE_RUNNING: u64 = 0xD33613CFE552CF8A;

    pub const IS_PED_IN_PARACHUTE_FREE_FALL: u64 = 0xF0E3EDFF82317425;
    pub const IS_PED_SWIMMING_UNDER_WATER: u64 = 0xAC66D0CB3FDB7965;
    pub const IS_PED_SWIMMING: u64 = 0xED6A4B3D621CD89C;
    pub const IS_PED_CLIMBING: u64 = 0xB74019DCAC1734B0;
    pub const IS_PED_ON_FOOT: u64 = 0x4C80A64DFE011982;
    pub const IS_PED_SPRINTING: u64 = 0xD3F03E97A81BA832;

    pub const GET_INTERIOR_FROM_ENTITY: u64 = 0xA89B909E4BE89767;

    pub const DRAW_LIGHT_WITH_RANGE: u64 = 0xF206D80B2D261FB3;
    pub const SHAKE_GAMEPLAY_CAM: u64 = 0xAFADFAD6264CE4B9;
    pub const SET_CONTROL_SHAKE: u64 = 0xECA72F2AB74C7793;
    pub const GET_GAME_TIMER: u64 = 0x582C0998B0981713;
    pub const GET_INTERIOR_AT_COORDS: u64 = 0xA3B96F8F322C9361;
    pub const GET_INTERIOR_FROM_COLLISION: u64 = 0xDE705969AFAB2E5A;

    pub const TURN_AMBIENT_EMITTER_RADIO_OFF: u64 = 0xAAF5D19F69153025;
    pub const TURN_AMBIENT_EMITTER_RADIO_ON: u64 = 0xAAC8A97B64B0F9E2;
    pub const SET_AMBIENT_EMITTER_RADIO_VOLUME: u64 = 0xC7AD452EE867FB7E;
}

/// Returns current game language ID (7 = Russian in RAGE / GTA VI).
pub fn get_current_language() -> i32 {
    as_i32(native(hash::GET_CURRENT_LANGUAGE, &[]))
}

pub fn is_russian_language() -> bool {
    get_current_language() == 7
}

pub fn player_ped_id() -> Handle {
    Handle::from_cells(native(hash::PLAYER_PED_ID, &[]))
}

pub fn does_entity_exist(entity: Handle) -> bool {
    entity.valid() && as_bool(native(hash::DOES_ENTITY_EXIST, &[entity.lo, entity.hi]))
}

pub fn get_entity_coords(entity: Handle) -> Vec3 {
    if !entity.valid() {
        return Vec3::default();
    }
    Vec3::unpack(native(hash::GET_ENTITY_COORDS, &[entity.lo, entity.hi, 1]))
}

pub fn get_entity_heading_rad(entity: Handle) -> f32 {
    if !entity.valid() {
        return 0.0;
    }
    as_f32(native(hash::GET_ENTITY_HEADING, &[entity.lo, entity.hi]))
}

pub fn get_entity_speed(entity: Handle) -> f32 {
    if !entity.valid() {
        return 0.0;
    }
    as_f32(native(hash::GET_ENTITY_SPEED, &[entity.lo, entity.hi]))
}

pub fn is_entity_in_air(entity: Handle) -> bool {
    entity.valid() && as_bool(native(hash::IS_ENTITY_IN_AIR, &[entity.lo, entity.hi]))
}

pub fn is_ped_dead_or_dying(ped: Handle) -> bool {
    ped.valid() && as_bool(native(hash::IS_PED_DEAD_OR_DYING, &[ped.lo, ped.hi, 1]))
}

pub fn is_ped_in_any_vehicle(ped: Handle) -> bool {
    ped.valid()
        && as_bool(native(
            hash::IS_PED_IN_ANY_VEHICLE,
            &[ped.lo, ped.hi, 0, 0, 0],
        ))
}

pub fn get_vehicle_ped_is_using(ped: Handle) -> Handle {
    if !ped.valid() {
        return Handle::default();
    }
    Handle::from_cells(native(hash::GET_VEHICLE_PED_IS_USING, &[ped.lo, ped.hi, 0]))
}

pub fn get_ped_in_vehicle_seat(vehicle: Handle, seat: i32) -> Handle {
    if !vehicle.valid() {
        return Handle::default();
    }
    Handle::from_cells(native(
        hash::GET_PED_IN_VEHICLE_SEAT,
        &[vehicle.lo, vehicle.hi, u64::from(seat as u32)],
    ))
}

pub fn get_vehicle_class(vehicle: Handle) -> i32 {
    if !vehicle.valid() {
        return -1;
    }
    as_i32(native(hash::GET_VEHICLE_CLASS, &[vehicle.lo, vehicle.hi]))
}

pub fn get_is_vehicle_engine_running(vehicle: Handle) -> bool {
    vehicle.valid()
        && as_bool(native(
            hash::GET_IS_VEHICLE_ENGINE_RUNNING,
            &[vehicle.lo, vehicle.hi],
        ))
}

pub fn is_ped_in_parachute_free_fall(ped: Handle) -> bool {
    ped.valid()
        && as_bool(native(
            hash::IS_PED_IN_PARACHUTE_FREE_FALL,
            &[ped.lo, ped.hi],
        ))
}

pub fn is_ped_swimming_under_water(ped: Handle) -> bool {
    ped.valid() && as_bool(native(hash::IS_PED_SWIMMING_UNDER_WATER, &[ped.lo, ped.hi]))
}

pub fn is_ped_swimming(ped: Handle) -> bool {
    ped.valid() && as_bool(native(hash::IS_PED_SWIMMING, &[ped.lo, ped.hi]))
}

pub fn is_ped_climbing(ped: Handle) -> bool {
    ped.valid() && as_bool(native(hash::IS_PED_CLIMBING, &[ped.lo, ped.hi]))
}

pub fn is_ped_on_foot(ped: Handle) -> bool {
    ped.valid() && as_bool(native(hash::IS_PED_ON_FOOT, &[ped.lo, ped.hi]))
}

pub fn is_ped_sprinting(ped: Handle) -> bool {
    ped.valid() && as_bool(native(hash::IS_PED_SPRINTING, &[ped.lo, ped.hi]))
}

pub fn get_interior_from_entity(entity: Handle) -> i32 {
    if !entity.valid() {
        return 0;
    }
    as_i32(native(
        hash::GET_INTERIOR_FROM_ENTITY,
        &[entity.lo, entity.hi],
    ))
}

pub fn is_loading() -> bool {
    as_bool(native(hash::GET_IS_INITIAL_LOADING_SCREEN_ACTIVE, &[]))
        || as_bool(native(hash::GET_IS_LOADING_SCREEN_ACTIVE, &[]))
}

pub fn is_cutscene_playing() -> bool {
    as_bool(native(hash::IS_CUTSCENE_PLAYING, &[]))
}

pub fn is_screen_faded_in() -> bool {
    as_bool(native(hash::IS_SCREEN_FADED_IN, &[]))
}

pub fn game_timer() -> i32 {
    as_i32(native(hash::GET_GAME_TIMER, &[]))
}

pub fn pulse_pad(duration_ms: u8, intensity: u8) {
    native(
        hash::SET_CONTROL_SHAKE,
        &[0, duration_ms.into(), intensity.into()],
    );
}

pub fn set_emitter_radio(emitter: u32, on: bool) -> bool {
    let id = if on {
        hash::TURN_AMBIENT_EMITTER_RADIO_ON
    } else {
        hash::TURN_AMBIENT_EMITTER_RADIO_OFF
    };
    as_bool(native(id, &[emitter.into()]))
}

/// Draws a dynamic point light for the current frame.
/// Verified layout: v3(2 cells), i32 r, i32 g, i32 b, f32 range, f32 intensity.
pub fn draw_light_with_range(pos: Vec3, r: i32, g: i32, b: i32, range: f32, intensity: f32) {
    let p = pos.pack();
    native(
        hash::DRAW_LIGHT_WITH_RANGE,
        &[
            p[0],
            p[1],
            r.clamp(0, 255) as u64,
            g.clamp(0, 255) as u64,
            b.clamp(0, 255) as u64,
            f32_cell(range),
            f32_cell(intensity),
        ],
    );
}

pub fn interior_at(pos: Vec3) -> i32 {
    let id = as_i32(native(hash::GET_INTERIOR_AT_COORDS, &pos.pack()));
    if id != 0 {
        id
    } else {
        as_i32(native(hash::GET_INTERIOR_FROM_COLLISION, &pos.pack()))
    }
}

/// Triggers a subtle gameplay camera shake (JOAAT32 hash + amplitude).
pub fn shake_gameplay_cam(shake_hash: u32, amplitude: f32) {
    if shake_hash == 0 || !amplitude.is_finite() {
        return;
    }
    native(
        hash::SHAKE_GAMEPLAY_CAM,
        &[u64::from(shake_hash), f32_cell(amplitude)],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vec3_pack_unpack_roundtrip() {
        let v = Vec3::new(-679.5, 482.7, 14.25);
        let packed = v.pack();
        let unpacked = Vec3::unpack(packed);
        assert_eq!(v, unpacked);
    }
}
