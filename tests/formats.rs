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
    for ext in ["zip", "tar", "tar.gz", "TGZ"] {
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
    for ext in ["zip", "tar", "tgz"] {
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
    for name in ["archive.gz", "a.7z", "test.zip.exe", ".tar", ".tar.gz"] {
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
