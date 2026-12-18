//! Bounded read-ahead for ZIP's many small header reads and short seeks.
use std::io::{self, BufReader, Read, Seek, SeekFrom};

// Bulk decompressor reads of 8 KiB or more can bypass the cache.
const WINDOW: usize = 8 * 1024;

/// Unlike `BufReader::seek`, keep unread bytes on seeks within the current buffer.
/// No archive metadata, checks, or decompression behaviour changes.
pub(super) struct ZipInput<R> {
    inner: BufReader<R>,
    position: u64,
}

impl<R: Read + Seek> ZipInput<R> {
    pub(super) fn new(mut reader: R) -> io::Result<Self> {
        let position = reader.stream_position()?;
        Ok(Self {
            inner: BufReader::with_capacity(WINDOW, reader),
            position,
        })
    }
}

impl<R: Read> Read for ZipInput<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.position += read as u64;
        Ok(read)
    }
}

impl<R: Read + Seek> Seek for ZipInput<R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
            SeekFrom::End(_) => None,
        };
        if let Some(target) = target {
            let distance = self.position.abs_diff(target);
            if distance <= WINDOW as u64 {
                let delta = if target >= self.position {
                    distance as i64
                } else {
                    -(distance as i64)
                };
                self.inner.seek_relative(delta)?;
                self.position = target;
                return Ok(target);
            }
        }
        self.position = self.inner.seek(from)?;
        Ok(self.position)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn header_pass_reuses_read_ahead_without_changing_zip_entries() -> io::Result<()> {
        use std::{cell::Cell, io::Write};
        use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

        struct Counted<'a, R> {
            inner: R,
            counts: &'a Cell<(usize, usize)>,
        }
        impl<R: Read> Read for Counted<'_, R> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let (read, seek) = self.counts.get();
                self.counts.set((read + 1, seek));
                self.inner.read(buf)
            }
        }
        impl<R: Seek> Seek for Counted<'_, R> {
            fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
                let (read, seek) = self.counts.get();
                self.counts.set((read, seek + 1));
                self.inner.seek(pos)
            }
        }
        fn entries<R: Read + Seek>(
            mut archive: ZipArchive<R>,
        ) -> zip::result::ZipResult<Vec<(String, u64)>> {
            (0..archive.len())
                .map(|i| {
                    let file = archive.by_index_raw(i)?;
                    Ok((file.name()?.into_owned(), file.size()))
                })
                .collect()
        }

        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..1024 {
            writer.start_file(format!("test/{index}.txt"), SimpleFileOptions::default())?;
            writer.write_all(b"sample")?;
        }
        let bytes = writer.finish()?.into_inner();
        let base = Cell::new((0, 0));
        let candidate = Cell::new((0, 0));
        let baseline = Counted {
            inner: Cursor::new(&bytes),
            counts: &base,
        };
        let buffered = Counted {
            inner: Cursor::new(&bytes),
            counts: &candidate,
        };

        assert_eq!(
            entries(ZipArchive::new(baseline)?)?,
            entries(ZipArchive::new(ZipInput::new(buffered)?)?)?
        );
        let (old_reads, old_seeks) = base.get();
        let (new_reads, new_seeks) = candidate.get();
        assert!(
            new_reads < old_reads / 4,
            "{old_reads} -> {new_reads} reads"
        );
        assert!(
            new_seeks < old_seeks / 4,
            "{old_seeks} -> {new_seeks} seeks"
        );
        Ok(())
    }

    #[test]
    fn preflight_then_extract_keeps_contents_across_buffer_edges() -> io::Result<()> {
        use std::{fs, io::Write};
        use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

        let temp = tempfile::tempdir()?;
        let path = temp.path().join("sample.zip");
        let dest = temp.path().join("unpacked");
        let mut writer = ZipWriter::new(fs::File::create(&path)?);
        let mut expected = Vec::new();
        for (i, n) in [0, 3, WINDOW - 1, WINDOW, WINDOW + 1, WINDOW * 5 + 13, 57]
            .into_iter()
            .enumerate()
        {
            let name = format!("folder/{i}.bin");
            let data: Vec<u8> = (0..n).map(|p| ((p * 19 + i) % 253) as u8).collect();
            let method = if i % 2 == 0 {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            writer.start_file(
                &name,
                SimpleFileOptions::default().compression_method(method),
            )?;
            writer.write_all(&data)?;
            expected.push((name, data));
        }
        writer.finish()?;
        let progress = crate::extract(&path, &dest, || false, |_| {})?;
        assert_eq!(progress.files, expected.len() as u64);
        for (name, data) in expected {
            assert_eq!(fs::read(dest.join(name))?, data);
        }
        Ok(())
    }

    #[test]
    fn short_and_long_seeks_keep_correct_file_positions() -> io::Result<()> {
        let bytes: Vec<_> = (0..WINDOW * 3).map(|i| (i % 251) as u8).collect();
        let mut disk = Cursor::new(bytes.as_slice());
        disk.seek(SeekFrom::Start(123))?;
        let mut reader = ZipInput::new(disk)?;
        let mut expected = Cursor::new(bytes.as_slice());
        expected.set_position(123);

        for seek in [
            SeekFrom::Current(0),
            SeekFrom::Start(134),
            SeekFrom::Current(-10),
            SeekFrom::Current(80),
            SeekFrom::Start((WINDOW + 9) as u64),
            SeekFrom::Current(-5),
            SeekFrom::End(-2),
            SeekFrom::End(1),
            SeekFrom::Start(0),
        ] {
            assert_eq!(reader.seek(seek)?, expected.seek(seek)?);
            let mut actual = [0; 257];
            let mut want = [0; 257];
            let left = (bytes.len() as u64).saturating_sub(expected.position());
            let count = left.min(actual.len() as u64) as usize;
            reader.read_exact(&mut actual[..count])?;
            expected.read_exact(&mut want[..count])?;
            if count == 0 {
                assert_eq!(reader.read(&mut actual)?, 0);
            }
            assert_eq!(&actual[..count], &want[..count]);
            assert_eq!(reader.stream_position()?, expected.stream_position()?);
        }
        reader.rewind()?;
        assert!(reader.seek(SeekFrom::Current(-1)).is_err());
        assert_eq!(reader.stream_position()?, 0);
        Ok(())
    }
}
