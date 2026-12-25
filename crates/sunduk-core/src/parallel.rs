//! Worker threads that keep the output in order and the memory use bounded.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use crate::SundukError;

/// Uncompressed data that may wait in memory between the readers and the writer.
pub const IN_FLIGHT_BUDGET: u64 = 256 * 1024 * 1024;

/// Turns the user setting (0 = automatic) into a thread count.
pub fn worker_count(threads: usize) -> usize {
    if threads == 0 {
        std::thread::available_parallelism().map_or(4, |n| n.get())
    } else {
        threads.min(256)
    }
}

/// Free physical memory in bytes.
pub fn available_memory() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the struct is plain data, and `dwLength` tells the system how large it is.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status) == 0 {
            return 2 * 1024 * 1024 * 1024;
        }
        status.ullAvailPhys
    }
}

/// Limits `threads` so that all workers together stay within half of the free memory.
pub fn threads_for_memory(threads: usize, bytes_per_thread: u64) -> usize {
    let fit = available_memory() / 2 / bytes_per_thread.max(1);
    threads.min(fit.try_into().unwrap_or(usize::MAX)).max(1)
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn wait<'a, T>(condvar: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    condvar.wait(guard).unwrap_or_else(PoisonError::into_inner)
}

struct State<T> {
    next: usize,
    in_flight: u64,
    done: HashMap<usize, Result<T, SundukError>>,
    stop: bool,
}

/// Runs `work` for the jobs `0..count` on worker threads and hands the results to `consume` on the
/// calling thread, in job order.
///
/// A job starts only when its `cost` fits into `budget` next to the results that are not consumed
/// yet, so a slow consumer never makes the results pile up. The first error stops everything.
pub fn ordered_parallel<T: Send>(
    count: usize,
    threads: usize,
    budget: u64,
    cost: impl Fn(usize) -> u64 + Sync,
    work: impl Fn(usize) -> Result<T, SundukError> + Sync,
    mut consume: impl FnMut(usize, T) -> Result<(), SundukError>,
) -> Result<(), SundukError> {
    let threads = threads.min(count);
    if threads <= 1 {
        return (0..count).try_for_each(|i| consume(i, work(i)?));
    }

    let state = Mutex::new(State { next: 0, in_flight: 0, done: HashMap::new(), stop: false });
    let room = Condvar::new();
    let ready = Condvar::new();

    let worker = || {
        loop {
            let index = {
                let mut st = lock(&state);
                loop {
                    if st.stop || st.next >= count {
                        return;
                    }
                    if st.in_flight == 0 || st.in_flight + cost(st.next) <= budget {
                        break;
                    }
                    st = wait(&room, st);
                }
                let index = st.next;
                st.next += 1;
                st.in_flight += cost(index);
                index
            };
            // A lost result would leave the consumer waiting forever.
            let result = catch_unwind(AssertUnwindSafe(|| work(index)))
                .unwrap_or_else(|_| Err(SundukError::Other("a worker thread failed".to_owned())));
            lock(&state).done.insert(index, result);
            ready.notify_one();
        }
    };

    /// Lets the workers finish, also when the consumer returns early or panics.
    struct StopOnDrop<'a, T>(&'a Mutex<State<T>>, &'a Condvar);
    impl<T> Drop for StopOnDrop<'_, T> {
        fn drop(&mut self) {
            lock(self.0).stop = true;
            self.1.notify_all();
        }
    }

    std::thread::scope(|scope| {
        let _stop = StopOnDrop(&state, &room);
        for _ in 0..threads {
            scope.spawn(worker);
        }
        for index in 0..count {
            let result = {
                let mut st = lock(&state);
                loop {
                    if let Some(result) = st.done.remove(&index) {
                        break result;
                    }
                    st = wait(&ready, st);
                }
            };
            consume(index, result?)?;
            lock(&state).in_flight -= cost(index);
            room.notify_all();
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn keeps_order_and_budget() {
        let live = AtomicU64::new(0);
        let peak = AtomicU64::new(0);
        let mut seen = Vec::new();
        ordered_parallel(
            500,
            8,
            40,
            |_| 10,
            |i| {
                let now = live.fetch_add(10, Ordering::SeqCst) + 10;
                peak.fetch_max(now, Ordering::SeqCst);
                Ok(i * 2)
            },
            |i, value| {
                assert_eq!(value, i * 2);
                seen.push(i);
                live.fetch_sub(10, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(seen, (0..500).collect::<Vec<_>>());
        assert!(peak.load(Ordering::SeqCst) <= 40);
    }

    #[test]
    fn errors_and_panics_end_the_run() {
        for fail_by_panic in [false, true] {
            let result = ordered_parallel(
                100,
                4,
                1000,
                |_| 1,
                |i| {
                    if i == 30 {
                        assert!(!fail_by_panic, "expected in this test");
                        return Err(SundukError::Cancelled);
                    }
                    Ok(())
                },
                |_, ()| Ok(()),
            );
            assert!(result.is_err());
        }
        let result =
            ordered_parallel(100, 4, 2, |_| 1, Ok, |_, _| Err(SundukError::Cancelled));
        assert!(matches!(result, Err(SundukError::Cancelled)));
    }
}
