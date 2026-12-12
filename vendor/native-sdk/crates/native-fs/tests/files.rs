use native_fs::{ListingError, NameFilter, copy_file, scan, sort_by_name};
use std::{cell::Cell, fs};

#[test]
fn scan_preserves_names_and_stops_after_the_current_batch() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("Рабочие файлы")).unwrap();
    for name in ["Отчёт 10.txt", "Отчёт 2.txt", "Другой.log"] {
        fs::write(temp.path().join(name), b"test").unwrap();
    }
    let mut entries = Vec::new();
    assert_eq!(
        scan(
            temp.path(),
            2,
            || false,
            |batch| {
                assert!(batch.len() <= 2);
                entries.extend(batch);
            }
        )
        .unwrap(),
        4
    );
    sort_by_name(&mut entries);
    assert_eq!(entries[0].name, "Рабочие файлы");
    assert_eq!(entries[2].name, "Отчёт 2.txt");
    assert_eq!(entries[3].size, Some(4));
    let reports = NameFilter::new("отчёт ext:txt", false);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| reports.accepts(entry))
            .count(),
        2
    );
    let one = NameFilter::new("отчёт ?.txt -ext:log", false);
    assert_eq!(entries.iter().filter(|entry| one.accepts(entry)).count(), 1);
    let received = Cell::new(0);
    assert!(matches!(
        scan(
            temp.path(),
            1,
            || received.get() == 1,
            |batch| {
                received.set(received.get() + batch.len());
            }
        ),
        Err(ListingError::Cancelled)
    ));
}

#[cfg(windows)]
#[test]
fn rename_handles_long_paths_without_replacing_another_file() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp
        .path()
        .join("Длинный путь".repeat(12))
        .join("Длинный путь".repeat(12));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("проект.txt");
    let destination = dir.join("архив.txt");
    fs::write(&source, b"a").unwrap();
    fs::write(&destination, b"b").unwrap();
    assert!(native_fs::rename_no_replace(&source, &destination).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"b");
    fs::remove_file(&destination).unwrap();
    native_fs::rename_no_replace(&source, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"a");
}

#[cfg(windows)]
#[test]
fn disk_usage_reports_safe_capacity_from_the_current_volume() {
    let temp = tempfile::tempdir().unwrap();
    let space = native_fs::volume_space(temp.path()).unwrap();
    assert!(space.total_bytes > 0);
    assert!(space.available_bytes <= space.total_bytes);
    assert!((0.0..=1.0).contains(&space.used_fraction()));
    assert!(
        native_fs::windows_drives()
            .unwrap()
            .iter()
            .any(|drive| temp.path().starts_with(&drive.root))
    );
}

#[test]
fn copying_keeps_the_existing_target_and_removes_cancelled_temporary_output() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    let dest = temp.path().join("destination");
    fs::write(&source, vec![1; 256 * 1024]).unwrap();
    fs::write(&dest, b"keep").unwrap();
    assert!(copy_file(&source, &dest, || false, |_| {}).is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"keep");
    fs::remove_file(&dest).unwrap();
    let progressed = Cell::new(false);
    assert!(
        copy_file(
            &source,
            &dest,
            || progressed.get(),
            |_| progressed.set(true)
        )
        .is_err()
    );
    assert!(!dest.exists());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    copy_file(&source, &dest, || false, |_| {}).unwrap();
    assert_eq!(fs::read(&source).unwrap(), fs::read(&dest).unwrap());
}
