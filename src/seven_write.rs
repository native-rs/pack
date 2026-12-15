//! Select bounded LZMA2 parallelism without splitting a useful sliding dictionary.
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};

use sevenz_rust2::encoder_options::Lzma2Options;

use crate::{check_cancelled, invalid};

const LEVEL: u32 = 1;
const DICTIONARY: usize = 1024 * 1024;
const CHUNK: u64 = 4 * 1024 * 1024;
const SHINGLE: usize = size_of::<u64>();
const STRIDE: usize = 4;
const IO_CHUNK: usize = 64 * 1024;

pub(super) fn options(
    file: &mut File,
    len: u64,
    workers: usize,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Option<Lzma2Options>> {
    if workers < 2 || len < CHUNK * 2 {
        return Ok(None);
    }
    let chunks = len.div_ceil(CHUNK);
    let threads = workers.min(4).min(chunks.try_into().unwrap_or(4));
    let single_stream = shares_dictionary(file, len, cancelled)?;
    file.rewind()?;
    if single_stream {
        return Ok(None);
    }
    // One file at a time; each worker receives at most a fixed-size chunk.
    // No other Pack worker batch is alive while this stream is compressed.
    let mut options = Lzma2Options::from_level_mt(LEVEL, threads as u32, CHUNK);
    options.set_dictionary_size(DICTIONARY as u32);
    Ok(Some(options))
}

fn read_window(
    file: &mut File,
    offset: u64,
    bytes: &mut [u8],
    cancelled: &impl Fn() -> bool,
) -> io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    for chunk in bytes.chunks_mut(IO_CHUNK) {
        check_cancelled(cancelled)?;
        file.read_exact(chunk).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                invalid("Исходный файл изменился")
            } else {
                error
            }
        })?;
    }
    Ok(())
}

fn shares_dictionary(file: &mut File, len: u64, cancelled: &impl Fn() -> bool) -> io::Result<bool> {
    let mut before = vec![0; DICTIONARY];
    let mut after = vec![0; DICTIONARY];
    let mut shingles = HashSet::with_capacity(DICTIONARY / STRIDE);

    // Every independent chunk drops the preceding dictionary. Search for shared
    // byte sequences in the full dictionary-width windows around *each* reset.
    // Sample one 8-byte shingle every 4 bytes before the reset, and check every
    // alignment after it. This detects unaligned matches of 11+ bytes within
    // those windows without a second LZMA2 encode or memory proportional to len.
    // This is a conservative signal, not a byte-for-byte size guarantee.
    let mut boundary = CHUNK;
    while boundary < len {
        let after_len = (len - boundary).min(DICTIONARY as u64) as usize;
        if after_len < SHINGLE {
            break;
        }
        let after = &mut after[..after_len];
        read_window(file, boundary - DICTIONARY as u64, &mut before, cancelled)?;
        read_window(file, boundary, after, cancelled)?;
        shingles.clear();
        for (i, bytes) in before.windows(SHINGLE).step_by(STRIDE).enumerate() {
            if i.is_multiple_of(IO_CHUNK / STRIDE) {
                check_cancelled(cancelled)?;
            }
            shingles.insert(u64::from_ne_bytes(bytes.try_into().unwrap()));
        }
        for (i, bytes) in after.windows(SHINGLE).enumerate() {
            if i.is_multiple_of(IO_CHUNK) {
                check_cancelled(cancelled)?;
            }
            if shingles.contains(&u64::from_ne_bytes(bytes.try_into().unwrap())) {
                return Ok(true);
            }
        }
        boundary = boundary.saturating_add(CHUNK);
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, io::Write};

    fn fixture(len: usize) -> io::Result<File> {
        let mut file = tempfile::tempfile()?;
        let mut state = 0xa82d_f13b_9c03_b34e_u64;
        let mut bytes = [0; IO_CHUNK];
        for count in (0..len).step_by(IO_CHUNK) {
            for word in bytes.as_chunks_mut::<8>().0 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                word.copy_from_slice(&state.to_le_bytes());
            }
            file.write_all(&bytes[..(len - count).min(IO_CHUNK)])?;
        }
        Ok(file)
    }

    #[test]
    fn unrelated_boundaries_can_use_parallel_encoding() -> io::Result<()> {
        let len = (2 * CHUNK) as usize;
        assert!(!shares_dictionary(&mut fixture(len)?, len as u64, &|| {
            false
        })?);
        Ok(())
    }

    #[test]
    fn unaligned_shared_dictionary_at_later_boundary_stays_serial() -> io::Result<()> {
        let len = (2 * CHUNK) as usize + DICTIONARY;
        let mut file = fixture(len)?;
        let mut same = [0; 257];
        file.seek(SeekFrom::Start(2 * CHUNK - 51_033))?;
        file.read_exact(&mut same)?;
        file.seek(SeekFrom::Start(2 * CHUNK + 93))?;
        file.write_all(&same)?;
        assert!(shares_dictionary(&mut file, len as u64, &|| false)?);
        Ok(())
    }

    #[test]
    fn scanning_checks_cancellation_and_does_not_buffer_the_whole_file() -> io::Result<()> {
        let len = (2 * CHUNK) as usize;
        let mut file = fixture(len)?;
        let checks = Cell::new(0);
        let error = shares_dictionary(&mut file, len as u64, &|| {
            let count = checks.get() + 1;
            checks.set(count);
            count >= 5
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert!(file.stream_position()? < CHUNK);
        Ok(())
    }
}
