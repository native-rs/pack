use native_pack::extract;
use std::{
    cell::Cell,
    fs,
    io::{self, Write},
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

// Simple, valid archive with implicit parent directory; always exercises the small-file gate.
fn archive(path: &Path) -> io::Result<()> {
    let mut z = ZipWriter::new(fs::File::create(path)?);
    for i in 0..65 {
        let name = if i == 0 {
            "first.txt".to_owned()
        } else {
            format!("docs/{i:02}.txt")
        };
        z.start_file(&name, SimpleFileOptions::default())?;
        z.write_all(&[i + 10; 33])?;
    }
    z.finish()?;
    Ok(())
}

#[test]
fn odd_file_count_preserves_contents_and_order_of_committed_files() -> io::Result<()> {
    let d = tempfile::tempdir()?;
    let input = d.path().join("a.zip");
    let out = d.path().join("out");
    archive(&input)?;
    let mut seen = 0;
    let result = extract(
        &input,
        &out,
        || false,
        |p| {
            if p.files > seen {
                assert_eq!(p.files, seen + 1);
                let name = if seen == 0 {
                    "first.txt".to_owned()
                } else {
                    format!("docs/{seen:02}.txt")
                };
                assert_eq!(fs::read(out.join(name)).unwrap(), vec![seen as u8 + 10; 33]);
                seen = p.files;
            }
        },
    )?;
    assert_eq!(seen, 65);
    assert_eq!(result.files, 65);
    assert_eq!(result.bytes, 65 * 33);
    assert_eq!(fs::read_dir(out.join("docs"))?.count(), 64);
    Ok(())
}

#[test]
fn cancel_during_second_member_drops_both_unpublished_temps() -> io::Result<()> {
    let d = tempfile::tempdir()?;
    let input = d.path().join("a.zip");
    let out = d.path().join("out");
    archive(&input)?;
    let stop = Cell::new(false);
    let err = extract(
        &input,
        &out,
        || stop.get(),
        |p| {
            if p.files == 0 && p.bytes > 33 {
                stop.set(true)
            }
        },
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(!out.join("first.txt").exists());
    assert_eq!(fs::read_dir(&out)?.count(), 1);
    assert_eq!(fs::read_dir(out.join("docs"))?.count(), 0);
    Ok(())
}

#[test]
fn cancel_after_first_publication_keeps_only_first_file() -> io::Result<()> {
    let d = tempfile::tempdir()?;
    let input = d.path().join("a.zip");
    let out = d.path().join("out");
    archive(&input)?;
    let stop = Cell::new(false);
    let err = extract(
        &input,
        &out,
        || stop.get(),
        |p| {
            if p.files == 1 {
                stop.set(true)
            }
        },
    )
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read(out.join("first.txt"))?, vec![10; 33]);
    assert_eq!(fs::read_dir(&out)?.count(), 2);
    assert_eq!(fs::read_dir(out.join("docs"))?.count(), 0);
    Ok(())
}

#[test]
fn later_directory_error_preserves_first_valid_member_and_user_data() -> io::Result<()> {
    let d = tempfile::tempdir()?;
    let input = d.path().join("a.zip");
    let out = d.path().join("out");
    archive(&input)?;
    let injected = Cell::new(false);
    let result = extract(
        &input,
        &out,
        || false,
        |p| {
            if p.bytes > 0 && !injected.replace(true) {
                fs::write(out.join("docs"), b"keep").unwrap()
            }
        },
    );
    assert!(result.is_err());
    assert_eq!(fs::read(out.join("first.txt"))?, vec![10; 33]);
    assert_eq!(fs::read(out.join("docs"))?, b"keep");
    assert_eq!(fs::read_dir(&out)?.count(), 2);
    Ok(())
}

#[test]
fn same_name_with_different_case_still_fails_before_any_output() -> io::Result<()> {
    let d = tempfile::tempdir()?;
    let input = d.path().join("a.zip");
    let out = d.path().join("out");
    let mut z = ZipWriter::new(fs::File::create(&input)?);
    for i in 0..65 {
        let name = if i == 0 {
            "Invoice.txt".into()
        } else if i == 64 {
            "invoice.TXT".into()
        } else {
            format!("{i}.txt")
        };
        z.start_file(name, SimpleFileOptions::default())?;
        z.write_all(&[1, 2, 3])?;
    }
    z.finish()?;
    assert_eq!(
        extract(&input, &out, || false, |_| {}).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(!out.exists());
    Ok(())
}

#[test]
fn hard_exit_child_only() {
    // Only the test process spawned below receives these variables.
    let Some(input) = std::env::var_os("PACK_TEST_HARD_EXIT_ARCHIVE") else {
        return;
    };
    let out = std::env::var_os("PACK_TEST_HARD_EXIT_OUT").unwrap();
    let after = std::env::var_os("PACK_TEST_HARD_EXIT_AFTER_PUBLISH").is_some();
    let _ = extract(
        Path::new(&input),
        Path::new(&out),
        || false,
        |p| {
            if (!after && p.files == 0 && p.bytes > 33) || (after && p.files == 1) {
                std::process::exit(73);
            }
        },
    );
    panic!("expected early exit was not reached");
}

#[test]
fn hard_exit_exposes_only_complete_finals_never_half_written_targets() -> io::Result<()> {
    for after in [false, true] {
        let d = tempfile::tempdir()?;
        let input = d.path().join("a.zip");
        let out = d.path().join("out");
        archive(&input)?;
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        cmd.args(["--exact", "hard_exit_child_only", "--nocapture"])
            .env("PACK_TEST_HARD_EXIT_ARCHIVE", &input)
            .env("PACK_TEST_HARD_EXIT_OUT", &out)
            .env_remove("PACK_TEST_HARD_EXIT_AFTER_PUBLISH");
        if after {
            cmd.env("PACK_TEST_HARD_EXIT_AFTER_PUBLISH", "yes");
        }
        assert_eq!(cmd.status()?.code(), Some(73));
        if after {
            assert_eq!(fs::read(out.join("first.txt"))?, vec![10; 33]);
        } else {
            assert!(!out.join("first.txt").exists());
        }
        assert!(!out.join("docs/01.txt").exists());
        let mut leftovers = 0;
        for parent in [&out, &out.join("docs")] {
            for item in fs::read_dir(parent)? {
                let item = item?;
                if item.file_type()?.is_file() && item.file_name() != "first.txt" {
                    assert!(item.file_name().to_string_lossy().starts_with(".tmp"));
                    leftovers += 1;
                }
            }
        }
        // Named temps are best-effort cleanup on both stable and candidate; no
        // destructors run under abrupt process termination. No filesystem sweeping.
        assert!(leftovers <= 2);
        println!("hard exit after_first_published={after}, uncommitted temp files={leftovers}");
    }
    Ok(())
}
