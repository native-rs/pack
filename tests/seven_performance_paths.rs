use native_pack::{create, extract, list};
use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, Read, Write},
};

#[test]
fn large_independent_chunks_roundtrip_without_losing_normal_eof() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("big.bin");
    let archive = tmp.path().join("big.7z");
    let output = tmp.path().join("out");
    let mut file = File::create(&input)?;
    const BLOCKS: u64 = 64;
    const BUF: usize = 64 * 1024;
    let x = [b'x'; BUF];
    let y = [b'y'; BUF];
    for value in [x, y] {
        for _ in 0..BLOCKS {
            file.write_all(&value)?;
        }
    }
    drop(file);
    let expected_len = 2 * BLOCKS * BUF as u64;
    assert_eq!(
        create(std::slice::from_ref(&input), &archive, || false, |_| {})?.bytes,
        expected_len
    );
    assert_eq!(list(&archive)?[0].size, expected_len);
    assert_eq!(
        extract(&archive, &output, || false, |_| {})?.bytes,
        expected_len
    );
    let mut file = File::open(output.join("big.bin"))?;
    let mut bytes = [0; BUF];
    for expected in [x, y] {
        for _ in 0..BLOCKS {
            file.read_exact(&mut bytes)?;
            assert_eq!(bytes, expected);
        }
    }
    assert_eq!(file.read(&mut bytes[..1])?, 0);

    let cancelled = Cell::new(false);
    let cancelled_archive = tmp.path().join("cancelled.7z");
    let error = create(
        &[input],
        &cancelled_archive,
        || cancelled.get(),
        |p| {
            if p.bytes > 0 {
                cancelled.set(true);
            }
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(
        matches!(fs::metadata(cancelled_archive), Err(e) if e.kind() == io::ErrorKind::NotFound)
    );
    Ok(())
}
