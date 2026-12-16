use froot::{
    ErrorKind, ProfileError, ReadOptions, RootFile, TGraph, TGraphAsymmErrors, TGraphErrors, TH1D,
    TH3I, TProfile, TProfile2D, TProfile3D, io::MemorySource,
};

const OLD: &[u8] = include_bytes!("fixtures/plots/plots624.root");
const PLOTS: &[u8] = include_bytes!("fixtures/plots/plots.root");

fn open() -> RootFile<MemorySource<&'static [u8]>> {
    RootFile::from_source(MemorySource::new(PLOTS), ReadOptions::default()).unwrap()
}

#[test]
fn labels_use_bin_ids_and_share_class_tags_across_axes() {
    let cuts = open().object::<TH3I>("cuts").unwrap();
    assert_eq!(
        cuts.x_labels().collect::<Vec<_>>(),
        [Some(b"all".as_slice()), None, Some(b"selected".as_slice())]
    );
    assert_eq!(cuts.x_label(usize::MAX), None);
    assert_eq!(cuts.y_label(1), Some(b"background".as_slice()));
    assert_eq!(cuts.z_label(1), Some(b"late".as_slice()));
    assert_eq!(cuts.bin([2, 0, 1]), Some(42));
    let new = || TH1D::from_regular_bins(0., 2., [10., 5.]).unwrap();
    assert!(new().with_x_labels(["one"]).is_err());
    assert!(new().with_x_labels(["one", "two", "three"]).is_err());
    assert!(new().with_x_labels(["one", "bad\0"]).is_err());
    let h = new().with_x_labels(["early", ""]).unwrap();
    assert_eq!(h.x_label(0), Some(b"early".as_slice()));
    assert_eq!(h.x_label(1), None);
}

#[test]
fn rejects_out_of_bounds_and_duplicate_label_ids() {
    for id in [0_u32, 1, 4] {
        let mut bytes = PLOTS.to_vec();
        let at = bytes.windows(9).position(|w| w == b"\x08selected").unwrap() - 8;
        assert_eq!(&bytes[at..at + 4], &3_u32.to_be_bytes());
        bytes[at..at + 4].copy_from_slice(&id.to_be_bytes());
        let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap();
        assert_eq!(
            file.object::<TH3I>("cuts").err().unwrap().kind,
            ErrorKind::Malformed
        );
    }
}

#[test]
fn reads_graph_points_uncertainties_and_persisted_axes() {
    let file = open();
    let curve = file.object::<TGraph>("points").unwrap();
    assert_eq!(curve.name(), b"curve");
    assert_eq!(
        curve.points().collect::<Vec<_>>(),
        [(2., 4.), (-1., 3.), (2., -2.)]
    );
    assert!(curve.axis_histogram().is_none());
    assert_eq!(curve.y_limits(), [None, None]);
    assert!(file.object::<TGraph>("empty").unwrap().is_empty());
    let fit = file.object::<TGraphErrors>("symmetric").unwrap();
    assert_eq!(fit.point(1), Some((-1., 3.)));
    assert_eq!(fit.x_errors(), &[0.5, 1., 0.]);
    assert_eq!(fit.y_errors(), &[1., 1.5, 2.]);
    assert_eq!(fit.y_limits(), [Some(-7.), Some(12.)]);
    let band = file.object::<TGraphAsymmErrors>("asymmetric").unwrap();
    assert_eq!(band.x_errors_low(), fit.x_errors());
    assert_eq!(band.x_errors_high(), fit.y_errors());
    assert_eq!(band.y_errors_low(), fit.y_errors());
    assert_eq!(band.y_errors_high(), fit.x_errors());
    assert_eq!(band.axis_histogram().unwrap().x_title(), b"energy");
    assert_eq!(
        file.object::<TGraph>("symmetric").err().unwrap().kind,
        ErrorKind::Unsupported
    );
    let attached = file.object::<TGraph>("attached").unwrap();
    assert!(matches!(attached.functions().unwrap().entries().next(),
        Some((Some(froot::CollectionValue::TNamed { name, .. }), b""))
        if name.as_bytes()==b"attachment"));
    assert!(TGraph::new([1.], []).is_err());
    assert!(TGraphErrors::new([1.], [2.], [], [0.]).is_err());
    assert!(TGraphAsymmErrors::new([1.], [1.], [0.], [0.], [0.], []).is_err());
}

#[test]
fn profile_means_errors_weights_and_flow_statistics() -> Result<(), froot::Error> {
    let file = open();
    let mut line = file.object::<TProfile>("line")?;
    assert_eq!(line.name(), b"response");
    assert_eq!(line.value_limits(), Some([-10., 10.]));
    assert_eq!(line.edges(), &[-1., 0., 3.]);
    assert_eq!(line.x_label(1), Some(b"high".as_slice()));
    assert_eq!(line.entries(), 3.);
    assert_eq!(line.bins().collect::<Vec<_>>(), [0., 3.]);
    assert_eq!(line.with_flow_bins().collect::<Vec<_>>(), [-3., 0., 3., 0.]);
    let cell = line.bin_stats([1]).unwrap();
    assert_eq!(cell.entries, 3.);
    assert_eq!(cell.effective_entries, 9. / 5.);
    assert_eq!(cell.mean, 3.);
    assert!((cell.error - (10_f64 / 9.).sqrt()).abs() < 1e-14);
    assert!(!line.fill(2., 20.)?);
    assert_eq!(line.entries(), 3.);
    assert!(line.fill(1., -3.)?);
    assert_eq!(line.bin([1]), Some(1.5));
    assert_eq!(line.bin([2]), None);
    let plane = file.object::<TProfile2D>("plane")?;
    assert_eq!(plane.shape(), [2, 2]);
    assert_eq!(plane.error_mode(), ProfileError::Spread);
    assert_eq!(plane.bin([0, 1]), Some(4.));
    assert_eq!(plane.bin_stats([0, 1]).unwrap().error, 1.);
    assert_eq!(plane.bin_with_flow([2, 3]), Some(-4.));
    let cube = file.object::<TProfile3D>("cube")?;
    assert_eq!(cube.error_mode(), ProfileError::Integer);
    assert_eq!(cube.bin([1, 0, 0]), Some(6.));
    assert_eq!(cube.bin_stats([0, 1, 1]).unwrap().error, 1. / 12_f64.sqrt());
    assert_eq!(cube.bin_stats_with_flow([usize::MAX, 1, 1]), None);
    Ok(())
}

#[test]
fn filling_profiles_respects_edges_and_weight_changes() -> Result<(), froot::Error> {
    let mut line =
        TProfile::from_regular_bins((2, 0., 2.))?.with_error_mode(ProfileError::Gaussian);
    line.fill(0., 1.)?;
    line.fill_weighted(0., 5., 3.)?;
    line.fill(1., 7.)?;
    line.fill(2., 8.)?;
    assert!(line.fill(f64::NAN, 1.).is_err());
    assert_eq!(line.entries(), 4.);
    let stats = line.bin_stats([0]).unwrap();
    assert_eq!(stats.mean, 4.);
    assert_eq!(stats.effective_entries, 1.6);
    assert_eq!(stats.error, 0.5);
    assert_eq!(line.bin_with_flow([3]), Some(8.));
    assert_eq!(line.bin([1]), Some(7.));
    assert!(TProfile2D::new([1., 1.], [2., 3.]).is_err());
    assert!(TProfile::from_regular_bins((1_000_000_000, 0., 1.)).is_err());
    assert!(TProfile3D::from_regular_bins((1, 0., 1.), (0, 0., 2.), (2, 0., 2.)).is_err());
    Ok(())
}

#[test]
#[cfg(any(unix, windows))]
fn writes_labeled_histograms_profiles_and_graphs() -> Result<(), Box<dyn std::error::Error>> {
    round_trip(OLD, 62404, "plots624.root")?;
    round_trip(PLOTS, 64004, "plots.root")
}

#[cfg(any(unix, windows))]
fn round_trip(
    bytes: &[u8],
    version: u32,
    filename: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = RootFile::from_source(MemorySource::new(bytes), ReadOptions::default())?;
    assert_eq!(file.version(), version);
    let path = std::env::temp_dir().join(format!("froot-{}-{filename}", std::process::id()));
    let compress = cfg!(feature = "zlib") && version == 62404;
    let mut options = froot::WriteOptions::new(8_000_000, 1024)?;
    if compress {
        options = options.with_compression(froot::WriteCompression::Zlib { level: 4 });
    }
    let mut output = froot::PathWriter::create(&path, options)?;
    {
        let mut plots = output.create_directory("plots")?;
        macro_rules! copy {
            ($name:literal, $ty:ty) => {
                plots.write_object($name, &file.object::<$ty>($name)?)?
            };
        }
        copy!("cuts", TH3I);
        copy!("line", TProfile);
        copy!("plane", TProfile2D);
        copy!("cube", TProfile3D);
        copy!("points", TGraph);
        copy!("empty", TGraph);
        copy!("symmetric", TGraphErrors);
        copy!("asymmetric", TGraphAsymmErrors);
    }
    output.write_object(
        "cutflow",
        &TH1D::from_regular_bins(0., 3., [10., 7., 3.])?.with_x_labels([
            "all",
            "preselected",
            "accepted",
        ])?,
    )?;
    let x = [-1., 0., 3.];
    let y = [0., 1., 4.];
    let z = [-5., 2., 3.];
    let mut line = TProfile::new(x)?
        .with_name_title("response", "mean")
        .with_x_title("energy")
        .with_y_title("response")
        .with_x_labels(["", "high"])?;
    line.fill_weighted(1., 2., 2.)?;
    line.fill(1., 5.)?;
    line.fill_weighted(-2., -3., 4.)?;
    output.write_object("line", &line)?;
    let mut plane = TProfile2D::new(x, y)?.with_error_mode(ProfileError::Spread);
    plane.fill(-0.5, 2., 3.)?;
    plane.fill(-0.5, 2., 5.)?;
    plane.fill(1., 5., -4.)?;
    output.write_object("plane", &plane)?;
    let mut cube = TProfile3D::new(x, y, z)?.with_error_mode(ProfileError::Integer);
    cube.fill_weighted(1., 0.5, -3., 5., 2.)?;
    cube.fill(1., 0.5, -3., 8.)?;
    cube.fill(-0.5, 3., 2., 7.)?;
    output.write_object("cube", &cube)?;
    let a = [2., -1., 2.];
    let b = [4., 3., -2.];
    let l = [0.5, 1., 0.];
    let h = [1., 1.5, 2.];
    output.write_object(
        "points",
        &TGraph::new(a, b)?.with_name_title("curve", "curve"),
    )?;
    output.write_object("symmetric", &TGraphErrors::new(a, b, l, h)?)?;
    output.write_object("asymmetric", &TGraphAsymmErrors::new(a, b, l, h, h, l)?)?;
    output.finish()?;
    {
        let copy = froot::open(&path)?;
        let plots = copy.directory("plots")?;
        let key = plots.key_latest(b"cuts")?.unwrap();
        assert_eq!(
            key.record_bytes() - u32::from(key.key_bytes()) < key.object_bytes(),
            compress
        );
        assert_eq!(
            plots.object::<TH3I>("cuts")?.x_label(2),
            Some(b"selected".as_slice())
        );
        assert_eq!(plots.object::<TProfile>("line")?.bin([1]), Some(3.));
        assert_eq!(copy.object::<TProfile2D>("plane")?.bin([0, 1]), Some(4.));
        assert_eq!(copy.object::<TProfile3D>("cube")?.bin([1, 0, 0]), Some(6.));
        assert_eq!(plots.object::<TGraph>("points")?.point(2), Some((2., -2.)));
        assert_eq!(copy.object::<TGraphErrors>("symmetric")?.y_errors(), &h);
        assert_eq!(
            plots
                .object::<TGraphAsymmErrors>("asymmetric")?
                .axis_histogram()
                .unwrap()
                .x_title(),
            b"energy"
        );
    }
    if let Some(directory) = std::env::var_os("FROOT_SKIM_OUTPUT") {
        std::fs::copy(&path, std::path::Path::new(&directory).join(filename))?;
    }
    std::fs::remove_file(path)?;
    Ok(())
}

fn extent(name: &[u8]) -> std::ops::Range<usize> {
    let file = open();
    let dir = file.root_directory();
    let key = dir.key_latest(name).unwrap().unwrap();
    let start = key.offset() as usize + key.key_bytes() as usize;
    start..start + key.object_bytes() as usize
}

fn changed(at: usize, old: &[u8], new: &[u8]) -> RootFile<MemorySource<Vec<u8>>> {
    let mut bytes = PLOTS.to_vec();
    let value = &mut bytes[at..at + old.len()];
    assert_eq!(value, old);
    value.copy_from_slice(new);
    RootFile::from_source(MemorySource::new(bytes), ReadOptions::default()).unwrap()
}

#[test]
fn graph_layout_requires_matching_dictionary_base_and_array_length() {
    let key = extent(b"symmetric");
    // Both 6.24 and 6.40 use TGraphErrors v3. The counter and base changed.
    let checksum = 0xbdadb119_u32.to_be_bytes();
    let at = PLOTS.windows(4).position(|w| w == checksum).unwrap();
    let dictionary = changed(at, &checksum, &0x2a7ce30f_u32.to_be_bytes());
    let frame = changed(key.start + 11, &[5], &[4]);
    for file in [dictionary, frame] {
        assert_eq!(
            file.object::<TGraphErrors>("symmetric").err().unwrap().kind,
            ErrorKind::Unsupported
        );
        assert!(file.object::<TGraph>("points").is_ok());
    }
    // Each TGraphErrors uncertainty pointer has a presence byte and N doubles.
    let missing = changed(key.end - 25, &[1], &[0]);
    assert_eq!(
        missing
            .object::<TGraphErrors>("symmetric")
            .err()
            .unwrap()
            .kind,
        ErrorKind::Malformed
    );
}

#[test]
fn profile_rejects_malformed_counts_bases_and_unknown_modes() {
    let key = extent(b"line");
    let count = key.end - (4 + 4 * 8);
    let mode = count - (4 + 4 * 8);
    let wrong_size = changed(count, &4_u32.to_be_bytes(), &3_u32.to_be_bytes());
    assert_eq!(
        wrong_size.object::<TProfile>("line").err().unwrap().kind,
        ErrorKind::Malformed
    );
    let unknown = changed(mode, &0_u32.to_be_bytes(), &4_u32.to_be_bytes());
    let base = changed(key.start + 11, &[3], &[2]);
    for file in [unknown, base] {
        assert_eq!(
            file.object::<TProfile>("line").err().unwrap().kind,
            ErrorKind::Unsupported
        );
        assert!(file.object::<TProfile2D>("plane").is_ok());
    }
}
