use super::{AUTOMATIC_CEILING, configuration};
use crate::{BudgetBasis, CapacityBasis, Error, MemoryBudget, ReadOptions};

pub(super) fn resolve(options: ReadOptions) -> Result<MemoryBudget, Error> {
    if let Some(bytes) = options.budget_bytes() {
        return MemoryBudget::new(bytes);
    }
    let physical_bytes = physical_memory()?;
    let limit = (physical_bytes / 5 * 4 + physical_bytes % 5 * 4 / 5).min(AUTOMATIC_CEILING);
    let budget = MemoryBudget::new(limit)?;
    budget.set_basis(BudgetBasis::Automatic(CapacityBasis {
        physical_bytes,
        container_ceiling_bytes: None,
        usable_capacity_bytes: physical_bytes,
        cgroup_kind: None,
        checked_controls: 0,
    }));
    Ok(budget)
}

#[cfg(target_os = "macos")]
fn physical_memory() -> Result<u64, Error> {
    use std::ffi::{c_char, c_int, c_void};
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            output: *mut c_void,
            output_size: *mut usize,
            input: *mut c_void,
            input_size: usize,
        ) -> c_int;
    }
    let mut bytes = 0u64;
    let mut size = size_of::<u64>();
    // hw.memsize is a native u64. A null input selects a read-only query.
    let result = unsafe {
        sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut bytes as *mut u64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 || size != size_of::<u64>() || bytes == 0 {
        return Err(configuration("invalid macOS physical memory query"));
    }
    Ok(bytes)
}

#[cfg(windows)]
fn physical_memory() -> Result<u64, Error> {
    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_physical: u64,
        available_physical: u64,
        total_page_file: u64,
        available_page_file: u64,
        total_virtual: u64,
        available_virtual: u64,
        available_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus {
        length: size_of::<MemoryStatus>() as u32,
        ..MemoryStatus::default()
    };
    // The API fills exactly this initialized MEMORYSTATUSEX structure.
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.total_physical == 0 {
        return Err(configuration("invalid Windows physical memory query"));
    }
    Ok(status.total_physical)
}
