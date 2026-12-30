//! Synchronization helpers.
use std::sync::{Mutex, MutexGuard};

/// Locks `mutex`, recovering the guard if the mutex was poisoned.
///
/// Poisoning only means some other thread panicked while holding the lock;
/// the protected state (scheduler timestamps, dialog handles, log buffers) is
/// still usable, so production code keeps going instead of panicking again on
/// every access. Unit tests may keep `lock().unwrap()` to surface panics.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lock_recovers_after_poison() {
        let m = Arc::new(Mutex::new(5u32));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let mut g = m2.lock().unwrap();
            *g = 7;
            panic!("simulated panic while holding the lock");
        })
        .join();
        assert!(m.is_poisoned());
        assert_eq!(*lock(&m), 7);
        assert_eq!(*lock(&m), 7);
    }
}
