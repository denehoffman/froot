use super::{AUTOMATIC_CEILING, configuration};
use crate::{BudgetBasis, BudgetBuffer, CapacityBasis, CgroupKind, Error, ErrorKind, MemoryBudget};
use std::{
    ffi::OsStr,
    io,
    os::unix::ffi::OsStrExt,
    path::{Component, Path},
};

pub(super) trait System {
    fn read(&self, path: &Path, budget: &MemoryBudget) -> Result<BudgetBuffer, Error>;
    fn page_size(&self) -> Result<u64, Error>;
}

pub(super) struct NativeSystem;
impl System for NativeSystem {
    fn read(&self, path: &Path, budget: &MemoryBudget) -> Result<BudgetBuffer, Error> {
        use io::Read;
        let _workspace = budget.reserve_at(
            (4096 + std::mem::size_of::<std::fs::File>()) as u64,
            "capacity read workspace",
            0,
        )?;
        let mut file = std::fs::File::open(path).map_err(|cause| probe_io(path, cause))?;
        let mut result = budget.allocate_buffer(0)?;
        let mut chunk = [0; 4096];
        loop {
            let count = match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => count,
                Err(cause) if cause.kind() == io::ErrorKind::Interrupted => continue,
                Err(cause) => return Err(probe_io(path, cause)),
            };
            let start = result.len();
            let size = start
                .checked_add(count)
                .ok_or_else(|| configuration("capacity file size overflow"))?;
            result.resize(size)?;
            result.as_mut_slice()[start..].copy_from_slice(&chunk[..count]);
        }
        Ok(result)
    }
    fn page_size(&self) -> Result<u64, Error> {
        unsafe extern "C" {
            fn getpagesize() -> std::ffi::c_int;
        }
        // SAFETY: libc getpagesize takes no pointers and has no caller preconditions.
        let size = unsafe { getpagesize() };
        u64::try_from(size)
            .ok()
            .filter(|size| size.is_power_of_two())
            .ok_or_else(|| configuration("invalid operating-system page size"))
    }
}

#[derive(Debug)]
struct ProbeIo {
    path: String,
    cause: io::Error,
}
impl std::fmt::Display for ProbeIo {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.path, self.cause)
    }
}
impl std::error::Error for ProbeIo {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}
fn probe_io(path: &Path, cause: io::Error) -> Error {
    // Bound diagnostic text independently of filesystem-controlled path length.
    let mut display = String::new();
    for byte in path.as_os_str().as_bytes().iter().take(256) {
        display.extend(std::ascii::escape_default(*byte).map(char::from));
    }
    let kind = cause.kind();
    let mut error = Error::io(
        "automatic capacity read failed; provide an explicit byte limit",
        0,
        0,
        io::Error::new(
            kind,
            ProbeIo {
                path: display,
                cause,
            },
        ),
    );
    error.kind = ErrorKind::Configuration;
    error
}

pub(super) fn resolve_automatic(system: &impl System) -> Result<MemoryBudget, Error> {
    let budget = MemoryBudget::new(AUTOMATIC_CEILING)?;
    let basis = detect(system, &budget).map_err(|error| {
        let mut converted = configuration("capacity probe failed");
        converted.offset = error.offset;
        converted.requested_bytes = error.requested_bytes;
        let kind = error
            .cause
            .as_ref()
            .map_or(io::ErrorKind::Other, io::Error::kind);
        converted.cause = Some(io::Error::new(kind, error));
        converted
    })?;
    let capacity = basis.usable_capacity_bytes;
    let limit = (capacity / 5 * 4 + capacity % 5 * 4 / 5).min(AUTOMATIC_CEILING);
    if limit == 0 || budget.snapshot().peak_bytes > limit {
        return Err(configuration(
            "sampled capacity cannot fit the accounted opening probe",
        ));
    }
    budget.set_limit(limit)?;
    budget.set_basis(BudgetBasis::Automatic(basis));
    Ok(budget)
}

pub(super) fn resolve_with(
    options: crate::ReadOptions,
    system: &impl System,
) -> Result<MemoryBudget, Error> {
    match options.budget_bytes() {
        Some(bytes) => MemoryBudget::new(bytes),
        None => resolve_automatic(system),
    }
}

fn text(bytes: &BudgetBuffer) -> Result<&str, Error> {
    std::str::from_utf8(bytes.as_slice())
        .map_err(|_| configuration("capacity metadata is not valid UTF-8"))
}

fn unsigned(text: &str) -> Result<u64, Error> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(configuration("invalid unsigned capacity value"));
    }
    text.parse()
        .map_err(|_| configuration("capacity value overflows u64"))
}

struct ProbePath {
    bytes: BudgetBuffer,
    used: usize,
}
impl ProbePath {
    fn path(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.bytes.as_slice()[..self.used]))
    }
}

fn clean_path(path: &Path) -> Result<(), Error> {
    if !path.is_absolute()
        || path.as_os_str().as_bytes().contains(&0)
        || path
            .components()
            .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
    {
        return Err(configuration(
            "capacity path is not an absolute, nontraversing path",
        ));
    }
    Ok(())
}

fn decode_path(input: &str, budget: &MemoryBudget) -> Result<ProbePath, Error> {
    let mut bytes = budget.allocate_buffer(input.len())?;
    let input = input.as_bytes();
    let mut at = 0;
    let mut used = 0;
    while at < input.len() {
        let byte = if input[at] == b'\\' {
            let digits = input
                .get(at + 1..at + 4)
                .ok_or_else(|| configuration("truncated mountinfo escape"))?;
            if !digits.iter().all(|byte| (b'0'..=b'7').contains(byte)) {
                return Err(configuration("invalid mountinfo escape"));
            }
            let value = (u16::from(digits[0] - b'0') * 64)
                + (u16::from(digits[1] - b'0') * 8)
                + u16::from(digits[2] - b'0');
            at += 4;
            u8::try_from(value).map_err(|_| configuration("mountinfo escape exceeds a byte"))?
        } else {
            let byte = input[at];
            at += 1;
            byte
        };
        bytes.as_mut_slice()[used] = byte;
        used += 1;
    }
    let path = ProbePath { bytes, used };
    clean_path(path.path())?;
    Ok(path)
}

fn join_path(parent: &Path, suffix: &Path, budget: &MemoryBudget) -> Result<ProbePath, Error> {
    let left = parent.as_os_str().as_bytes();
    let right = suffix.as_os_str().as_bytes();
    let separator = usize::from(!right.is_empty() && !left.ends_with(b"/"));
    let size = left
        .len()
        .checked_add(separator)
        .and_then(|size| size.checked_add(right.len()))
        .ok_or_else(|| configuration("capacity path length overflow"))?;
    let mut bytes = budget.allocate_buffer(size)?;
    bytes.as_mut_slice()[..left.len()].copy_from_slice(left);
    if separator != 0 {
        bytes.as_mut_slice()[left.len()] = b'/';
    }
    bytes.as_mut_slice()[left.len() + separator..].copy_from_slice(right);
    Ok(ProbePath { bytes, used: size })
}

fn detect(system: &impl System, budget: &MemoryBudget) -> Result<CapacityBasis, Error> {
    let physical = {
        let bytes = system.read(Path::new("/proc/meminfo"), budget)?;
        let mut matches = text(&bytes)?
            .lines()
            .filter_map(|line| line.strip_prefix("MemTotal:"));
        let value = matches
            .next()
            .ok_or_else(|| configuration("MemTotal is missing"))?;
        if matches.next().is_some() {
            return Err(configuration("MemTotal is ambiguous"));
        }
        let mut fields = value.split_whitespace();
        let kib = unsigned(
            fields
                .next()
                .ok_or_else(|| configuration("MemTotal lacks a value"))?,
        )?;
        if fields.next() != Some("kB") || fields.next().is_some() {
            return Err(configuration("MemTotal unit or structure is unsupported"));
        }
        kib.checked_mul(1024)
            .filter(|bytes| *bytes > 0)
            .ok_or_else(|| configuration("MemTotal is zero or overflows u64"))?
    };
    let memberships = system.read(Path::new("/proc/self/cgroup"), budget)?;
    let mounts = system.read(Path::new("/proc/self/mountinfo"), budget)?;
    let mut v2 = None;
    let mut v1 = None;
    for line in text(&memberships)?.lines() {
        let mut fields = line.splitn(3, ':');
        let hierarchy = fields
            .next()
            .ok_or_else(|| configuration("invalid cgroup membership"))?;
        unsigned(hierarchy)?;
        let controllers = fields
            .next()
            .ok_or_else(|| configuration("invalid cgroup controllers"))?;
        let path = fields
            .next()
            .ok_or_else(|| configuration("cgroup membership path is missing"))?;
        if (hierarchy == "0") != controllers.is_empty() {
            return Err(configuration(
                "inconsistent cgroup hierarchy and controller fields",
            ));
        }
        if path.ends_with(" (deleted)") {
            return Err(configuration("cgroup membership was deleted"));
        }
        clean_path(Path::new(path))?;
        if hierarchy == "0" && controllers.is_empty() {
            if v2.replace(path).is_some() {
                return Err(configuration("duplicate unified membership"));
            }
        } else if controllers
            .split(',')
            .any(|controller| controller == "memory")
            && v1.replace(path).is_some()
        {
            return Err(configuration("duplicate memory-controller membership"));
        }
    }
    let route = v1
        .map(|path| (CgroupKind::V1, path))
        .or_else(|| v2.map(|path| (CgroupKind::V2, path)));
    let mut basis = CapacityBasis {
        physical_bytes: physical,
        container_ceiling_bytes: None,
        usable_capacity_bytes: physical,
        cgroup_kind: route.map(|route| route.0),
        checked_controls: 0,
    };
    let Some((kind, member)) = route else {
        return Ok(basis);
    };
    let mut matched = false;
    for line in text(&mounts)?.lines() {
        let (before, after) = line
            .split_once(" - ")
            .ok_or_else(|| configuration("invalid mountinfo record"))?;
        let mut tail = after.split_whitespace();
        let filesystem = tail
            .next()
            .ok_or_else(|| configuration("missing mount filesystem"))?;
        tail.next()
            .ok_or_else(|| configuration("missing mount source"))?;
        let controls = tail
            .next()
            .ok_or_else(|| configuration("missing mount controls"))?;
        let eligible = match kind {
            CgroupKind::V2 => filesystem == "cgroup2",
            CgroupKind::V1 => {
                filesystem == "cgroup" && controls.split(',').any(|value| value == "memory")
            }
        };
        if !eligible {
            continue;
        }
        let mut fields = before.split_whitespace();
        for _ in 0..3 {
            fields
                .next()
                .ok_or_else(|| configuration("truncated mountinfo fields"))?;
        }
        let root = decode_path(
            fields
                .next()
                .ok_or_else(|| configuration("missing cgroup mount root"))?,
            budget,
        )?;
        let mount = decode_path(
            fields
                .next()
                .ok_or_else(|| configuration("missing cgroup mountpoint"))?,
            budget,
        )?;
        fields
            .next()
            .ok_or_else(|| configuration("missing cgroup mount options"))?;
        let Ok(relative) = Path::new(member).strip_prefix(root.path()) else {
            continue;
        };
        matched = true;
        let current = join_path(mount.path(), relative, budget)?;
        match kind {
            CgroupKind::V2 => scan_v2(
                system,
                budget,
                current.path(),
                mount.path(),
                root.path(),
                &mut basis,
            )?,
            CgroupKind::V1 => scan_v1(system, budget, current.path(), mount.path(), &mut basis)?,
        }
    }
    if !matched {
        return Err(configuration(
            "memory-controller membership does not map to a visible mount",
        ));
    }
    basis.usable_capacity_bytes = basis
        .container_ceiling_bytes
        .map_or(physical, |limit| physical.min(limit));
    Ok(basis)
}

fn scan_v2(
    system: &impl System,
    budget: &MemoryBudget,
    mut current: &Path,
    mount: &Path,
    root: &Path,
    basis: &mut CapacityBasis,
) -> Result<(), Error> {
    loop {
        basis.checked_controls = basis
            .checked_controls
            .checked_add(1)
            .ok_or_else(|| configuration("cgroup counter overflow"))?;
        let control = join_path(current, Path::new("memory.max"), budget)?;
        match system.read(control.path(), budget) {
            Ok(bytes) => {
                let value = text(&bytes)?.trim();
                if value != "max" {
                    let value = unsigned(value)?;
                    basis.container_ceiling_bytes = Some(
                        basis
                            .container_ceiling_bytes
                            .map_or(value, |old| old.min(value)),
                    );
                }
            }
            Err(error)
                if error
                    .cause
                    .as_ref()
                    .is_some_and(|cause| cause.kind() == io::ErrorKind::NotFound)
                    && current == mount
                    && root == Path::new("/") => {}
            Err(error)
                if error
                    .cause
                    .as_ref()
                    .is_some_and(|cause| cause.kind() == io::ErrorKind::NotFound)
                    && current != mount =>
            {
                let parent = current
                    .parent()
                    .ok_or_else(|| configuration("missing cgroup parent"))?;
                let control = join_path(parent, Path::new("cgroup.subtree_control"), budget)?;
                let state = system.read(control.path(), budget)?;
                if text(&state)?
                    .split_whitespace()
                    .any(|controller| controller == "memory")
                {
                    return Err(error);
                }
            }
            Err(error) => return Err(error),
        }
        if current == mount {
            break;
        }
        current = current
            .parent()
            .filter(|parent| parent.starts_with(mount))
            .ok_or_else(|| configuration("cgroup ancestor escaped its mount"))?;
    }
    Ok(())
}

fn scan_v1(
    system: &impl System,
    budget: &MemoryBudget,
    mut current: &Path,
    mount: &Path,
    basis: &mut CapacityBasis,
) -> Result<(), Error> {
    let page = system.page_size()?;
    if !page.is_power_of_two() {
        return Err(configuration("invalid v1 page-counter page size"));
    }
    let unlimited = (isize::MAX as u64 / page) * page;
    let mut leaf = true;
    let mut applicable = true;
    loop {
        basis.checked_controls = basis
            .checked_controls
            .checked_add(1)
            .ok_or_else(|| configuration("cgroup counter overflow"))?;
        if !leaf {
            let control = join_path(current, Path::new("memory.use_hierarchy"), budget)?;
            let bytes = system.read(control.path(), budget)?;
            match text(&bytes)?.trim() {
                "1" => {}
                "0" => applicable = false,
                _ => return Err(configuration("invalid v1 memory hierarchy flag")),
            }
        }
        if applicable {
            let control = join_path(current, Path::new("memory.limit_in_bytes"), budget)?;
            let bytes = system.read(control.path(), budget)?;
            let value = unsigned(text(&bytes)?.trim())?;
            if value > unlimited {
                return Err(configuration("v1 capacity exceeds the page-counter limit"));
            }
            if value != unlimited {
                basis.container_ceiling_bytes = Some(
                    basis
                        .container_ceiling_bytes
                        .map_or(value, |old| old.min(value)),
                );
            }
        }
        if current == mount {
            break;
        }
        current = current
            .parent()
            .filter(|parent| parent.starts_with(mount))
            .ok_or_else(|| configuration("v1 ancestor escaped its mount"))?;
        leaf = false;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, collections::HashMap};

    struct FixtureSystem {
        files: HashMap<&'static str, &'static str>,
        reads: Cell<usize>,
    }
    impl System for FixtureSystem {
        fn read(&self, path: &Path, budget: &MemoryBudget) -> Result<BudgetBuffer, Error> {
            self.reads.set(self.reads.get() + 1);
            let value = self.files.get(path.to_str().unwrap()).ok_or_else(|| {
                let mut error = Error::io(
                    "capacity fixture source",
                    0,
                    0,
                    io::ErrorKind::NotFound.into(),
                );
                error.kind = ErrorKind::Configuration;
                error
            })?;
            let mut bytes = budget.allocate_buffer(value.len())?;
            bytes.as_mut_slice().copy_from_slice(value.as_bytes());
            Ok(bytes)
        }
        fn page_size(&self) -> Result<u64, Error> {
            Ok(4096)
        }
    }
    fn fixture() -> FixtureSystem {
        FixtureSystem {
            files: HashMap::from([
                (
                    "/proc/meminfo",
                    "MemTotal: 4000000 kB\nMemAvailable: 1 kB\n",
                ),
                ("/proc/self/cgroup", "0::/team/job\n"),
                (
                    "/proc/self/mountinfo",
                    "1 0 0:1 / /cg rw - cgroup2 cgroup rw\n",
                ),
                ("/cg/team/job/memory.max", "max\n"),
                ("/cg/team/memory.max", "1000000\n"),
            ]),
            reads: Cell::new(0),
        }
    }
    #[test]
    fn automatic_limit_uses_applicable_ancestor_and_records_its_basis() {
        let system = fixture();
        let budget = resolve_automatic(&system).unwrap();
        assert_eq!(budget.snapshot().limit_bytes, 800_000);
        assert_eq!(
            budget.basis(),
            BudgetBasis::Automatic(CapacityBasis {
                physical_bytes: 4_096_000_000,
                container_ceiling_bytes: Some(1_000_000),
                usable_capacity_bytes: 1_000_000,
                cgroup_kind: Some(CgroupKind::V2),
                checked_controls: 3
            })
        );
    }
    #[test]
    fn v1_memory_mount_and_unlimited_page_counter_are_interpreted() {
        let mut system = fixture();
        system.files.insert(
            "/proc/self/cgroup",
            "2:cpu:/ignored\n3:memory:/tenant/job\n0::/ignored-unified\n",
        );
        system.files.insert("/proc/self/mountinfo", "1 0 0:1 / /cpu rw - cgroup cgroup rw,cpu\n2 0 0:2 /tenant /mem rw - cgroup cgroup rw,memory\n");
        system
            .files
            .insert("/mem/job/memory.limit_in_bytes", "9223372036854771712\n");
        system
            .files
            .insert("/mem/memory.limit_in_bytes", "2000000\n");
        system.files.insert("/mem/memory.use_hierarchy", "1\n");
        let budget = resolve_automatic(&system).unwrap();
        assert_eq!(budget.snapshot().limit_bytes, 1_600_000);
        let BudgetBasis::Automatic(basis) = budget.basis() else {
            panic!("automatic basis missing");
        };
        assert_eq!(basis.cgroup_kind, Some(CgroupKind::V1));
        assert_eq!(basis.container_ceiling_bytes, Some(2_000_000));
    }

    #[test]
    fn an_inactive_v2_leaf_does_not_invent_a_missing_memory_limit() {
        let mut system = fixture();
        system.files.remove("/cg/team/job/memory.max");
        system
            .files
            .insert("/cg/team/cgroup.subtree_control", "cpu pids\n");
        assert_eq!(
            resolve_automatic(&system).unwrap().snapshot().limit_bytes,
            800_000
        );
    }

    #[test]
    fn explicit_limits_bypass_every_detection_read_and_the_automatic_cap() {
        let system = FixtureSystem {
            files: HashMap::new(),
            reads: Cell::new(0),
        };
        let options = crate::ReadOptions::with_budget(9_000_000_000).unwrap();
        let budget = resolve_with(options, &system).unwrap();
        assert_eq!(budget.snapshot().limit_bytes, 9_000_000_000);
        assert_eq!(
            budget.basis(),
            BudgetBasis::Explicit {
                initial_limit_bytes: 9_000_000_000
            }
        );
        assert_eq!(system.reads.get(), 0);
    }

    #[test]
    fn defaults_are_capped_rounded_and_overflow_safe() {
        let mut system = fixture();
        system.files.insert("/cg/team/memory.max", "1000003\n");
        assert_eq!(
            resolve_automatic(&system).unwrap().snapshot().limit_bytes,
            800_002
        );
        system
            .files
            .insert("/proc/meminfo", "MemTotal: 18014398509481983 kB\n");
        system.files.insert("/cg/team/memory.max", "max\n");
        assert_eq!(
            resolve_automatic(&system).unwrap().snapshot().limit_bytes,
            8_000_000_000
        );
        system
            .files
            .insert("/proc/meminfo", "MemTotal: 18446744073709551615 kB\n");
        assert_eq!(
            resolve_automatic(&system).err().unwrap().kind,
            ErrorKind::Configuration
        );
    }

    #[test]
    fn unreliable_sources_require_explicit_limits_without_unlimited_fallback() {
        for (path, value) in [
            ("/proc/meminfo", "MemAvailable: 999999 kB\n"),
            ("/proc/meminfo", "MemTotal: 1 MB\n"),
            ("/proc/meminfo", "MemTotal: 0 kB\n"),
            ("/proc/meminfo", "MemTotal: 4000000 kB\nMemTotal: 2 kB\n"),
            ("/proc/self/cgroup", "0::/team/job (deleted)\n"),
            ("/proc/self/cgroup", "0::/../../outside\n"),
            ("/proc/self/cgroup", "0::/team/job\n0::/other\n"),
            ("/proc/self/mountinfo", "1 0 0:1 / /cg rw - ext4 disk rw\n"),
            ("/cg/team/memory.max", "garbage\n"),
            ("/cg/team/memory.max", "0\n"),
        ] {
            let mut system = fixture();
            system.files.insert(path, value);
            let error = resolve_automatic(&system).err().unwrap();
            assert_eq!(error.kind, ErrorKind::Configuration, "{path}");
            assert!(error.to_string().contains("explicit byte limit"));
        }
        let mut system = fixture();
        system.files.remove("/cg/team/job/memory.max");
        system
            .files
            .insert("/cg/team/cgroup.subtree_control", "memory cpu\n");
        assert_eq!(
            resolve_automatic(&system).err().unwrap().kind,
            ErrorKind::Configuration
        );
    }

    #[test]
    fn mount_roots_escapes_and_all_visible_routes_preserve_ancestor_caps() {
        let mut system = fixture();
        system.files.insert("/proc/self/cgroup", "0::/tenant/job\n");
        system.files.insert("/proc/self/mountinfo", "1 0 0:1 /tenant /cg\\040space rw shared:1 - cgroup2 cgroup rw\n2 0 0:1 / /other rw - cgroup2 cgroup rw\n");
        system.files.insert("/cg space/job/memory.max", "max\n");
        system.files.insert("/cg space/memory.max", "2000000\n");
        system.files.insert("/other/tenant/job/memory.max", "max\n");
        system.files.insert("/other/tenant/memory.max", "2000000\n");
        system.files.insert("/other/memory.max", "1000000\n");
        assert_eq!(
            resolve_automatic(&system).unwrap().snapshot().limit_bytes,
            800_000
        );
    }

    #[test]
    fn nonroot_mount_missing_controls_and_unreadable_controls_are_errors() {
        let mut system = fixture();
        system.files.insert("/proc/self/cgroup", "0::/team\n");
        system.files.insert(
            "/proc/self/mountinfo",
            "1 0 0:1 /team /cg rw - cgroup2 cgroup rw\n",
        );
        assert_eq!(
            resolve_automatic(&system).err().unwrap().kind,
            ErrorKind::Configuration
        );
        struct Denied;
        impl System for Denied {
            fn read(&self, _path: &Path, _budget: &MemoryBudget) -> Result<BudgetBuffer, Error> {
                Err(probe_io(
                    Path::new("/proc/meminfo"),
                    io::ErrorKind::PermissionDenied.into(),
                ))
            }
            fn page_size(&self) -> Result<u64, Error> {
                Ok(4096)
            }
        }
        let error = resolve_automatic(&Denied).err().unwrap();
        assert_eq!(error.kind, ErrorKind::Configuration);
        assert_eq!(
            error.cause.as_ref().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(error.to_string().contains("/proc/meminfo"));
    }

    #[test]
    fn inactive_v1_hierarchy_does_not_cap_descendants_with_parent_usage() {
        let mut system = fixture();
        system
            .files
            .insert("/proc/self/cgroup", "3:memory:/tenant/job\n");
        system.files.insert(
            "/proc/self/mountinfo",
            "1 0 0:1 /tenant /mem rw - cgroup cgroup rw,memory\n",
        );
        system
            .files
            .insert("/mem/job/memory.limit_in_bytes", "2000000\n");
        system.files.insert("/mem/memory.use_hierarchy", "0\n");
        system
            .files
            .insert("/mem/memory.limit_in_bytes", "1000000\n");
        assert_eq!(
            resolve_automatic(&system).unwrap().snapshot().limit_bytes,
            1_600_000
        );
    }

    #[test]
    fn disabled_memory_controller_uses_physical_capacity_without_guesses() {
        let mut system = fixture();
        system
            .files
            .insert("/proc/self/cgroup", "2:cpu:/team/job\n");
        let budget = resolve_automatic(&system).unwrap();
        assert_eq!(budget.snapshot().limit_bytes, 3_276_800_000);
        let BudgetBasis::Automatic(basis) = budget.basis() else {
            panic!("missing basis");
        };
        assert_eq!(basis.cgroup_kind, None);
        assert_eq!(basis.container_ceiling_bytes, None);
        assert_eq!(basis.checked_controls, 0);
    }
}
