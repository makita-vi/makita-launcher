//! Keeps the Linux launcher runnable on glibc 2.34+ when it is built on a
//! newer system (Arch: 2.43). Linking there binds these functions to symbol
//! versions older systems do not have (acosf/atan2f@GLIBC_2.43,
//! hypotf@2.35, pidfd_*@2.39), and the loader then refuses to start the
//! program. Defined here, the executable needs none of them from libc.
//! ship/build.sh checks the result (`objdump -T`).

use std::hint::black_box;

// f32 math by way of the f64 functions, which every glibc has.
// (black_box: keeps LLVM from turning these back into the f32 calls.)

#[unsafe(no_mangle)]
pub extern "C" fn acosf(x: f32) -> f32 {
    black_box(x as f64).acos() as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    black_box(y as f64).atan2(black_box(x as f64)) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn hypotf(x: f32, y: f32) -> f32 {
    // (f64 hypot is versioned 2.35 too; in f64 the squares of any f32 neither
    // overflow nor lose what an f32 result can show.)
    let (x, y) = (black_box(x as f64), black_box(y as f64));
    (x * x + y * y).sqrt() as f32
}

/// std only calls these for `Command`s that ask for a pidfd, which the
/// launcher never does; "not supported" makes std take its usual path.
#[unsafe(no_mangle)]
pub extern "C" fn pidfd_spawnp(
    _pidfd: *mut i32,
    _path: *const u8,
    _actions: *const u8,
    _attr: *const u8,
    _argv: *const *const u8,
    _envp: *const *const u8,
) -> i32 {
    38 // ENOSYS
}

#[unsafe(no_mangle)]
pub extern "C" fn pidfd_getpid(_pidfd: i32) -> i32 {
    -1
}

#[cfg(test)]
mod tests {
    #[test]
    fn math_matches() {
        assert!((super::acosf(0.5) - 0.5f64.acos() as f32).abs() < 1e-6);
        assert!((super::atan2f(1.0, -1.0) - 2.356_194_5).abs() < 1e-6);
        assert_eq!(super::hypotf(3.0, 4.0), 5.0);
    }
}
