//! The time, behind a trait so that tests decide what it is.

use folio_cli::live::now_epoch_ms;

/// A moment as the user's clock shows it. Compares in time order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `HH:MM`.
    pub time: String,
}

pub trait Clock: Send + Sync {
    /// Unix milliseconds.
    fn now_ms(&self) -> u64;
    /// `at_ms` in the user's time zone.
    fn local(&self, at_ms: u64) -> LocalTime;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        now_epoch_ms()
    }

    fn local(&self, at_ms: u64) -> LocalTime {
        let (year, month, day, hour, minute) = local_parts(at_ms).unwrap_or((1970, 1, 1, 0, 0));
        LocalTime {
            date: format!("{year:04}-{month:02}-{day:02}"),
            time: format!("{hour:02}:{minute:02}"),
        }
    }
}

type Parts = (i64, u32, u32, u32, u32);

#[cfg(unix)]
fn local_parts(at_ms: u64) -> Option<Parts> {
    let seconds = libc::time_t::try_from(at_ms / 1000).ok()?;
    let mut parts = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid for the call, and `parts` is only read
    // when the call says it was filled.
    let parts = unsafe {
        if libc::localtime_r(&seconds, parts.as_mut_ptr()).is_null() {
            return None;
        }
        parts.assume_init()
    };
    Some((
        i64::from(parts.tm_year) + 1900,
        parts.tm_mon as u32 + 1,
        parts.tm_mday as u32,
        parts.tm_hour as u32,
        parts.tm_min as u32,
    ))
}

#[cfg(windows)]
fn local_parts(at_ms: u64) -> Option<Parts> {
    use std::ffi::c_void;

    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToSystemTime(file: *const FileTime, system: *mut SystemTime) -> i32;
        fn SystemTimeToTzSpecificLocalTime(
            zone: *const c_void,
            universal: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
    }

    // 100 ns steps since 1601.
    let ticks = at_ms.checked_add(11_644_473_600_000)?.checked_mul(10_000)?;
    let file = FileTime { low: ticks as u32, high: (ticks >> 32) as u32 };
    let (mut universal, mut local) = (SystemTime::default(), SystemTime::default());
    // SAFETY: every pointer is to a live value of the layout Windows expects; a
    // null zone means the current one.
    let ok = unsafe {
        FileTimeToSystemTime(&file, &mut universal) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &universal, &mut local) != 0
    };
    ok.then(|| {
        (
            i64::from(local.year),
            u32::from(local.month),
            u32::from(local.day),
            u32::from(local.hour),
            u32::from(local.minute),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_is_within_a_day_of_utc_and_in_order() {
        // 2026-12-22 12:00 UTC: no time zone is more than 14 hours away.
        let noon = 1_797_940_800_000;
        let local = SystemClock.local(noon);
        assert!(["2026-12-22", "2026-12-23"].contains(&local.date.as_str()), "{local:?}");
        assert!(SystemClock.local(noon + 60_000) > local);
        assert_eq!(local.time.len(), 5);
    }
}
