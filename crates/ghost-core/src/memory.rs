//! What Ghost's memory is made of (#196): the process as the kernel sees it, the heap as
//! glibc and Rust see it, and what each speech model cost to load. Numbers only: no
//! words, no paths, nothing a model or an app said.
//!
//! The parts, from the outside in:
//!
//! - **The process** (`/proc/self/status`): resident, anonymous, file-backed and swapped
//!   memory, the peak, threads, open files.
//! - **glibc's heap** (`mallinfo2`): what `malloc` has handed out and not had back
//!   (`in_use`), and what it holds free without giving it to the kernel (`free`). Both Rust
//!   and the native libraries (ONNX Runtime, espeak-ng, PipeWire) allocate through it, so
//!   a large `free` is fragmentation, not a leak in anyone's code.
//! - **Rust's heap** ([`Counting`], when the binary installs it): every byte Ghost's own
//!   code holds. `in_use` less this is what the native libraries hold.
//! - **The models** ([`Load`]): what each cost to load, measured around the load.
//!
//! Anonymous memory less the heap is the rest: model weights ONNX Runtime mapped itself,
//! thread stacks, the allocator's own bookkeeping.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};

const KIB: u64 = 1024;

/// The process as the kernel sees it, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Process {
    /// Resident in RAM (`VmRSS`).
    pub resident: u64,
    /// Resident and anonymous: the heap, the models' weights, stacks (`RssAnon`).
    pub anonymous: u64,
    /// Resident and backed by a file: the binary, its libraries (`RssFile`).
    pub file: u64,
    /// Pushed out to swap (`VmSwap`).
    pub swapped: u64,
    /// The most ever resident (`VmHWM`).
    pub peak_resident: u64,
    pub threads: u64,
    pub open_files: u64,
}

/// `/proc/<pid>/status`'s memory lines, read. A line that is missing reads as 0.
pub fn parse_status(text: &str) -> Process {
    let mut p = Process::default();
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let value = rest
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        match key {
            "VmRSS" => p.resident = value * KIB,
            "RssAnon" => p.anonymous = value * KIB,
            "RssFile" => p.file = value * KIB,
            "VmSwap" => p.swapped = value * KIB,
            "VmHWM" => p.peak_resident = value * KIB,
            "Threads" => p.threads = value,
            _ => {}
        }
    }
    p
}

/// This process, now. All zeros where `/proc` can't be read.
pub fn process() -> Process {
    let mut p = parse_status(&std::fs::read_to_string("/proc/self/status").unwrap_or_default());
    p.open_files = std::fs::read_dir("/proc/self/fd")
        .map(|d| d.count() as u64)
        .unwrap_or(0);
    p
}

/// Anonymous memory now, the one number a load or a run is measured by.
pub fn anonymous() -> u64 {
    parse_status(&std::fs::read_to_string("/proc/self/status").unwrap_or_default()).anonymous
}

/// glibc's heap, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heap {
    /// Handed out by `malloc` and not freed yet, from its arenas and its own mappings.
    pub in_use: u64,
    /// Freed and held by `malloc` for later, not given back to the kernel.
    pub free: u64,
    /// Of `in_use`, what `malloc` mapped on its own for large blocks.
    pub mapped: u64,
}

/// glibc's heap now, or None off glibc. `mallinfo2` takes each arena's lock in turn: cheap
/// for a report or a sample, not for a hot path.
pub fn heap() -> Option<Heap> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: mallinfo2 has no preconditions and returns a plain struct by value.
        let m = unsafe { libc::mallinfo2() };
        Some(Heap {
            in_use: (m.uordblks + m.hblkhd) as u64,
            free: m.fordblks as u64,
            mapped: m.hblkhd as u64,
        })
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        None
    }
}

/// The global allocator that counts what Rust code holds: the system's allocator with one
/// relaxed add or subtract per call. A binary opts in with
/// `#[global_allocator] static A: Counting = Counting;`, and [`rust_heap`] reads it.
pub struct Counting;

/// Bytes Rust code holds now; signed so a free racing its alloc's add never wraps.
static RUST_HEAP: AtomicI64 = AtomicI64::new(0);

// SAFETY: every call is passed to `System` unchanged; the counter only observes sizes.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract is System's.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            RUST_HEAP.fetch_add(layout.size() as i64, Ordering::Relaxed);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as alloc.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            RUST_HEAP.fetch_add(layout.size() as i64, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as alloc.
        unsafe { System.dealloc(ptr, layout) };
        RUST_HEAP.fetch_sub(layout.size() as i64, Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: as alloc.
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            RUST_HEAP.fetch_add(new_size as i64 - layout.size() as i64, Ordering::Relaxed);
        }
        p
    }
}

/// What Rust code holds now, or None when the binary did not install [`Counting`].
pub fn rust_heap() -> Option<u64> {
    let n = RUST_HEAP.load(Ordering::Relaxed);
    (n > 0).then_some(n as u64)
}

/// What one model cost to load: how long, and how much anonymous memory the process
/// gained over it. Measured from the whole process, so a load beside other work counts
/// that work too; the daemon loads its models one after another at its start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Load {
    /// The model's name in Ghost's own code (`parakeet`, `kokoro`, `smart_turn`, ...).
    pub model: String,
    pub ms: u64,
    /// Anonymous memory gained; 0 when it went down.
    pub bytes: u64,
}

/// Run `load` and say what it cost.
pub fn measure_load<T>(model: &str, load: impl FnOnce() -> T) -> (T, Load) {
    let before = anonymous();
    let started = Instant::now();
    let out = load();
    let ms = started.elapsed().as_millis() as u64;
    let bytes = anonymous().saturating_sub(before);
    (
        out,
        Load {
            model: model.to_string(),
            ms,
            bytes,
        },
    )
}

/// Everything above, at one moment: what `GET /memory` and a kept sample are made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub process: Process,
    pub heap: Option<Heap>,
    pub rust_heap: Option<u64>,
}

/// The process, glibc's heap and Rust's, now.
pub fn snapshot() -> Snapshot {
    Snapshot {
        process: process(),
        heap: heap(),
        rust_heap: rust_heap(),
    }
}

/// How long the daemon keeps its samples (#196): a week of 15-minute samples, 672 rows.
pub const SAMPLES_KEPT_DAYS: i64 = 7;
/// How often the daemon takes one.
pub const SAMPLE_EVERY_SECS: u64 = 15 * 60;

/// One kept sample: the snapshot's numbers and the runtime's live tasks, so growth over
/// days shows as a line (`memory_samples` in the store).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub at: chrono::DateTime<chrono::Utc>,
    pub resident: u64,
    pub anonymous: u64,
    pub swapped: u64,
    pub heap_in_use: Option<u64>,
    pub heap_free: Option<u64>,
    pub rust_heap: Option<u64>,
    pub threads: u64,
    pub open_files: u64,
    /// Tasks alive on the async runtime; a number that only climbs is a task left behind.
    pub tasks: Option<u64>,
}

impl Sample {
    pub fn new(at: chrono::DateTime<chrono::Utc>, s: &Snapshot, tasks: Option<u64>) -> Self {
        Self {
            at,
            resident: s.process.resident,
            anonymous: s.process.anonymous,
            swapped: s.process.swapped,
            heap_in_use: s.heap.map(|h| h.in_use),
            heap_free: s.heap.map(|h| h.free),
            rust_heap: s.rust_heap,
            threads: s.process.threads,
            open_files: s.process.open_files,
            tasks,
        }
    }
}

/// `bytes` as a person reads it: `512 B`, `3.4 MB`, `2.1 GB` (powers of 1024).
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit + 1 < UNITS.len() {
        v /= 1024.0;
        unit += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // This crate's tests count through it, as ghostd does.
    #[global_allocator]
    static COUNTING: Counting = Counting;

    #[test]
    fn rust_heap_counts_what_is_held_and_given_back() {
        let before = rust_heap().expect("installed for these tests");
        let held = vec![0u64; 4 << 20]; // 32 MB
        let during = rust_heap().unwrap();
        drop(held);
        let after = rust_heap().unwrap();
        // Other tests run beside this one: allow them a few MB either way.
        assert!(during >= before + (28 << 20), "{before} {during}");
        assert!(after + (28 << 20) <= during, "{during} {after}");
    }

    const STATUS: &str = "Name:\tghostd\nVmPeak:\t 6858912 kB\nVmHWM:\t 3801344 kB\nVmRSS:\t 3793328 kB\nRssAnon:\t 3427424 kB\nRssFile:\t  365744 kB\nRssShmem:\t     160 kB\nVmSwap:\t       12 kB\nThreads:\t43\n";

    #[test]
    fn the_status_file_reads_as_bytes() {
        let p = parse_status(STATUS);
        assert_eq!(p.resident, 3_793_328 * 1024);
        assert_eq!(p.anonymous, 3_427_424 * 1024);
        assert_eq!(p.file, 365_744 * 1024);
        assert_eq!(p.swapped, 12 * 1024);
        assert_eq!(p.peak_resident, 3_801_344 * 1024);
        assert_eq!(p.threads, 43);
        assert_eq!(p.open_files, 0, "not in the status file");
    }

    #[test]
    fn a_status_file_missing_lines_reads_as_zeros() {
        assert_eq!(parse_status(""), Process::default());
        assert_eq!(parse_status("VmRSS:\tlots kB\nnonsense").resident, 0);
    }

    #[test]
    fn this_process_reads() {
        let p = process();
        assert!(p.resident > 0 && p.anonymous > 0 && p.threads >= 1 && p.open_files >= 1);
    }

    #[test]
    fn a_load_is_timed_and_its_memory_counted() {
        let (v, load) = measure_load("test", || {
            let v = vec![1u8; 64 << 20];
            std::thread::sleep(std::time::Duration::from_millis(5));
            v
        });
        assert_eq!(load.model, "test");
        assert!(load.ms >= 5, "{load:?}");
        assert!(load.bytes >= 32 << 20, "{load:?}");
        drop(v);
    }

    #[test]
    fn bytes_read_as_a_person_says_them() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(3 * 1024 * 1024 + 400 * 1024), "3.4 MB");
        assert_eq!(human(2_254_857_830), "2.1 GB");
        assert_eq!(human(300 * 1024 * 1024), "300 MB");
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn glibc_reports_its_heap() {
        let held = vec![7u8; 8 << 20];
        let h = heap().unwrap();
        assert!(h.in_use >= 8 << 20, "{h:?}");
        drop(held);
    }
}
