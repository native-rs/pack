use native_pack::{Format, Progress, create, extract, extract_beside, list, list_with_cancel};
use std::{
    cell::Cell,
    fs,
    io::{self, ErrorKind},
    path::Path,
};

#[test]
fn formats_preserve_unicode_empty_folders_and_large_files() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("Мой проект");
    fs::create_dir_all(root.join("Пусто"))?;
    let bytes = (0..524321).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    fs::write(root.join("тест.bin"), &bytes)?;
    fs::write(root.join("empty"), [])?;
    for ext in ["zip", "7z", "tar", "tar.gz", "TGZ"] {
        let file = dir.path().join(format!("backup.{ext}"));
        let mut last = Progress::default();
        let stats = create(
            std::slice::from_ref(&root),
            &file,
            || false,
            |p| {
                assert!(p.bytes >= last.bytes);
                last = p;
            },
        )?;
        assert_eq!(stats, last);
        assert_eq!(stats.files, 2);
        assert_eq!(stats.bytes, bytes.len() as u64);
        assert_eq!(list(&file)?.len(), 4);
        let (unpacked, path) = extract_beside(&file, || false, |_| {})?;
        assert_eq!(stats, unpacked);
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("backup")
        );
        assert!(!path.to_string_lossy().ends_with(".tar"));
        assert!(path.join("Мой проект/Пусто").is_dir());
        assert_eq!(fs::read(path.join("Мой проект/тест.bin"))?, bytes);
        assert_eq!(fs::metadata(path.join("Мой проект/empty"))?.len(), 0);
    }
    Ok(())
}

#[test]
fn cancel_does_not_publish_partial_archive() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("file");
    fs::write(&src, vec![42; 800000])?;
    for ext in ["zip", "7z", "tar", "tgz"] {
        let path = tmp.path().join(format!("file.{ext}"));
        let stop = Cell::new(false);
        let res = create(
            std::slice::from_ref(&src),
            &path,
            || stop.get(),
            |p| stop.set(p.bytes > 0),
        );
        assert_eq!(res.unwrap_err().kind(), ErrorKind::Interrupted);
        assert!(!path.exists());
        create(std::slice::from_ref(&src), &path, || false, |_| {})?;
        assert_eq!(
            list_with_cancel(&path, || true).unwrap_err().kind(),
            ErrorKind::Interrupted
        );
    }
    Ok(())
}

#[test]
fn rejected_names_or_links_create_no_destination() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("bad.tar");
    let dest = temp.path().join("result");
    for names in [
        vec!["a", "A"],
        vec!["a/b", "a"],
        vec!["a", "a/b"],
        vec!["safe", "NUL.txt"],
        vec!["a", "link"],
    ] {
        let mut tar = tar::Builder::new(Vec::new());
        for name in names {
            let mut h = tar::Header::new_gnu();
            h.set_size(0);
            if name == "link" {
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_link_name("a")?;
            }
            tar.append_data(&mut h, name, io::empty())?;
        }
        fs::write(&path, tar.into_inner()?)?;
        assert!(extract(&path, &dest, || false, |_| {}).is_err());
        assert!(!dest.exists());
    }
    Ok(())
}

#[test]
fn gzip_trailer_checked_before_publishing() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("тест");
    fs::write(&file, b"data")?;
    let archive = tmp.path().join("test.tar.gz");
    create(&[file], &archive, || false, |_| {})?;
    let mut bytes = fs::read(&archive)?;
    let checksum = bytes.len() - 8;
    bytes[checksum] ^= 1;
    fs::write(&archive, bytes)?;
    assert!(list(&archive).is_err());
    let dest = tmp.path().join("out");
    assert!(extract(&archive, &dest, || false, |_| {}).is_err());
    assert!(!dest.exists());
    Ok(())
}

#[test]
fn file_extensions_are_not_guessed() {
    assert_eq!(
        Format::from_path(Path::new("x.TAR.GZ")),
        Some(Format::TarGz)
    );
    for name in [
        "archive.gz",
        ".7z",
        ".rar",
        "test.zip.exe",
        ".tar",
        ".tar.gz",
    ] {
        assert!(Format::from_path(Path::new(name)).is_none());
    }
}

#[test]
fn truncated_tar_body_is_rejected_before_extraction() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("data");
    fs::write(&source, vec![42; 8192])?;
    let path = dir.path().join("test.tar");
    create(&[source], &path, || false, |_| {})?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_len(1024)?;
    assert!(list(&path).is_err());
    let dest = dir.path().join("target");
    assert!(extract(&path, &dest, || false, |_| {}).is_err());
    assert!(!dest.exists());
    Ok(())
}

// Single stored RAR4 member, including header and data CRC.
#[test]
fn rar_read_only_and_validation() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let file = root.path().join("input.RAR");
    let out = root.path().join("out");
    let mut bytes = vec![
        82, 97, 114, 33, 26, 7, 0, 207, 144, 115, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0, 88, 2, 116, 0,
        128, 43, 0, 13, 0, 0, 0, 13, 0, 0, 0, 2, 112, 64, 207, 117, 0, 0, 0, 0, 20, 48, 11, 0, 32,
        0, 0, 0, 101, 120, 97, 109, 112, 108, 101, 46, 116, 120, 116, 72, 101, 108, 108, 111, 32,
        110, 97, 116, 105, 118, 101, 46, 4, 176, 123, 0, 0, 7, 0,
    ];
    fs::write(&file, &bytes)?;
    assert_eq!(list(&file)?[0].name, "example.txt");
    extract(&file, &out, || false, |_| {})?;
    assert_eq!(fs::read(out.join("example.txt"))?, b"Hello native.");
    assert!(
        create(
            std::slice::from_ref(&file),
            &root.path().join("copy.rar"),
            || false,
            |_| {}
        )
        .is_err()
    );
    let pos = bytes.len() - 10;
    bytes[pos] ^= 1;
    fs::write(&file, &bytes)?;
    let bad = root.path().join("bad");
    assert!(extract(&file, &bad, || false, |_| {}).is_err());
    assert!(!bad.join("example.txt").exists());
    fs::write(
        &file,
        [
            82, 97, 114, 33, 26, 7, 0, 207, 144, 115, 0, 0, 13, 0, 0, 0, 0, 0, 0, 0, 240, 136, 116,
            0, 128, 46, 0, 13, 0, 0, 0, 13, 0, 0, 0, 2, 112, 64, 207, 117, 0, 0, 0, 0, 20, 48, 14,
            0, 32, 0, 0, 0, 46, 46, 47, 101, 120, 97, 109, 112, 108, 101, 46, 116, 120, 116, 72,
            101, 108, 108, 111, 32, 110, 97, 116, 105, 118, 101, 46, 4, 176, 123, 0, 0, 7, 0,
        ],
    )?;
    let escape = root.path().join("escape");
    assert!(extract(&file, &escape, || false, |_| {}).is_err());
    assert!(!escape.exists());
    Ok(())
}

#[test]
fn zip_batches_keep_order_and_data() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("files");
    fs::create_dir(&root)?;
    for i in 0..270 {
        fs::write(root.join(format!("{i:04}.txt")), vec![i as u8; 4096])?;
    }
    let zip = dir.path().join("out.zip");
    let stats = create(&[root], &zip, || false, |_| {})?;
    assert_eq!(stats.files, 270);
    let names = list(&zip)?;
    assert!(names.windows(2).all(|pair| pair[0].name < pair[1].name));
    let out = dir.path().join("check");
    extract(&zip, &out, || false, |_| {})?;
    for i in 0..270 {
        assert_eq!(
            fs::read(out.join(format!("files/{i:04}.txt")))?,
            vec![i as u8; 4096]
        );
    }
    Ok(())
}

#[test]
fn solid_blocks_keep_directories_empty_files_and_cancellation() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("tree");
    fs::create_dir_all(root.join("part"))?;
    fs::write(root.join("empty"), [])?;
    for i in 0..520 {
        fs::write(root.join(format!("part/{i:04}.txt")), vec![i as u8; 5000])?;
    }
    let archive = dir.path().join("test.7z");
    let stats = create(std::slice::from_ref(&root), &archive, || false, |_| {})?;
    assert_eq!(stats.files, 521);
    let out = dir.path().join("extracted");
    let unpacked = extract(&archive, &out, || false, |_| {})?;
    assert_eq!(unpacked, stats);
    for i in 0..520 {
        assert_eq!(
            fs::read(out.join(format!("tree/part/{i:04}.txt")))?,
            vec![i as u8; 5000]
        );
    }
    let stop = Cell::new(false);
    let cancelled = dir.path().join("stop.7z");
    assert!(
        create(
            &[root],
            &cancelled,
            || stop.get(),
            |p| if p.bytes > 0 {
                stop.set(true)
            }
        )
        .is_err()
    );
    assert!(!cancelled.exists());
    Ok(())
}

#[test]
fn plain_tar_keeps_header_alignment_and_checks_the_end_marker() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("input");
    fs::create_dir(&input)?;
    for (index, size) in [0, 511, 512, 513, 15, 32 * 1024 + 129]
        .into_iter()
        .cycle()
        .take(54)
        .enumerate()
    {
        fs::write(
            input.join(format!("файл-{index:02}.bin")),
            vec![index as u8; size],
        )?;
    }
    let archive = dir.path().join("out.tar");
    let stats = create(std::slice::from_ref(&input), &archive, || false, |_| {})?;
    let output = dir.path().join("unpacked");
    let extracted = extract(&archive, &output, || false, |_| {})?;
    assert_eq!(stats, extracted);
    assert_eq!(extracted.files, 54);
    for entry in fs::read_dir(input)? {
        let entry = entry?;
        assert_eq!(
            fs::read(entry.path())?,
            fs::read(output.join("input").join(entry.file_name()))?
        );
    }

    // Occupied destinations still fail, without changing completed files.
    assert_eq!(
        extract(&archive, &output, || false, |_| {})
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    assert_eq!(
        fs::read(output.join("input").join("файл-01.bin"))?,
        [1; 511]
    );

    // The empty first file was already complete when the second file was cancelled.
    let partial = dir.path().join("partial");
    let stop = Cell::new(false);
    let error = extract(
        &archive,
        &partial,
        || stop.get(),
        |event| {
            if event.files == 1 && event.bytes > 0 {
                stop.set(true);
            }
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
    assert_eq!(fs::read(partial.join("input").join("файл-00.bin"))?, []);
    assert_eq!(fs::read_dir(partial.join("input"))?.count(), 1);

    // Reject nonzero bytes beyond the TAR ending before creating any destination.
    let mut invalid = fs::read(&archive)?;
    invalid.extend([0xA5; 512]);
    fs::write(&archive, invalid)?;
    let refused = dir.path().join("refused");
    let error = extract(&archive, &refused, || false, |_| {}).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(!refused.exists());
    Ok(())
}
