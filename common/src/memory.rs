use std::ffi::c_void;

pub fn read<T: bytemuck::Pod + Default>(at: u64) -> Option<T> {
    let mut value = [T::default()];
    read_into(at, &mut value).then_some(value[0])
}

pub fn read_all<T: bytemuck::Pod + Default>(at: u64, count: usize) -> Option<Vec<T>> {
    let mut values = vec![T::default(); count];
    read_into(at, &mut values).then_some(values)
}

pub fn write<T: bytemuck::Pod>(at: u64, value: T) -> bool {
    write_all(at, &[value])
}

pub fn write_all<T: bytemuck::Pod>(at: u64, values: &[T]) -> bool {
    let size = size_of_val(values);
    let mut done = 0usize;
    unsafe {
        WriteProcessMemory(
            GetCurrentProcess(),
            at as *mut c_void,
            values.as_ptr().cast(),
            size,
            &mut done,
        ) != 0
            && done == size
    }
}

pub fn matches(at: u64, code: &[u8]) -> bool {
    read_all::<u8>(at, code.len()).is_some_and(|found| found == code)
}

fn read_into<T: bytemuck::Pod>(at: u64, out: &mut [T]) -> bool {
    let size = size_of_val(out);
    let mut done = 0usize;
    unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at as *const c_void,
            out.as_mut_ptr().cast(),
            size,
            &mut done,
        ) != 0
            && done == size
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn ReadProcessMemory(
        process: *mut c_void,
        at: *const c_void,
        out: *mut c_void,
        size: usize,
        done: *mut usize,
    ) -> i32;
    fn WriteProcessMemory(
        process: *mut c_void,
        at: *mut c_void,
        data: *const c_void,
        size: usize,
        done: *mut usize,
    ) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
}
