use froot::{
    TH1C, TH1D, TH1F, TH1I, TH1L, TH1S, TH2C, TH2D, TH2F, TH2I, TH2L, TH2S, TH3C, TH3D, TH3F, TH3I,
    TH3L, TH3S, io::MemorySource,
};

const HISTOGRAMS: &[u8] = include_bytes!("fixtures/histogram/histograms.root");

#[test]
fn reads_root_histogram_edges_flow_bins_errors_and_payload_names() {
    let file = froot::RootFile::from_source(
        MemorySource::new(HISTOGRAMS),
        froot::ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let plots = file.directory("plots").unwrap();
    let histogram = plots.object::<TH1D>("pt").unwrap();
    assert_eq!(histogram.name(), b"intrinsic");
    assert_eq!(histogram.title(), b"weighted spectrum");
    assert_eq!(histogram.x_title(), b"energy");
    assert_eq!(histogram.edges(), &[-1.0, 1.0, 3.5, 10.0]);
    assert_eq!(histogram.with_flow_bins(), &[1.5, 2.25, 3.0, 5.0, 7.0]);
    assert_eq!(histogram.sumw2().unwrap(), &[2.25, 5.0625, 9.0, 25.0, 49.0]);
    assert_eq!(histogram.entries(), 5.0);
    let regular = plots.object::<TH1D>("regular").unwrap();
    assert!(regular.has_uniform_bins());
    assert_eq!(regular.edges(), &[-2.0, -1.0, 0.0, 1.0, 2.0]);
    assert!(regular.sumw2().is_none());
    let attached = plots.object::<TH1D>("with_function").unwrap();
    assert!(matches!(attached.functions().entries().next(),
        Some((Some(froot::CollectionValue::TNamed { name, title, .. }), b""))
        if name.as_bytes()==b"attached" && title.as_bytes()==b"unsupported list"));
}

fn check_spectra<S: froot::io::ByteSource>(plots: &froot::Directory<'_, S>, has_long: bool) {
    macro_rules! check {
        ($h1:ident, $h2:ident, $h3:ident, $ty:ty, $overflow:expr) => {{
            let line = plots.object::<$h1>(stringify!($h1)).unwrap();
            assert_eq!(line.shape(), [3]);
            assert_eq!(line.edges(), &[-1., 0., 1., 2.]);
            assert_eq!(
                line.with_flow_bins(),
                &[-3 as $ty, 0 as $ty, 4 as $ty, 0 as $ty, $overflow]
            );
            assert_eq!(line.sumw2().unwrap(), &[9., 0., 16., 0., 36.]);

            let plane = plots.object::<$h2>(stringify!($h2)).unwrap();
            assert_eq!(plane.shape(), [2, 3]);
            assert!(plane.has_uniform_bins());
            assert_eq!(plane.x_edges(), &[-1., 1., 3.]);
            assert_eq!(plane.y_edges(), &[0., 2., 4., 6.]);
            assert_eq!(plane.bin_with_flow([0, 1]), Some(-3 as $ty));
            assert_eq!(plane.bin([1, 1]), Some(4 as $ty));
            assert_eq!(plane.bin([0, 2]), Some(6 as $ty));
            assert_eq!(
                plane.bins().collect::<Vec<_>>(),
                [0, 0, 0, 4, 6, 0].map(|n| n as $ty)
            );
            assert_eq!(plane.with_flow_bins().len(), 20);
            assert_eq!(plane.sumw2().unwrap()[4], 9.);
            assert_eq!(plane.entries(), 3.);

            let cube = plots.object::<$h3>(stringify!($h3)).unwrap();
            assert_eq!(cube.shape(), [2, 3, 2]);
            assert!(!cube.has_uniform_bins());
            assert_eq!(cube.x_edges(), &[-1., 0., 3.]);
            assert_eq!(cube.y_edges(), &[0., 1., 4., 6.]);
            assert_eq!(cube.z_edges(), &[-5., 2., 3.]);
            assert_eq!(cube.z_title(), b"z");
            assert_eq!(cube.bin_with_flow([2, 4, 0]), Some(-3 as $ty));
            assert_eq!(cube.bin([1, 1, 1]), Some(4 as $ty));
            assert_eq!(cube.bin([0, 2, 0]), Some(6 as $ty));
            assert_eq!(
                cube.bins().collect::<Vec<_>>(),
                [0, 0, 0, 0, 6, 0, 0, 0, 0, 4, 0, 0].map(|n| n as $ty)
            );
            assert_eq!(cube.with_flow_bins().len(), 80);
            assert_eq!(cube.sumw2().unwrap()[18], 9.);
            assert_eq!(cube.entries(), 3.);
        }};
    }
    check!(TH1C, TH2C, TH3C, i8, 6);
    check!(TH1S, TH2S, TH3S, i16, 6);
    if plots.key_latest(b"TH1I").unwrap().is_some() {
        check!(TH1I, TH2I, TH3I, i32, 6);
    }
    if has_long {
        check!(TH1L, TH2L, TH3L, i64, (1_i64 << 53) + 1);
    } else {
        for name in [b"TH1L", b"TH2L", b"TH3L"] {
            assert!(plots.key_latest(name).unwrap().is_none());
        }
    }
    check!(TH1F, TH2F, TH3F, f32, 6.);
    check!(TH1D, TH2D, TH3D, f64, 6.);
}

#[cfg(any(unix, windows))]
fn copy_spectra<S: froot::io::ByteSource>(
    input: &froot::Directory<'_, S>,
    plots: &mut froot::WritableDirectory<'_>,
    has_long: bool,
) {
    macro_rules! copy {
        ($($class:ident),+) => {$(
            let name = stringify!($class);
            plots.write_object(name, &input.object::<$class>(name).unwrap()).unwrap();
        )+};
    }
    copy!(
        TH1C, TH1S, TH1F, TH1D, TH2C, TH2S, TH2F, TH2D, TH3C, TH3S, TH3F, TH3D
    );
    if input.key_latest(b"TH1I").unwrap().is_some() {
        copy!(TH1I, TH2I, TH3I);
    }
    if has_long {
        copy!(TH1L, TH2L, TH3L);
    }
}

#[cfg(any(unix, windows))]
fn roundtrip_spectra<S: froot::io::ByteSource>(
    input: &froot::Directory<'_, S>,
    filename: &str,
    has_long: bool,
) {
    let path = std::env::temp_dir().join(format!("froot-{}-{filename}", std::process::id()));
    let mut output = froot::create(&path).unwrap();
    copy_spectra(
        input,
        &mut output.create_directory("plots").unwrap(),
        has_long,
    );
    output.finish().unwrap();

    let file = froot::open(&path).unwrap();
    let plots = file.directory("plots").unwrap();
    check_spectra(&plots, has_long);

    // Current ROOT repairs kNotDeleted during reads. Check the actual bytes
    // required by ROOT 5.34 through 6.24.04 when cleaning up collections.
    let bytes = std::fs::read(&path).unwrap();
    let offset = |tag: &[u8]| bytes.windows(tag.len()).position(|w| w == tag);
    assert!(offset(b"ROOT::TIOFeatures").is_none());
    let key = plots.key_latest(b"TH1F").unwrap().unwrap();
    let start = key.offset() as usize + key.key_bytes() as usize;
    // Skip the counted frames, then TObject's version and unique ID.
    let check_live = |start: usize, frames: usize| {
        let base = start + 6 * frames;
        assert_eq!(&bytes[base..base + 2], &1_u16.to_be_bytes());
        assert_ne!(bytes[base + 6] & 2, 0);
    };
    check_live(start, 3); // TH1F, TH1, TNamed
    for (tag, frames) in [
        (b"TStreamerInfo\0".as_slice(), 2),
        (b"TObjArray\0", 1),
        (b"TStreamerBase\0", 3),
    ] {
        check_live(offset(tag).unwrap() + tag.len(), frames);
    }
    drop(file);
    if let Some(dir) = std::env::var_os("FROOT_SKIM_OUTPUT") {
        std::fs::copy(&path, std::path::Path::new(&dir).join(filename)).unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

macro_rules! historical_spectra {
    ($name:ident, $path:literal, $version:literal, $long:literal) => {
        #[test]
        fn $name() {
            let bytes = include_bytes!(concat!("fixtures/histogram/", $path));
            let file = froot::RootFile::from_source(
                MemorySource::new(bytes.as_slice()),
                froot::ReadOptions::default(),
            )
            .unwrap();
            assert_eq!(file.version(), $version);
            let plots = file.directory("plots").unwrap();
            assert_eq!(
                plots.key_latest(b"TH1I").unwrap().is_some(),
                $version != 30505
            );
            check_spectra(&plots, $long);
            if $version <= 52200 {
                let line = plots.object::<TH1D>("TH1D").unwrap();
                assert_eq!(line.x_label(0), Some(b"low".as_slice()));
                assert_eq!(line.x_label(1), None);
                assert_eq!(line.x_label(2), Some(b"high".as_slice()));
            }
            #[cfg(any(unix, windows))]
            roundtrip_spectra(&plots, $path, $long);
        }
    };
}

// These ROOT releases compress StreamerInfo even for an uncompressed TFile.
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_30505, "spectra305.root", 30505, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_40402, "spectra404.root", 40402, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_40402_cs, "spectra404-cs.root", 40402, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_51000, "spectra510.root", 51000, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_52200, "spectra522.root", 52200, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_53438, "spectra534.root", 53438, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_60806, "spectra608.root", 60806, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_61206, "spectra612.root", 61206, false);
historical_spectra!(reads_root_61600, "spectra616.root", 61600, false);
historical_spectra!(reads_root_62404, "spectra624.root", 62404, false);
#[cfg(feature = "zlib")]
historical_spectra!(reads_root_62404_zlib, "spectra624-zlib.root", 62404, false);
historical_spectra!(reads_root_63220, "spectra632.root", 63220, true);

#[test]
fn reads_native_root_histograms_and_checks_class_identity() {
    let file =
        froot::RootFile::from_source(MemorySource::new(HISTOGRAMS), froot::ReadOptions::default())
            .unwrap();
    let plots = file.directory("plots").unwrap();
    check_spectra(&plots, true);
    assert_eq!(
        plots.object::<TH1D>("TH1F").err().unwrap().kind,
        froot::ErrorKind::Unsupported
    );
    assert_eq!(
        plots.object::<TH2D>("TH3D").err().unwrap().kind,
        froot::ErrorKind::Unsupported
    );
}

#[cfg(feature = "zlib")]
#[test]
fn identical_legacy_concrete_checksums_do_not_make_bases_interchangeable() {
    let source = include_bytes!("fixtures/histogram/spectra305.root");
    let open = |data| {
        froot::RootFile::from_source(MemorySource::new(data), froot::ReadOptions::default())
            .unwrap()
    };
    let file = open(source.to_vec());
    let plots = file.directory("plots").unwrap();
    let key = plots.key_latest(b"TH3D").unwrap().unwrap();
    let start = key.offset() as usize + key.key_bytes() as usize;
    // ROOT 3.05 and 4.04 share TH3D v3. Only the latter stores TH3 v4.
    let mut bytes = source.to_vec();
    assert_eq!(&bytes[start + 10..start + 12], &3_u16.to_be_bytes());
    bytes[start + 11] = 4;
    let corrupt = open(bytes);
    let plots = corrupt.directory("plots").unwrap();
    assert_eq!(
        plots.object::<TH3D>("TH3D").err().unwrap().kind,
        froot::ErrorKind::Unsupported
    );
    assert!(plots.object::<TH1D>("TH1D").is_ok());
}

#[cfg(not(feature = "zlib"))]
#[test]
fn legacy_compression_needs_the_zlib_feature() {
    let bytes = include_bytes!("fixtures/histogram/spectra404-cs.root");
    let file = froot::RootFile::from_source(
        MemorySource::new(bytes.as_slice()),
        froot::ReadOptions::default(),
    )
    .unwrap();
    let plots = file.directory("plots").unwrap();
    assert!(plots.key_latest(b"TH1D").unwrap().is_some());
    assert_eq!(
        plots.object::<TH1D>("TH1D").err().unwrap().kind,
        froot::ErrorKind::Unsupported
    );
}

#[test]
fn rejects_historical_histograms_with_mismatched_bases() {
    let old = include_bytes!("fixtures/histogram/spectra616.root");
    let input = froot::RootFile::from_source(
        MemorySource::new(old.as_slice()),
        froot::ReadOptions::default(),
    )
    .unwrap();
    let plots = input.directory("plots").unwrap();
    let key = plots.key_latest(b"TH2F").unwrap().unwrap();
    let start = key.offset() as usize + key.key_bytes() as usize;
    let end = start + key.object_bytes() as usize;
    let reject = |at: usize, expected: &[u8], replacement: &[u8]| {
        let mut bytes = old.to_vec();
        let target = &mut bytes[at..at + expected.len()];
        assert_eq!(target, expected);
        target.copy_from_slice(replacement);
        let file =
            froot::RootFile::from_source(MemorySource::new(bytes), froot::ReadOptions::default())
                .unwrap();
        let plots = file.directory("plots").unwrap();
        assert_eq!(
            plots.object::<TH2F>("TH2F").err().unwrap().kind,
            froot::ErrorKind::Unsupported
        );
        assert!(plots.object::<TH1D>("TH1D").is_ok());
    };
    // Both 6.12 and 6.16 use TH2F v3 and TH2 v4. Substituting the earlier
    // TH2F checksum alone must not qualify a chain built on TH1 v8.
    let checksum = 0x689cc295_u32.to_be_bytes();
    let dictionary = old.windows(4).position(|w| w == checksum).unwrap();
    reject(dictionary, &checksum, &0xb2b2981a_u32.to_be_bytes());
    reject(start + 11, &[4], &[5]); // TH2
    reject(start + 17, &[8], &[7]); // TH1
    let marker = old[start..end]
        .windows(6)
        .position(|w| w == [0x40, 0, 0, 10, 0, 2])
        .unwrap();
    reject(start + marker + 5, &[2], &[3]); // TAttMarker
}

#[test]
#[cfg(any(unix, windows))]
fn adding_a_tree_after_a_histogram_includes_both_dictionaries()
-> Result<(), Box<dyn std::error::Error>> {
    let source = froot::open("tests/fixtures/ttree_i32/events.root")?;
    let tree = source.tree("events")?;
    let path = std::env::temp_dir().join(format!("froot-hist-tree-{}.root", std::process::id()));
    let mut output = froot::create(&path)?;
    output.write_object("counts", &TH1I::from_bins([0., 1.], [42])?)?;
    output
        .create_tree("events", tree.schema())?
        .append(&tree.rows()?.next().unwrap()?)?;
    output.finish()?;
    let file = froot::open(&path)?;
    assert_eq!(file.tree("events")?.entries(), 1);
    assert_eq!(file.object::<TH1I>("counts")?.bins(), &[42]);
    drop(file);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
fn rejects_inconsistent_histogram_dictionary_frames_and_axis_extents() {
    let input =
        froot::RootFile::from_source(MemorySource::new(HISTOGRAMS), froot::ReadOptions::default())
            .unwrap();
    let plots = input.directory("plots").unwrap();
    let key = plots.key_latest(b"TH2F").unwrap().unwrap();
    let start = key.offset() as usize + key.key_bytes() as usize;
    let end = start + key.object_bytes() as usize;
    let reject = |at: usize, kind| {
        let mut bytes = HISTOGRAMS.to_vec();
        bytes[at] ^= 1;
        let file =
            froot::RootFile::from_source(MemorySource::new(bytes), froot::ReadOptions::default())
                .unwrap();
        let plots = file.directory("plots").unwrap();
        assert_eq!(plots.object::<TH2F>("TH2F").err().unwrap().kind, kind);
        assert!(plots.object::<TH1D>("pt").is_ok());
    };
    let checksum = 0x689cc295_u32.to_be_bytes();
    let dictionary = HISTOGRAMS.windows(4).position(|w| w == checksum).unwrap();
    reject(dictionary, froot::ErrorKind::Unsupported);
    reject(start + 5, froot::ErrorKind::Unsupported); // outer class version
    reject(start + 11, froot::ErrorKind::Unsupported); // TH2 version
    let y = [
        3_u32.to_be_bytes().as_slice(),
        &0_f64.to_be_bytes(),
        &6_f64.to_be_bytes(),
    ]
    .concat();
    let y_count = HISTOGRAMS[start..end]
        .windows(y.len())
        .position(|w| w == y)
        .unwrap();
    reject(start + y_count + 3, froot::ErrorKind::Malformed);
    reject(end - 20 * size_of::<f32>() - 1, froot::ErrorKind::Malformed); // TArrayF count
}

#[test]
fn rejects_invalid_axes_cell_counts_errors_and_indices() {
    assert!(TH2F::from_bins([0., 1.], [1., 1.], [1.]).is_err());
    assert!(TH2I::from_regular_bins((1, 0., 1.), (0, 0., 1.), []).is_err());
    assert!(TH2L::from_regular_bins((65536, 0., 1.), (65536, 0., 1.), []).is_err());
    assert!(TH3S::from_bins([0., 1.], [0., 1.], [0., 1., 2.], [1]).is_err());
    let h = TH3F::from_regular_bins((2, -1., 1.), (1, 0., 3.), (1, 1., 2.), [1., 2.]).unwrap();
    assert_eq!(h.bin([usize::MAX, 0, 0]), None);
    assert_eq!(h.bin([1, 1, 0]), None);
    assert_eq!(h.bin_with_flow([3, 2, 2]), Some(0.));
    assert_eq!(h.bin_with_flow([4, 2, 2]), None);
    assert!(h.with_sumw2([1., 2.]).is_err());
}

#[test]
#[cfg(any(unix, windows))]
fn writes_copied_regular_and_constructed_histograms_in_a_nested_directory() {
    assert!(TH1D::from_bins([0., 0.], [1.]).is_err());
    assert!(TH1D::from_bins([0., 1., f64::NAN], [1., 2.]).is_err());
    assert!(TH1D::from_bins([0., 1., 2.], [1.]).is_err());
    let signed_zero = TH1D::from_regular_bins(-0., 1., [2.]).unwrap();
    assert_eq!(signed_zero.edges()[0].to_bits(), (-0.0f64).to_bits());
    let (weighted, regular) = {
        let file = froot::RootFile::from_source(
            MemorySource::new(HISTOGRAMS),
            froot::ReadOptions::default(),
        )
        .unwrap();
        let plots = file.directory("plots").unwrap();
        (
            plots.object::<TH1D>("pt").unwrap(),
            plots.object::<TH1D>("regular").unwrap(),
        )
    };
    let created = TH1D::from_regular_bins(-2., 2., [4., 9., 16., 25.])
        .unwrap()
        .with_name_title("constructed", "constructed spectrum")
        .with_x_title("mass")
        .with_flows(1., 36.)
        .with_sumw2([1., 4., 9., 16., 25., 36.])
        .unwrap();
    let path = std::env::temp_dir().join(format!("froot-histograms-{}.root", std::process::id()));
    let mut output = froot::create(&path).unwrap();
    output
        .create_directory("analysis")
        .unwrap()
        .create_directory("plots")
        .unwrap()
        .write_object("pt", &weighted)
        .unwrap();
    let mut plots = output
        .directory("analysis")
        .unwrap()
        .directory("plots")
        .unwrap();
    plots.write_object("regular", &regular).unwrap();
    plots.write_object("constructed_key", &created).unwrap();
    let source =
        froot::RootFile::from_source(MemorySource::new(HISTOGRAMS), froot::ReadOptions::default())
            .unwrap();
    let input = source.directory("plots").unwrap();
    copy_spectra(&input, &mut plots, true);
    let plane = TH2F::from_bins([0., 1., 3.], [-1., 0., 2.], [1.5, -2.25, 3., 4.])
        .unwrap()
        .with_y_title("angle")
        .with_sumw2([1.; 16])
        .unwrap();
    plots.write_object("matrix", &plane).unwrap();
    let cube = TH3I::from_regular_bins((2, 0., 2.), (1, 0., 1.), (3, 0., 3.), [1, 2, 3, 4, 5, 6])
        .unwrap()
        .with_z_title("layer");
    plots.write_object("volume", &cube).unwrap();
    output.finish().unwrap();

    let file = froot::open(&path).unwrap();
    let plots = file
        .directory("analysis")
        .unwrap()
        .directory("plots")
        .unwrap();
    check_spectra(&plots, true);
    let copied_plane = plots.object::<TH2F>("matrix").unwrap();
    assert_eq!(
        copied_plane.bins().collect::<Vec<_>>(),
        [1.5, -2.25, 3., 4.]
    );
    assert_eq!(copied_plane.with_flow_bins(), plane.with_flow_bins());
    assert_eq!(copied_plane.y_title(), b"angle");
    let copied_cube = plots.object::<TH3I>("volume").unwrap();
    assert_eq!(copied_cube.bins().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
    assert_eq!(copied_cube.bin([0, 0, 2]), Some(5));
    assert_eq!(copied_cube.z_title(), b"layer");
    let copied = plots.object::<TH1D>("pt").unwrap();
    assert_eq!(copied.edges(), weighted.edges());
    assert_eq!(copied.with_flow_bins(), weighted.with_flow_bins());
    assert_eq!(copied.sumw2(), weighted.sumw2());
    assert_eq!(copied.title(), weighted.title());
    assert_eq!(copied.y_title(), b"counts");
    assert_eq!(copied.z_title(), b"aux");
    let fixed = plots.object::<TH1D>("regular").unwrap();
    assert!(fixed.has_uniform_bins());
    assert_eq!(fixed.with_flow_bins(), regular.with_flow_bins());
    assert_eq!(fixed.sumw2(), None);
    let constructed = plots.object::<TH1D>("constructed_key").unwrap();
    assert_eq!(constructed.name(), b"constructed");
    assert_eq!(constructed.x_title(), b"mass");
    assert_eq!(constructed.bins(), &[4., 9., 16., 25.]);
    assert_eq!(constructed.with_flow_bins(), &[1., 4., 9., 16., 25., 36.]);
    assert_eq!(constructed.sumw2().unwrap(), &[1., 4., 9., 16., 25., 36.]);
    if let Some(destination) = std::env::var_os("FROOT_HISTOGRAM_OUTPUT") {
        std::fs::copy(&path, destination).unwrap();
    }
    std::fs::remove_file(path).unwrap();
}
