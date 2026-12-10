use froot::{Th1D, io::MemorySource};

const HISTOGRAMS: &[u8] = include_bytes!("fixtures/histogram/histograms.root");

#[test]
fn reads_root_histogram_edges_flow_bins_errors_and_payload_names() {
    let file = froot::RootFile::from_source(
        MemorySource::new(HISTOGRAMS),
        froot::ReadOptions::with_budget(1_000_000).unwrap(),
    )
    .unwrap();
    let plots = file.directory("plots").unwrap();
    let histogram = plots.object::<Th1D>("pt").unwrap();
    assert_eq!(histogram.name(), b"intrinsic");
    assert_eq!(histogram.title(), b"weighted spectrum");
    assert_eq!(histogram.x_title(), b"energy");
    assert_eq!(histogram.edges(), &[-1.0, 1.0, 3.5, 10.0]);
    assert_eq!(histogram.with_flow_bins(), &[1.5, 2.25, 3.0, 5.0, 7.0]);
    assert_eq!(histogram.sumw2().unwrap(), &[2.25, 5.0625, 9.0, 25.0, 49.0]);
    assert_eq!(histogram.entries(), 5.0);
    let regular = plots.object::<Th1D>("regular").unwrap();
    assert!(regular.has_uniform_bins());
    assert_eq!(regular.edges(), &[-2.0, -1.0, 0.0, 1.0, 2.0]);
    assert!(regular.sumw2().is_none());
    assert_eq!(
        plots.object::<Th1D>("with_function").err().unwrap().kind,
        froot::ErrorKind::Unsupported
    );
}

#[test]
#[cfg(target_os = "linux")]
fn writes_copied_regular_and_constructed_histograms_in_a_nested_directory() {
    assert!(Th1D::from_bins([0., 0.], [1.]).is_err());
    assert!(Th1D::from_bins([0., 1., f64::NAN], [1., 2.]).is_err());
    assert!(Th1D::from_bins([0., 1., 2.], [1.]).is_err());
    let signed_zero = Th1D::from_regular_bins(-0., 1., [2.]).unwrap();
    assert_eq!(signed_zero.edges()[0].to_bits(), (-0.0f64).to_bits());
    let (weighted, regular) = {
        let file = froot::RootFile::from_source(
            MemorySource::new(HISTOGRAMS),
            froot::ReadOptions::default(),
        )
        .unwrap();
        let plots = file.directory("plots").unwrap();
        (
            plots.object::<Th1D>("pt").unwrap(),
            plots.object::<Th1D>("regular").unwrap(),
        )
    };
    let created = Th1D::from_regular_bins(-2., 2., [4., 9., 16., 25.])
        .unwrap()
        .with_name_title("constructed", "constructed spectrum")
        .with_x_title("mass")
        .with_flows(1., 36.)
        .with_sumw2([1., 4., 9., 16., 25., 36.])
        .unwrap();
    let path = std::env::temp_dir().join(format!("froot-th1d-{}.root", std::process::id()));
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
    output.finish().unwrap();

    let file = froot::open(&path).unwrap();
    let plots = file
        .directory("analysis")
        .unwrap()
        .directory("plots")
        .unwrap();
    let copied = plots.object::<Th1D>("pt").unwrap();
    assert_eq!(copied.edges(), weighted.edges());
    assert_eq!(copied.with_flow_bins(), weighted.with_flow_bins());
    assert_eq!(copied.sumw2(), weighted.sumw2());
    assert_eq!(copied.title(), weighted.title());
    assert_eq!(copied.y_title(), b"counts");
    assert_eq!(copied.z_title(), b"aux");
    let fixed = plots.object::<Th1D>("regular").unwrap();
    assert!(fixed.has_uniform_bins());
    assert_eq!(fixed.with_flow_bins(), regular.with_flow_bins());
    assert_eq!(fixed.sumw2(), None);
    let constructed = plots.object::<Th1D>("constructed_key").unwrap();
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
