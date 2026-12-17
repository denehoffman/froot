use froot::{
    CountedValues, ErrorKind, PrimitiveSlice as P, PrimitiveType as T, ReadOptions, RootFile,
    Shape, TLorentzVector, TreeBranchTarget as Target, TreeBranchValues as Values, TreeObject,
    io::{ByteSource, MemorySource},
};
use std::{cell::Cell, path::PathBuf};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const COUNTED: &[u8] = include_bytes!("fixtures/ttree_counted/events.root");

#[test]
fn grouped_rows_match_explicit_event_loops_and_keep_source_positions() -> Result {
    let file = RootFile::from_source(
        MemorySource::new(COUNTED),
        ReadOptions::with_budget(2_000_000)?,
    )?;
    let tree = file.tree("events")?;
    let items = tree
        .group("n")?
        .repeat("n")?
        .entry("source")?
        .index("position")?;
    let schema = items.schema();
    assert_eq!(
        schema.field_named(b"pairs")?.unwrap().dimensions(),
        Some([2].as_slice())
    );
    let id = schema.field_named(b"ids")?.unwrap();
    assert_eq!(id.shape(), Some(Shape::Primitive(T::I32)));
    let mut flat = items.lazy_rows()?;
    let mut held = None;
    for (i, event) in tree.lazy_rows()?.enumerate() {
        let event = event?;
        let n = if i < 2 { 0 } else { 3 * i % 8 };
        let group = event.group(&items)?;
        assert_eq!(group.len(), n);
        for (j, member) in group.enumerate() {
            let row = flat.next().unwrap()?;
            assert_eq!(row.entry(), i as u64);
            assert_eq!(member.index(), Some(j));
            assert_eq!(row.index(), Some(j));
            assert_eq!(row.get::<u64>("source")?, i as u64);
            assert_eq!(row.get::<u64>("position")?, j as u64);
            assert_eq!(member.get::<i32>("n")?, n as i32);
            assert_eq!(row.get_field::<i32>(&id)?, (100 * i + j) as i32);
            assert_eq!(row.get::<i32>("ids")?, member.get::<i32>("ids")?);
            assert!(row.get::<f32>("pairs").is_err());
            let x = i as f32;
            assert_eq!(
                row.array("pairs")?,
                P::F32(&[x + 0.5 * j as f32, -x - 0.25 * j as f32])
            );
            if held.is_none() {
                held = Some(row);
            }
        }
    }
    assert!(flat.next().is_none());
    assert_eq!(held.unwrap().get::<i32>("ids")?, 200);
    assert!(tree.group("ids").is_err());
    assert!(items.select(["ids", "ids"]).is_err());
    assert!(items.repeat("ids").is_err());
    assert!(items.entry("position").is_err());
    assert!(items.lookup("pairs", "pairs").is_err());
    assert!(items.at_index("n").is_err());
    let other = file.tree("events")?;
    let event = other.lazy_rows()?.next().unwrap()?;
    assert!(event.group(&items).is_err());
    let subset = items.select(["position", "ids"])?;
    assert!(
        subset
            .lazy_rows()?
            .next()
            .unwrap()?
            .get_field::<i32>(&id)
            .is_err()
    );
    Ok(())
}

#[test]
fn rejected_events_and_unrequested_branches_do_no_extra_io() -> Result {
    struct CountReads(Cell<usize>);
    impl ByteSource for CountReads {
        fn len(&self) -> u64 {
            COUNTED.len() as u64
        }
        fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> std::io::Result<()> {
            self.0.set(self.0.get() + 1);
            MemorySource::new(COUNTED).read_exact_at(offset, dst)
        }
    }
    let source = CountReads(Cell::new(0));
    let file = RootFile::from_source(&source, ReadOptions::with_budget(2_000_000)?)?;
    let tree = file.tree("events")?;
    let before = source.0.get();
    let items = tree.group("n")?.index("j")?;
    let mut rows = items.lazy_rows()?;
    assert_eq!(source.0.get(), before);
    let a = rows.next().unwrap()?;
    assert_eq!(a.get::<u64>("j")?, 0);
    let counter_only = source.0.get();
    assert!(counter_only > before);
    let b = rows.next().unwrap()?;
    assert_eq!(source.0.get(), counter_only);
    assert_eq!(b.get::<i32>("ids")?, 201);
    let with_ids = source.0.get();
    assert!(with_ids > counter_only);
    assert_eq!(a.get::<i32>("ids")?, 200);
    assert_eq!(source.0.get(), with_ids);
    Ok(())
}

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Self {
        Self(std::env::temp_dir().join(format!("froot-lazy-{name}-{}.root", std::process::id())))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// Write a small input with two distinct axes. Several candidates can
// reference one object. Empty events may have invalid unused indices.
fn events_file(path: &Temp) -> Result {
    let file = froot::open("tests/fixtures/clones_dense/dense.root")?;
    let tree = file.tree("events")?;
    let input = tree.select(["p4s"])?.batches()?.next().unwrap()?;
    let records = input.branch_column("p4s")?.as_record()?;
    let mut output = froot::create(&path.0)?;
    let mut events = output.create_tree_from_branches(
        "events",
        &[
            ("n", Target::Scalar(T::I32)),
            (
                "choice",
                Target::Counted {
                    counter: 0,
                    primitive: T::I32,
                    inner_dimensions: &[],
                },
            ),
            (
                "weight",
                Target::Counted {
                    counter: 0,
                    primitive: T::F32,
                    inner_dimensions: &[],
                },
            ),
            ("best", Target::Scalar(T::I32)),
            ("vectors", Target::Object(TreeObject::ClonesArray)),
        ],
    )?;
    let offsets = &[0, 0, 3, 4, 9, 9, 11, 15, 16, 16];
    let column = |values| {
        Values::Counted(CountedValues {
            offsets,
            inner_dimensions: &[],
            values,
        })
    };
    events.append_branch_columns(&[
        P::I32(&[0, 3, 1, 5, 0, 2, 4, 1, 0]).into(),
        column(P::I32(&[2, 0, 2, 0, 1, -1, 6, 0, 2, 0, 1, 0, 0, 1, 3, 0])),
        column(P::F32(&[
            1., 2., 3., 4., 5., 6., 7., 8., 9., 10., 11., 12., 13., 14., 15., 16.,
        ])),
        P::I32(&[-1, 1, 0, 3, 0, 1, 0, 0, 0]).into(),
        Values::Object(records),
    ])?;
    output.finish()?;
    Ok(())
}

#[test]
fn lookups_keep_hidden_dependencies_and_gather_original_slots() -> Result {
    let path = Temp::new("indexed");
    events_file(&path)?;
    let file = froot::open(&path.0)?;
    let tree = file.tree("events")?;
    let flat = tree
        .group("n")?
        .at_index("vectors")?
        .lookup_as("particle", "vectors", "choice")?
        .lookup_as("picked", "weight", "choice")?
        .select(["particle", "picked", "vectors"])?;
    let mut rows = flat.lazy_rows()?;
    for (i, j) in [2, 0, 2].into_iter().enumerate() {
        let row = rows.next().unwrap()?;
        assert!(row.get::<i32>("choice").is_err());
        assert_eq!(row.get::<f64>(["vectors", "fE"])?, 110.25 + i as f64);
        let p4 = row.get::<TLorentzVector>("particle")?;
        assert_eq!(p4.energy, 110.25 + j as f64);
        assert_eq!(row.record("particle")?.get::<f64>("fE")?, p4.energy);
        assert_eq!(row.get::<f64>(["particle", "fP", "fX"])?, 100.25 + j as f64);
        assert_eq!(row.get::<f32>("picked")?, 1. + j as f32);
    }
    for row in rows.by_ref().skip(2).take(2) {
        let row = row?;
        assert!(row.get::<TLorentzVector>("particle").is_err());
        assert!(row.get::<f32>("picked").is_err());
    }
    assert_eq!(rows.next().unwrap()?.get::<f32>("picked")?, 5.);
    let direct = tree
        .select(["best"])?
        .entry("entry")?
        .lookup("vectors", "best")?
        .lookup_as("w", "weight", "best")?;
    let mut events = direct.lazy_rows()?;
    let first = events.next().unwrap()?;
    assert_eq!(first.get::<u64>("entry")?, 0);
    assert!(first.get::<TLorentzVector>("vectors").is_err());
    let second = events.next().unwrap()?;
    assert_eq!(second.get::<f64>(["vectors", "fE"])?, 111.25);
    assert_eq!(second.get::<f32>("w")?, 2.);
    assert!(direct.index("i").is_err());
    assert!(tree.select(["best"])?.lookup("vectors", "choice").is_err());
    Ok(())
}

#[test]
fn append_uses_only_accepted_members_and_keeps_object_classes() -> Result {
    let source = Temp::new("skim-source");
    let dest = Temp::new("skim-output");
    events_file(&source)?;
    let file = froot::open(&source.0)?;
    let tree = file.tree("events")?;
    let view = tree
        .group("n")?
        .lookup("vectors", "choice")?
        .index("slot")?
        .entry("source")?
        .select(["source", "slot", "weight", "vectors"])?;
    let mut output = froot::create(&dest.0)?;
    let mut skim = output.create_tree("flat", view.schema())?;
    for row in view.lazy_rows()? {
        let row = row?;
        if row.entry() != 1 || row.get::<f32>("weight")? == 2. {
            continue;
        }
        skim.append(&row)?;
    }
    let invalid = view.lazy_rows()?.nth(5).unwrap()?;
    assert_eq!(
        skim.append(&invalid).unwrap_err().kind,
        ErrorKind::InvalidRequest
    );
    output.finish()?;
    let copy = froot::open(&dest.0)?;
    let flat = copy.tree("flat")?;
    assert_eq!(flat.entries(), 2);
    for (i, row) in flat.rows()?.enumerate() {
        let row = row?;
        assert_eq!(row.get::<u64>("slot")?, (2 * i) as u64);
        assert_eq!(row.get::<u64>("source")?, 1);
        assert_eq!(row.record("vectors")?.get::<f64>("fE")?, 112.25);
    }
    Ok(())
}

#[test]
fn event_and_group_skims_preserve_counted_and_inner_array_shapes() -> Result {
    let file = froot::open("tests/fixtures/ttree_counted/events.root")?;
    let tree = file.tree("events")?;
    let dest = Temp::new("pairs");
    let mut output = froot::create(&dest.0)?;
    let items = tree.group("n")?;
    let mut accepted = output.create_tree("flat", items.schema())?;
    for row in items.lazy_rows()? {
        accepted.append(&row?)?;
    }
    let mut all = output.create_tree("events", tree.schema())?;
    for event in tree.lazy_rows()? {
        all.append(&event?)?;
    }
    output.finish()?;
    let copy = froot::open(&dest.0)?;
    assert_eq!(copy.tree("events")?.entries(), tree.entries());
    let flat = copy.tree("flat")?;
    let pair = flat.schema().field_named(b"pairs")?.unwrap();
    assert_eq!(pair.shape(), Some(Shape::FixedArray(T::F32)));
    let row = flat.rows()?.next().unwrap()?;
    assert_eq!(
        row.view()
            .fixed_array(&row.schema().field_named(b"pairs")?.unwrap())?
            .values(),
        P::F32(&[2., -2.])
    );
    Ok(())
}

#[test]
fn energy_cuts_skip_momentum_and_other_slots_in_the_same_entry() -> Result {
    let path = Temp::new("member-cut");
    events_file(&path)?;
    let mut bytes = std::fs::read(&path.0)?;
    // Mark the nested TVector3's TObject as a persistent reference in slot 1.
    // Its three coordinates immediately precede the energy in this v4 frame.
    let energy = bytes
        .windows(8)
        .position(|w| w == 111.25f64.to_be_bytes())
        .unwrap();
    assert_eq!(&bytes[energy - 40..energy - 34], &[0x40, 0, 0, 36, 0, 3]);
    bytes[energy - 25] |= 0x10;
    let file = RootFile::from_source(
        MemorySource::new(bytes),
        ReadOptions::with_budget(2_000_000)?,
    )?;
    let tree = file.tree("events")?;
    let plan = tree.group("n")?.at_index("vectors")?;
    let mut rows = plan.lazy_rows()?;
    let first = rows.next().unwrap()?;
    let second = rows.next().unwrap()?;
    let third = rows.next().unwrap()?;
    assert_eq!(third.get::<TLorentzVector>("vectors")?.energy, 112.25);
    assert_eq!(second.get::<f64>(["vectors", "fE"])?, 111.25);
    let error = second.get::<TLorentzVector>("vectors").unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.read_context.unwrap().entries, Some(1..2));
    assert_eq!(first.get::<TLorentzVector>("vectors")?.energy, 110.25);
    Ok(())
}

#[test]
fn whole_lazy_event_can_be_skimmed_without_grouping() -> Result {
    let input = Temp::new("whole");
    let output = Temp::new("unmodified");
    events_file(&input)?;
    let source = froot::open(&input.0)?;
    let events = source.tree("events")?;
    let mut target = froot::create(&output.0)?;
    let mut copy = target.create_tree("events", events.schema())?;
    for event in events.lazy_rows()? {
        let event = event?;
        if event.get::<i32>("n")? > 0 {
            copy.append(&event)?;
        }
    }
    target.finish()?;
    let new = froot::open(&output.0)?;
    let reread = new.tree("events")?;
    assert_eq!(reread.entries(), 6);
    assert_eq!(
        reread
            .group("n")?
            .at_index("vectors")?
            .lazy_rows()?
            .next()
            .unwrap()?
            .get::<TLorentzVector>("vectors")?
            .energy,
        110.25
    );
    Ok(())
}
