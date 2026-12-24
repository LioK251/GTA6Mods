use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

const COMMIT: u32 = 0x3000;
const READ_WRITE: u32 = 0x04;
const EXECUTE_READ_WRITE: u32 = 0x40;

static BASE: AtomicU64 = AtomicU64::new(0);

pub fn set_base(base: u64) {
    BASE.store(base, Ordering::SeqCst);
}

pub fn image(offset: u64) -> u64 {
    BASE.load(Ordering::Relaxed) + offset
}

pub fn game<F: Copy>(offset: u64) -> F {
    function(image(offset))
}

pub fn function<F: Copy>(address: u64) -> F {
    const { assert!(size_of::<F>() == size_of::<u64>()) };
    unsafe { std::mem::transmute_copy(&address) }
}

pub use gta6_common::memory::{matches, read, read_all, write, write_all};

pub fn peek<T: Copy>(at: u64) -> T {
    unsafe { (at as *const T).read_unaligned() }
}

pub fn allocate(size: usize) -> Option<u64> {
    reserve(size, READ_WRITE)
}

pub fn allocate_code(size: usize) -> Option<u64> {
    reserve(size, EXECUTE_READ_WRITE)
}

fn reserve(size: usize, protect: u32) -> Option<u64> {
    let memory = unsafe { VirtualAlloc(std::ptr::null_mut(), size, COMMIT, protect) } as u64;
    (memory != 0).then_some(memory)
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
}
