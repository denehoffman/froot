use froot::{ErrorKind, MemoryBudget};

#[test]
fn buffer_growth_admits_old_and_new_storage_before_replacement() {
    let budget = MemoryBudget::new(4096).unwrap();
    let baseline = budget.snapshot().retained_bytes;
    let mut buffer = budget.allocate_buffer(32).unwrap();
    buffer.as_mut_slice()[..4].copy_from_slice(b"ROOT");
    budget.set_limit(baseline + 64).unwrap();
    assert_eq!(
        buffer.resize(48).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(buffer.len(), 32);
    assert_eq!(&buffer.as_slice()[..4], b"ROOT");
    assert_eq!(budget.snapshot().retained_bytes, baseline + 32);
    budget.set_limit(baseline + 80).unwrap();
    buffer.resize(48).unwrap();
    assert_eq!(&buffer.as_slice()[..4], b"ROOT");
    assert_eq!(&buffer.as_slice()[32..], &[0; 16]);
    assert_eq!(budget.snapshot().retained_bytes, baseline + 48);
    assert_eq!(budget.snapshot().peak_bytes, baseline + 80);
    drop(buffer);
    assert_eq!(budget.snapshot().retained_bytes, baseline);
}

#[test]
fn retained_key_catalogs_share_charges_and_outlive_the_file_reader() {
    use froot::{ReadOptions, RootFile, io::MemorySource};
    let bytes = include_bytes!("fixtures/root_keys/directories.root");
    let file = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(32_768).unwrap(),
    )
    .unwrap();
    let budget = file.memory_budget();
    let catalog = file.key_catalog();
    let retained = budget.snapshot().retained_bytes;
    let shared = catalog.clone();
    assert_eq!(budget.snapshot().retained_bytes, retained);
    drop(file);
    assert_eq!(
        catalog.key_latest(b"same").unwrap().unwrap().title(),
        b"root second"
    );
    let after_reader = budget.snapshot().retained_bytes;
    assert!(after_reader < retained);
    drop(catalog);
    assert_eq!(budget.snapshot().retained_bytes, after_reader);
    drop(shared);
    assert!(budget.snapshot().retained_bytes < after_reader);
}

#[test]
fn limit_reduction_preserves_live_storage_and_blocks_new_admission() {
    let budget = MemoryBudget::new(4096).unwrap();
    let baseline = budget.snapshot().retained_bytes;
    let mut buffer = budget.allocate_buffer(64).unwrap();
    buffer.as_mut_slice()[0] = 42;
    let shared = budget.clone();
    shared.set_limit(baseline).unwrap();
    assert_eq!(buffer.as_slice()[0], 42);
    assert_eq!(
        budget.allocate_buffer(1).err().unwrap().kind,
        ErrorKind::ResourceLimit
    );
    assert_eq!(
        buffer.resize(32).unwrap_err().kind,
        ErrorKind::ResourceLimit
    );
    assert!(shared.set_limit(0).is_err());
    assert_eq!(budget.snapshot().limit_bytes, baseline);
    drop(buffer);
    shared.set_limit(baseline + 1).unwrap();
    assert!(budget.allocate_buffer(1).is_ok());
}

#[test]
fn reservations_and_independent_file_owners_keep_distinct_limits() {
    use froot::{BudgetBasis, ReadOptions, RootFile, io::MemorySource};
    let bytes = include_bytes!("fixtures/root_keys/keys.root");
    let first = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(16_384).unwrap(),
    )
    .unwrap();
    let second = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(32_768).unwrap(),
    )
    .unwrap();
    let budget = first.memory_budget();
    let baseline = first.accounting().retained_bytes;
    let reservation = budget.reserve(100).unwrap();
    assert_eq!(reservation.bytes(), 100);
    assert_eq!(first.accounting().retained_bytes, baseline + 100);
    budget.set_limit(2048).unwrap();
    assert_eq!(second.accounting().limit_bytes, 32_768);
    assert_eq!(
        first.budget_basis(),
        BudgetBasis::Explicit {
            initial_limit_bytes: 16_384
        }
    );
    drop(reservation);
    assert_eq!(first.accounting().retained_bytes, baseline);
    assert!(budget.reserve(u64::MAX).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn automatic_open_records_a_real_linux_capacity_basis() {
    use froot::{BudgetBasis, ReadOptions, RootFile, io::MemorySource};
    let bytes = include_bytes!("fixtures/root_keys/keys.root");
    let file =
        RootFile::from_source(MemorySource::new(bytes.as_slice()), ReadOptions::default()).unwrap();
    let BudgetBasis::Automatic(basis) = file.budget_basis() else {
        panic!("automatic basis missing");
    };
    assert!(basis.physical_bytes > 0);
    assert!(basis.usable_capacity_bytes <= basis.physical_bytes);
    assert!(file.accounting().limit_bytes <= 8_000_000_000);
    assert!(file.accounting().peak_bytes <= file.accounting().limit_bytes);
    assert_eq!(file.keys().len(), 4);
}

#[test]
fn retained_child_catalog_survives_reader_drop_and_limit_reduction() {
    use froot::{ReadOptions, RootFile, io::MemorySource};
    let bytes = include_bytes!("fixtures/root_keys/directories.root");
    let file = RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        ReadOptions::with_budget(32_768).unwrap(),
    )
    .unwrap();
    let budget = file.memory_budget();
    let catalog = {
        let root = file.root_directory();
        let key = root.key_latest(b"nested").unwrap().unwrap();
        let child = root.open_directory(&key).unwrap();
        child.key_catalog()
    };
    drop(file);
    budget.set_limit(1).unwrap();
    assert_eq!(
        catalog.key_latest(b"same").unwrap().unwrap().title(),
        b"nested value"
    );
    assert!(budget.allocate_buffer(1).is_err());
    let before = budget.snapshot().retained_bytes;
    drop(catalog);
    assert!(budget.snapshot().retained_bytes < before);
}
#[cfg(any(target_os = "macos", windows))]
#[test]
fn automatic_open_records_host_capacity_without_linux_cgroup_fields() {
    use froot::{BudgetBasis, ReadOptions, RootFile, io::MemorySource};

    let bytes = include_bytes!("fixtures/ttree_i32/events.root");
    let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap();
    let BudgetBasis::Automatic(basis) = file.budget_basis() else {
        panic!("expected platform capacity");
    };
    assert!(basis.physical_bytes > 0);
    assert_eq!(basis.usable_capacity_bytes, basis.physical_bytes);
    assert!(basis.cgroup_kind.is_none());
    assert!(basis.container_ceiling_bytes.is_none());
    assert_eq!(basis.checked_controls, 0);
    assert!(file.accounting().limit_bytes <= 8_000_000_000);
}
