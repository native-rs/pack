//! Small writes and ZIP's nearby header backpatches share one bounded output window.
//! Only Pack's private, seekable temporary file uses this. Publication stays outside it.
use std::io::{self, Cursor, Seek, SeekFrom, Write};

const CAPACITY: usize = 32 * 1024;

pub(super) struct ZipOutput<W> {
    inner: W,
    start: u64,
    window: Cursor<Vec<u8>>,
    failed: bool,
}

impl<W: Write + Seek> ZipOutput<W> {
    pub(super) fn new(mut inner: W) -> io::Result<Self> {
        let start = inner.stream_position()?;
        Ok(Self {
            inner,
            start,
            window: Cursor::new(Vec::with_capacity(CAPACITY)),
            failed: false,
        })
    }

    fn healthy(&self) -> io::Result<()> {
        if self.failed {
            Err(io::Error::other("ZIP output previously failed"))
        } else {
            Ok(())
        }
    }

    fn position(&self) -> io::Result<u64> {
        self.start
            .checked_add(self.window.position())
            .ok_or_else(|| io::Error::other("ZIP position overflow"))
    }

    // The underlying cursor is at start while the window has data. After draining,
    // restore the caller's position, which can be inside an overwritten header.
    fn drain(&mut self) -> io::Result<()> {
        self.healthy()?;
        let pos = self.position()?;
        if !self.window.get_ref().is_empty() {
            self.failed = true; // do not retry an uncertain partial write during ZipWriter cleanup
            self.inner.write_all(self.window.get_ref())?;
            if self.window.position() != self.window.get_ref().len() as u64 {
                self.inner.seek(SeekFrom::Start(pos))?;
            }
            self.window.get_mut().clear();
            self.window.set_position(0);
            self.start = pos;
            self.failed = false;
        }
        Ok(())
    }
}

impl<W: Write + Seek> Write for ZipOutput<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.healthy()?;
        if data.len() >= CAPACITY {
            self.drain()?;
            let n = self.inner.write(data)?;
            self.start += n as u64;
            Ok(n)
        } else {
            if data.len() > CAPACITY - self.window.position() as usize {
                self.drain()?;
            }
            self.window.write(data)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.drain()?;
        self.inner.flush()
    }
}

impl<W: Write + Seek> Seek for ZipOutput<W> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.healthy()?;
        let target = match from {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(delta) => {
                Some(self.position()?.checked_add_signed(delta).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid ZIP seek")
                })?)
            }
            SeekFrom::End(_) => None,
        };
        if let Some(n) = target.and_then(|n| n.checked_sub(self.start))
            && n <= self.window.get_ref().len() as u64
        {
            self.window.set_position(n);
            return self.position();
        }
        self.drain()?;
        self.start = self.inner.seek(from)?;
        Ok(self.start)
    }

    fn stream_position(&mut self) -> io::Result<u64> {
        self.healthy()?;
        self.position()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn cursor_matches_for_backpatch_holes_and_bypass_boundary() -> io::Result<()> {
        use std::io::Read;
        // The wrapped sink is a regular file. Unlike Cursor<Vec<_>>, empty writes
        // past EOF do not extend its length.
        let mut reference = tempfile::tempfile()?;
        let mut actual = tempfile::tempfile()?;
        for file in [&mut reference, &mut actual] {
            file.write_all(&[19; 30])?;
            file.seek(SeekFrom::Start(4))?;
        }
        let mut output = ZipOutput::new(actual)?;
        let mut seed = 127u64;
        for i in 0..300 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            // Exact-capacity direct writes at the beginning of a dirty window and
            // end-relative seeks after a header patch must not overwrite old bytes.
            let seek = match i % 5 {
                0 => SeekFrom::Start((seed >> 12) % 100_000),
                1 => SeekFrom::Current(0),
                2 => SeekFrom::End(7),
                3 => SeekFrom::Current(-3),
                _ => SeekFrom::Current(1),
            };
            assert_eq!(
                output.seek(seek)?,
                reference.seek(seek)?,
                "seek {i}, {seek:?}"
            );
            let len = [19, CAPACITY, 4, CAPACITY + 1, CAPACITY - 1, 0, 7][i % 7];
            let buf = vec![seed as u8; len];
            output.write_all(&buf)?;
            reference.write_all(&buf)?;
            assert_eq!(output.stream_position()?, reference.stream_position()?);
            if i % 17 == 0 {
                output.flush()?;
            }
        }
        let dirty_start = output.seek(SeekFrom::End(0))?;
        output.write_all(b"old data")?;
        output.seek(SeekFrom::Start(dirty_start))?;
        output.write_all(&vec![0x5C; CAPACITY])?;
        reference.seek(SeekFrom::End(0))?;
        reference.write_all(&vec![0x5C; CAPACITY])?;
        output.flush()?;
        output.inner.rewind()?;
        reference.rewind()?;
        let (mut a, mut b) = (Vec::new(), Vec::new());
        output.inner.read_to_end(&mut a)?;
        reference.read_to_end(&mut b)?;
        assert_eq!(a, b);
        Ok(())
    }

    struct Fault {
        store: Cursor<Vec<u8>>,
        partial: Rc<Cell<bool>>,
        calls: Rc<Cell<usize>>,
    }
    impl Write for Fault {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.calls.set(self.calls.get() + 1);
            if self.partial.get() {
                if self.calls.get() == 1 {
                    return self.store.write(&data[..2.min(data.len())]);
                }
                return Err(io::Error::other("injected final flush error"));
            }
            self.store.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Fault {
        fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
            self.store.seek(p)
        }
    }
    #[test]
    fn partial_window_error_is_returned_and_not_retried() {
        let calls = Rc::new(Cell::new(0));
        let mut output = ZipOutput::new(Fault {
            store: Cursor::default(),
            partial: Rc::new(Cell::new(true)),
            calls: calls.clone(),
        })
        .unwrap();
        output.write_all(b"buffered").unwrap();
        assert_eq!(calls.get(), 0);
        assert!(output.flush().unwrap_err().to_string().contains("injected"));
        assert!(output.flush().is_err());
        assert!(output.seek(SeekFrom::Start(0)).is_err());
        drop(output);
        assert_eq!(calls.get(), 2);
    }
}
