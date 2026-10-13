use crate::{Error, ErrorKind, MemoryBudget, ReadOptions};

pub(crate) const AUTOMATIC_CEILING: u64 = 8_000_000_000;

pub(crate) fn configuration(reason: &'static str) -> Error {
    let mut error = Error::new(
        ErrorKind::Configuration,
        "automatic memory budget unavailable; provide an explicit byte limit",
        0,
        0,
    );
    error.cause = Some(std::io::Error::new(std::io::ErrorKind::InvalidData, reason));
    error
}

#[cfg(target_os = "linux")]
mod linux;

pub(crate) fn resolve(options: ReadOptions) -> Result<MemoryBudget, Error> {
    #[cfg(target_os = "linux")]
    {
        linux::resolve_with(options, &linux::NativeSystem)
    }
    #[cfg(not(target_os = "linux"))]
    {
        if let Some(bytes) = options.budget_bytes() {
            MemoryBudget::new(bytes)
        } else {
            Err(configuration(
                "capacity detection is currently implemented for Linux",
            ))
        }
    }
}
