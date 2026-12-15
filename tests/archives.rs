use native_pack::{create, extract, list};
use std::{cell::Cell, fs, io::ErrorKind};

#[test]
fn round_trips_files_and_empty_folders() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("Проект");
    fs::create_dir_all(source.join("пустая папка"))?;
    let contents = "Пример документа\n".repeat(12_000);
    fs::write(source.join("документ.txt"), &contents)?;
    fs::write(source.join("изображение.png"), b"stored example")?;
    let archive = temp.path().join("pack.zip");
    let packed = create(&[source], &archive, || false, |_| {})?;
    let names = list(&archive)?
        .into_iter()
        .map(|entry| entry.name)
        .collect::<Vec<_>>();
    assert_eq!(packed.files, 2);
    assert!(names.contains(&"Проект/документ.txt".into()));
    assert!(names.contains(&"Проект/пустая папка/".into()));
    let output = temp.path().join("извлечено");
    let extracted = extract(&archive, &output, || false, |_| {})?;
    assert_eq!(packed, extracted);
    assert_eq!(
        fs::read_to_string(output.join("Проект/документ.txt"))?,
        contents
    );
    assert!(output.join("Проект/пустая папка").is_dir());
    assert_eq!(
        extract(&archive, &output, || false, |_| {})
            .unwrap_err()
            .kind(),
        ErrorKind::AlreadyExists
    );
    Ok(())
}

#[test]
fn cancelled_creation_leaves_no_archive() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source.txt");
    fs::write(&source, vec![b'a'; 300_000])?;
    let destination = temp.path().join("output.zip");
    let cancelled = Cell::new(false);
    let error = create(
        &[source],
        &destination,
        || cancelled.get(),
        |event| {
            if event.bytes > 0 {
                cancelled.set(true);
            }
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
    assert!(!destination.exists());
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);
    Ok(())
}

#[test]
fn archive_members_must_stay_inside_the_destination() -> std::io::Result<()> {
    use std::{fs::File, io::Write};
    use zip::{ZipWriter, write::SimpleFileOptions};
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("fixture.zip");
    let mut writer = ZipWriter::new(File::create(&archive)?);
    writer
        .start_file("../outside.txt", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"fixture")?;
    writer.finish().unwrap();
    let destination = temp.path().join("output");
    assert_eq!(
        extract(&archive, &destination, || false, |_| {})
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert!(!temp.path().join("outside.txt").exists());
    assert!(!destination.exists());
    Ok(())
}

#[test]
fn rejects_file_folder_conflicts_before_writing() -> std::io::Result<()> {
    use std::{fs::File, io::Write};
    use zip::{ZipWriter, write::SimpleFileOptions};
    for names in [["Docs", "docs/note"], ["docs/note", "Docs"]] {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("conflict.zip");
        let mut writer = ZipWriter::new(File::create(&archive)?);
        for name in names {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"test")?;
        }
        writer.finish().unwrap();
        let destination = temp.path().join("output");
        let error = extract(&archive, &destination, || false, |_| {}).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(!destination.exists());
    }
    Ok(())
}

#[test]
fn cancellation_keeps_only_completed_files() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let first = temp.path().join("first.txt");
    let second = temp.path().join("second.txt");
    fs::write(&first, b"finished")?;
    fs::write(&second, vec![1; 300_000])?;
    let archive = temp.path().join("files.zip");
    create(&[first, second], &archive, || false, |_| {})?;
    let output = temp.path().join("result");
    let stop = Cell::new(false);
    let error = extract(
        &archive,
        &output,
        || stop.get(),
        |event| stop.set(event.files == 1 && event.bytes > 8),
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
    assert_eq!(fs::read(output.join("first.txt"))?, b"finished");
    assert_eq!(fs::read_dir(output)?.count(), 1);
    Ok(())
}

#[test]
fn retry_uses_a_new_folder_and_never_touches_existing_entries() -> std::io::Result<()> {
    use native_pack::extract_beside;
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("итог.txt");
    fs::write(&source, b"new")?;
    let archive = temp.path().join("Отчёт.zip");
    create(&[source], &archive, || false, |_| {})?;
    let (_, first) = extract_beside(&archive, || false, |_| {})?;
    assert_eq!(first, temp.path().join("Отчёт"));
    fs::write(first.join("итог.txt"), b"mine")?;
    let existing = temp.path().join("Отчёт (2)");
    fs::write(&existing, b"old")?;
    let (_, retry) = extract_beside(&archive, || false, |_| {})?;
    assert_eq!(retry, temp.path().join("Отчёт (3)"));
    assert_eq!(fs::read(first.join("итог.txt"))?, b"mine");
    assert_eq!(fs::read(existing)?, b"old");
    assert_eq!(fs::read(retry.join("итог.txt"))?, b"new");
    Ok(())
}

#[test]
fn stops_while_listing_names() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("first.txt");
    fs::write(&source, b"data")?;
    let archive = temp.path().join("test.zip");
    create(&[source], &archive, || false, |_| {})?;
    let started = Cell::new(false);
    let result = native_pack::list_with_cancel(&archive, || started.replace(true));
    assert_eq!(result.unwrap_err().kind(), ErrorKind::Interrupted);
    Ok(())
}

#[test]
fn a_large_directory_preserves_long_names_and_extensions() -> std::io::Result<()> {
    use std::fs::File;
    use zip::{ZipWriter, write::SimpleFileOptions};
    let temp = tempfile::tempdir()?;
    let archive = temp.path().join("test.zip");
    let mut writer = ZipWriter::new(File::create(&archive)?);
    let prefix = "Отчёт ".repeat(18);
    for n in 0..10_000 {
        writer
            .start_file(format!("{prefix}{n}.csv"), SimpleFileOptions::default())
            .unwrap();
    }
    writer.finish().unwrap();
    let entries = list(&archive)?;
    assert_eq!(entries.len(), 10_000);
    assert_eq!(entries[9999].name, format!("{prefix}9999.csv"));
    Ok(())
}

#[test]
fn stored_media_batch_cancels_and_cannot_replace_the_destination() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("media");
    fs::create_dir(&source)?;
    for index in 0..96 {
        fs::write(source.join(format!("{index:04}.png")), [b'P'; 9000])?;
    }
    let archive = temp.path().join("out.zip");
    let cancelled = Cell::new(false);
    let error = create(
        std::slice::from_ref(&source),
        &archive,
        || cancelled.get(),
        |event| {
            if event.files > 0 {
                cancelled.set(true);
            }
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
    assert!(!archive.exists());
    assert_eq!(fs::read_dir(temp.path())?.count(), 1);

    // Another writer may claim the destination while this archive is being created.
    let occupied = Cell::new(false);
    let error = create(
        &[source],
        &archive,
        || false,
        |event| {
            if event.files > 0 && !occupied.replace(true) {
                fs::write(&archive, b"existing output").unwrap();
            }
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&archive)?, b"existing output");
    assert_eq!(fs::read_dir(temp.path())?.count(), 2);
    Ok(())
}

#[test]
fn damaged_stored_member_never_replaces_completed_files() -> std::io::Result<()> {
    use std::{
        fs::File,
        io::{Seek, SeekFrom, Write},
    };
    let temp = tempfile::tempdir()?;
    let first = temp.path().join("first.jpg");
    let second = temp.path().join("second.png");
    fs::write(&first, [0x55; 9000])?;
    fs::write(&second, [0x11; 300_000])?;
    let archive = temp.path().join("media.zip");
    create(&[first, second], &archive, || false, |_| {})?;
    let mut zip = zip::ZipArchive::new(File::open(&archive)?).unwrap();
    let at = zip
        .by_name("second.png")
        .unwrap()
        .data_start()
        .expect("verified stored payload offset");
    drop(zip);
    let mut file = fs::OpenOptions::new().write(true).open(&archive)?;
    file.seek(SeekFrom::Start(at + 250_000))?;
    file.write_all(&[0x22])?;
    drop(file);
    let output = temp.path().join("unpacked");
    let error = extract(&archive, &output, || false, |_| {}).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(output.join("first.jpg"))?, [0x55; 9000]);
    assert_eq!(fs::read_dir(&output)?.count(), 1);
    Ok(())
}
