//! One large member: bounded LZMA2 parallelism, and no compression for packed data.
use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

use flate2::{Compression, write::DeflateEncoder};
use sevenz_rust2::encoder_options::Lzma2Options;

const LEVEL: u32 = 1;
const DICTIONARY: u32 = 1024 * 1024;
const CHUNK: u64 = 4 * 1024 * 1024;

/// Independent chunks for a member of at least two chunks, `None` for a smaller one.
/// Each worker holds one chunk, and no other Pack worker is alive during this stream.
pub(super) fn options(len: u64, workers: usize) -> Option<Lzma2Options> {
    if workers < 2 || len < CHUNK * 2 {
        return None;
    }
    let chunks = usize::try_from(len.div_ceil(CHUNK)).unwrap_or(workers);
    let mut options = Lzma2Options::from_level_mt(LEVEL, workers.min(chunks) as u32, CHUNK);
    options.set_dictionary_size(DICTIONARY);
    Some(options)
}

const SAMPLES: u64 = 16;
const SAMPLE: usize = 32 * 1024;

/// Whether a member of at least two chunks is already packed: video, an archive, encrypted
/// data. Evenly spaced samples that DEFLATE shrinks by under 2 % mean compressing the whole
/// member would only cost time. With `far`, LZMA2 would also find a repeat DEFLATE cannot
/// see, so a window of the dictionary size must not repeat any of its bytes either.
/// Leaves `file` at its start.
pub(super) fn packed(file: &mut File, len: u64, far: bool) -> io::Result<bool> {
    if len < CHUNK * 2 {
        return Ok(false);
    }
    let mut sample = vec![0; SAMPLE];
    let mut out = DeflateEncoder::new(Vec::new(), Compression::fast());
    for index in 0..SAMPLES {
        file.seek(SeekFrom::Start(
            (len - SAMPLE as u64) / (SAMPLES - 1) * index,
        ))?;
        file.read_exact(&mut sample)?;
        out.write_all(&sample)?;
    }
    let mut packed = out.finish()?.len() as u64 * 100 >= SAMPLES * SAMPLE as u64 * 98;
    if packed && far {
        let mut window = vec![0; DICTIONARY as usize];
        for index in 0..WINDOWS {
            file.seek(SeekFrom::Start(
                (len - DICTIONARY as u64) / (WINDOWS - 1) * index,
            ))?;
            file.read_exact(&mut window)?;
            if repeats(&window) {
                packed = false;
                break;
            }
        }
    }
    file.rewind()?;
    Ok(packed)
}

const WINDOWS: u64 = 4;
const SHINGLE: usize = size_of::<u64>();
const STRIDE: usize = 4;

/// Whether at least 2 % of the second half of `window` repeats the first half: one 8-byte
/// shingle of every 4 in the first half is looked up at every offset of the second. Less
/// than that is padding between packed members, not a repeat worth compressing for.
fn repeats(window: &[u8]) -> bool {
    let (before, after) = window.split_at(window.len() / 2);
    let word = |bytes: &[u8]| u64::from_ne_bytes(bytes.try_into().unwrap());
    let seen: HashSet<u64> = before.windows(SHINGLE).step_by(STRIDE).map(word).collect();
    let found = after
        .windows(SHINGLE)
        .filter(|bytes| seen.contains(&word(bytes)))
        .count();
    found * 50 >= after.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_members_of_two_chunks_or_more_are_split() {
        assert!(options(CHUNK * 2 - 1, 8).is_none());
        assert!(options(CHUNK * 2, 1).is_none());
        assert!(options(CHUNK * 2, 8).is_some());
    }

    #[test]
    fn only_data_that_does_not_shrink_counts_as_packed() -> io::Result<()> {
        let len = CHUNK as usize * 2;
        let mut noise = tempfile::tempfile()?;
        let mut state = 0xa82d_f13b_9c03_b34e_u64;
        let mut bytes = vec![0; len];
        for word in bytes.as_chunks_mut::<8>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            word.copy_from_slice(&state.to_le_bytes());
        }
        noise.write_all(&bytes)?;
        for far in [false, true] {
            assert!(packed(&mut noise, len as u64, far)?);
            assert_eq!(noise.stream_position()?, 0);
            assert!(!packed(&mut noise, len as u64 - 1, far)?);
        }

        // A TAR of packed files: zero padding repeats, but it is under 2 % of the data.
        let mut padded = tempfile::tempfile()?;
        let mut archive = bytes.clone();
        for member in archive.chunks_mut(256 * 1024) {
            member[..512].fill(0);
        }
        padded.write_all(&archive)?;
        assert!(packed(&mut padded, len as u64, true)?);

        // The same 128 KiB of noise over and over: DEFLATE sees nothing, LZMA2 does.
        let mut records = tempfile::tempfile()?;
        for _ in 0..len / (128 * 1024) {
            records.write_all(&bytes[..128 * 1024])?;
        }
        assert!(packed(&mut records, len as u64, false)?);
        assert!(!packed(&mut records, len as u64, true)?);
        assert_eq!(records.stream_position()?, 0);

        let mut text = tempfile::tempfile()?;
        text.write_all(&b"native. Pack ".repeat(len / 13 + 1)[..len])?;
        assert!(!packed(&mut text, len as u64, true)?);
        Ok(())
    }
}
