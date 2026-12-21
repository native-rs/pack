//! One large member: bounded LZMA2 parallelism, and no compression for packed data.
use std::{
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
/// member would only cost time. Leaves `file` at its start.
pub(super) fn packed(file: &mut File, len: u64) -> io::Result<bool> {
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
    file.rewind()?;
    Ok(out.finish()?.len() as u64 * 100 >= SAMPLES * SAMPLE as u64 * 98)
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
        assert!(packed(&mut noise, len as u64)?);
        assert_eq!(noise.stream_position()?, 0);
        assert!(!packed(&mut noise, len as u64 - 1)?);

        let mut text = tempfile::tempfile()?;
        text.write_all(&b"native. Pack ".repeat(len / 13 + 1)[..len])?;
        assert!(!packed(&mut text, len as u64)?);
        Ok(())
    }
}
