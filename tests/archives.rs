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
