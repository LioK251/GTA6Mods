use image::RgbaImage;
use std::io::Write;
use std::path::{Path, PathBuf};
type Color = [u8; 3];
type Pixel = [u8; 4];

pub const SIZE: u32 = 256;

const BLOCKS: usize = SIZE as usize / 4;
const BLOCK_BYTES: usize = 16;
const PAGE: usize = 0x1000;
const PIXELS: usize = BLOCKS * BLOCKS * BLOCK_BYTES;
const TILE_BLOCKS: usize = 16;
const TILE_BITS_X: [usize; 4] = [6, 7, 9, 11];
const TILE_BITS_Y: [usize; 4] = [4, 5, 8, 10];
const BC3: u32 = 77;
const LISTING_VERSION: u32 = 634;
const CHUNK_ALIGN: usize = 256;
const COMPRESSED: u64 = 8;

pub fn texture(key: u64) -> u64 {
    hash(texture_name(key).as_bytes())
}

pub fn pool_name(folder: &Path, key: u64) -> PathBuf {
    folder.join(format!("{key:016x}.ttpf"))
}

pub fn has_pool(folder: &Path, key: u64) -> bool {
    pool_name(folder, key).is_file()
}

pub fn write_rgba_pool(folder: &Path, key: u64, img: &RgbaImage) -> bool {
    let _ = std::fs::create_dir_all(folder);
    let Some(data) = pool(texture(key), &pixels(img)) else {
        return false;
    };
    std::fs::write(pool_name(folder, key), data).is_ok()
}

fn texture_name(key: u64) -> String {
    format!("viceradio_{key:016x}")
}

fn pool(texture: u64, pixels: &[u8]) -> Option<Vec<u8>> {
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    packed.write_all(pixels).ok()?;
    let packed = packed.finish().ok()?;
    let pad = packed.len().wrapping_neg() % CHUNK_ALIGN;
    let start = CHUNK_ALIGN + PAGE;
    let end = start + packed.len() + pad;
    let top = PAGE + pixels.len();
    let mut file = Vec::with_capacity(end);
    file.extend(b"RDS5");
    file.extend(3u32.to_le_bytes());
    for part in [
        22 << 56 | top as u64,
        chunk(CHUNK_ALIGN, 0, 0, 0),
        chunk(start, COMPRESSED, PAGE, pad),
        chunk(end, COMPRESSED, top, pad),
    ] {
        file.extend(part.to_le_bytes());
    }
    file.resize(CHUNK_ALIGN, 0);
    file.extend(b"ETPF");
    for part in [
        LISTING_VERSION,
        1,
        16,
        (SIZE - 1) | (SIZE - 1) << 14 | 1 << 28,
        BC3 << 3 | 1 << 21 | 2 << 23,
        1,
        0,
    ] {
        file.extend(part.to_le_bytes());
    }
    file.extend(texture.to_le_bytes());
    file.resize(start, 0);
    file.extend(&packed);
    file.resize(end, 0);
    Some(file)
}

fn chunk(offset: usize, codec: u64, address: usize, pad: usize) -> u64 {
    (offset / CHUNK_ALIGN) as u64
        | codec << 26
        | ((address / PAGE) as u64) << 30
        | (pad as u64) << 52
}

fn pixels(image: &RgbaImage) -> Vec<u8> {
    let mut out = vec![0; PIXELS];
    for y in 0..BLOCKS {
        for x in 0..BLOCKS {
            let spread = |value: usize, bits: [usize; 4]| {
                bits.iter()
                    .enumerate()
                    .map(|(bit, to)| (value >> bit & 1) << to)
                    .sum::<usize>()
            };
            let tile = y / TILE_BLOCKS * (BLOCKS / TILE_BLOCKS) + x / TILE_BLOCKS;
            let at = tile * PAGE + spread(x, TILE_BITS_X) + spread(y, TILE_BITS_Y);
            let pixels = std::array::from_fn(|i| {
                image
                    .get_pixel((x * 4 + i % 4) as u32, (y * 4 + i / 4) as u32)
                    .0
            });
            out[at..at + BLOCK_BYTES].copy_from_slice(&bc3(&pixels));
        }
    }
    out
}

fn bc3(pixels: &[Pixel; 16]) -> [u8; BLOCK_BYTES] {
    let colors: [Color; 16] = pixels.map(|[red, green, blue, _]| [red, green, blue]);
    let mut ends = (colors[0], colors[0]);
    for (at, color) in colors.iter().enumerate() {
        for other in &colors[at + 1..] {
            if distance(*color, *other) > distance(ends.0, ends.1) {
                ends = (*color, *other);
            }
        }
    }
    let (low, high) = (
        to_565(ends.0).min(to_565(ends.1)),
        to_565(ends.0).max(to_565(ends.1)),
    );
    let (a, b) = (from_565(high), from_565(low));
    let palette = [a, b, mix(a, b), mix(b, a)];
    let nearest = |color: &Color| {
        (0..4)
            .min_by_key(|at| distance(*color, palette[*at as usize]))
            .unwrap_or(0u32)
    };
    let indices = colors.iter().enumerate().fold(0, |indices, (at, color)| {
        indices | nearest(color) << (2 * at)
    });
    let mut block = [0; BLOCK_BYTES];
    block[..8].copy_from_slice(&alpha_block(&pixels.map(|[.., alpha]| alpha)));
    block[8..10].copy_from_slice(&high.to_le_bytes());
    block[10..12].copy_from_slice(&low.to_le_bytes());
    block[12..].copy_from_slice(&indices.to_le_bytes());
    block
}

fn alpha_block(alphas: &[u8; 16]) -> [u8; 8] {
    let (high, low) = (
        alphas.iter().copied().max().unwrap_or(u8::MAX),
        alphas.iter().copied().min().unwrap_or(u8::MAX),
    );
    let palette: [u8; 8] = std::array::from_fn(|at| match at {
        0 => high,
        1 => low,
        _ => {
            ((8 - at as u16) * u16::from(high) + (at as u16 - 1) * u16::from(low)).div_ceil(7) as u8
        }
    });
    let nearest = |alpha: u8| {
        (0..8u64)
            .min_by_key(|at| palette[*at as usize].abs_diff(alpha))
            .unwrap_or(0)
    };
    let indices = alphas
        .iter()
        .enumerate()
        .fold(0u64, |indices, (at, alpha)| {
            indices | nearest(*alpha) << (3 * at)
        });
    let mut block = [high, low, 0, 0, 0, 0, 0, 0];
    block[2..].copy_from_slice(&indices.to_le_bytes()[..6]);
    block
}

fn distance(a: Color, b: Color) -> i32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (i32::from(*a) - i32::from(b)).pow(2))
        .sum()
}

fn mix(a: Color, b: Color) -> Color {
    std::array::from_fn(|at| ((2 * u16::from(a[at]) + u16::from(b[at])) / 3) as u8)
}

fn to_565([r, g, b]: Color) -> u16 {
    let scale = |value: u8, to: u16| (u32::from(value) * u32::from(to) + 127) as u16 / 255;
    scale(r, 31) << 11 | scale(g, 63) << 5 | scale(b, 31)
}

fn from_565(value: u16) -> Color {
    [
        (value >> 11) * 8 + (value >> 13),
        (value >> 5 & 63) * 4 + (value >> 9 & 3),
        (value & 31) * 8 + (value >> 2 & 7),
    ]
    .map(|value| value as u8)
}

pub fn hash(data: &[u8]) -> u64 {
    const FIRST: u64 = 0x87C3_7B91_1142_53D5;
    const SECOND: u64 = 0x4CF5_AD43_2745_937F;
    let word = |part: &[u8]| {
        part.iter()
            .rev()
            .fold(0, |word, byte| word << 8 | u64::from(*byte))
    };
    let first = |word: u64| {
        word.wrapping_mul(FIRST)
            .rotate_left(31)
            .wrapping_mul(SECOND)
    };
    let second = |word: u64| {
        word.wrapping_mul(SECOND)
            .rotate_left(33)
            .wrapping_mul(FIRST)
    };
    let (mut a, mut b) = (0u64, 0u64);
    let (parts, rest) = data.as_chunks::<16>();
    for part in parts {
        a = (a ^ first(word(&part[..8])))
            .rotate_left(27)
            .wrapping_add(b)
            .wrapping_mul(5)
            .wrapping_add(0x52DC_E729);
        b = (b ^ second(word(&part[8..])))
            .rotate_left(31)
            .wrapping_add(a)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5AB5);
    }
    let (low, high) = rest.split_at(rest.len().min(8));
    let length = data.len() as u64;
    a ^= first(word(low)) ^ length;
    b ^= second(word(high)) ^ length;
    a = a.wrapping_add(b);
    b = b.wrapping_add(a);
    finish(a).wrapping_add(finish(b))
}

fn finish(mut value: u64) -> u64 {
    value = (value ^ value >> 33).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    value = (value ^ value >> 33).wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    value ^ value >> 33
}
