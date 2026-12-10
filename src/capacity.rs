use crate::ErrorKind;
use crate::{Error, MemoryBudget, ReadOptions};

pub(crate) const AUTOMATIC_CEILING: u64 = 8_000_000_000;

pub(crate) fn configuration(reason: &'static str) -> Error {
    let mut error = Error::new(
        ErrorKind::Configuration,
        "automatic memory budget unavailable; provide an explicit byte limit",
        0,
        0,
    );
    error.set_cause(std::io::Error::new(std::io::ErrorKind::InvalidData, reason));
    error
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", windows))]
mod native;

pub(crate) fn resolve(options: ReadOptions) -> Result<MemoryBudget, Error> {
    #[cfg(target_os = "linux")]
    {
        linux::resolve_with(options, &linux::NativeSystem)
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        native::resolve(options)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        options.budget_bytes().map_or_else(
            || {
                Err(configuration(
                    "capacity detection is unavailable on this platform",
                ))
            },
            MemoryBudget::new,
        )
    }
}
