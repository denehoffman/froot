use froot::{FileWriter, WriteOptions};
use std::fs::File;

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let count: usize = args[2].to_str().unwrap().parse().unwrap();
    let destination = File::create(&args[1]).unwrap();
    let mut writer = FileWriter::new(
        destination,
        args.get(3)
            .map_or(b"events".as_slice(), |s| s.as_encoded_bytes()),
        args.get(4)
            .map_or(b"value.I".as_slice(), |s| s.as_encoded_bytes()),
        WriteOptions::new(100_000, 7).unwrap(),
    )
    .unwrap();
    let values = [
        0,
        -1,
        1,
        i32::MIN,
        i32::MAX,
        42,
        -42,
        100,
        -100,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
    ];
    let input: Vec<_> = (0..count).map(|i| values[i % values.len()]).collect();
    for chunk in input.chunks(5) {
        writer.append(chunk).unwrap();
        if args.get(5).is_some_and(|s| s == "flush") {
            writer.flush().unwrap();
        }
    }
    let finished = writer.finish().unwrap();
    assert_eq!(finished.entries, count as u64);
    assert_eq!(
        finished.extent,
        finished.destination.metadata().unwrap().len()
    );
}
