//! How the app takes memory from the system.
//!
//! Showing video takes and frees large blocks all the time: every picture
//! received is megabytes, and so is each copy of one on its way to a
//! screen. On Linux, glibc first takes such blocks straight from the
//! system and gives them straight back, but after the first one is freed
//! it raises the size it treats that way (up to 32 MiB) and from then on
//! keeps them in its heaps. Each thread that allocates has a heap of its
//! own, and a heap is only given back from its end: so the app comes to
//! hold several times the memory it is using, and more the longer it
//! runs.

/// Blocks this size and larger come from the system and go back to it when
/// freed: glibc's own starting point, kept from rising.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const LARGE_BLOCK: i32 = 128 << 10;

/// glibc's name for that size among its options.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const M_MMAP_THRESHOLD: i32 = -3;

/// Have large blocks given back to the system as soon as they are freed.
/// Call it first thing, before any other thread allocates. It leaves a
/// threshold set in the environment (`MALLOC_MMAP_THRESHOLD_`) alone, and
/// does nothing where the allocator is not glibc's.
pub fn return_large_blocks() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none() {
        unsafe extern "C" {
            fn mallopt(param: i32, value: i32) -> i32;
        }
        // SAFETY: sets one of the allocator's options; it takes any value.
        unsafe { mallopt(M_MMAP_THRESHOLD, LARGE_BLOCK) };
    }
}
