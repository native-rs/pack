//! QA-only: hold LZMA2 settings fixed while comparing outer 7z block policies.
use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, EncoderConfiguration, PreparedBlock, SourceReader,
    encoder_options::Lzma2Options, prepare_block,
};
use std::{
    env, fs,
    io::{self, BufReader, Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const MIB: u64 = 1024 * 1024;
const FILES_PER_BLOCK: usize = 128;
const MAX_INPUT: u64 = 256 * MIB;

type Job = (PathBuf, String, u64);
type Methods = Arc<Vec<EncoderConfiguration>>;

// Only the currently read file is open on the stream path. Preload is an independent
// control with a bounded per-block copy, not a shipping profile or a memory claim.
enum Input {
    Stream {
        path: PathBuf,
        handle: Option<BufReader<fs::File>>,
        remaining: u64,
        eof: bool,
    },
    Preload(Cursor<Vec<u8>>),
}
impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Stream {
                path,
                handle,
                remaining,
                eof,
            } => {
                // Match the reviewed .32 bounded read-ahead and exact EOF check.
                if buf.is_empty() || *eof {
                    return Ok(0);
                }
                let file = match &mut *handle {
                    Some(file) => file,
                    none => {
                        let ahead = if *remaining >= 64 * 1024 {
                            64 * 1024
                        } else {
                            0
                        };
                        none.insert(BufReader::with_capacity(ahead, fs::File::open(path)?))
                    }
                };
                let cap = (*remaining).max(1).min(buf.len() as u64) as usize;
                let n = loop {
                    match file.read(&mut buf[..cap]) {
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                        result => break result?,
                    }
                };
                if *remaining == 0 && n == 0 {
                    *eof = true;
                    *handle = None;
                    return Ok(0);
                }
                if *remaining == 0 || n == 0 {
                    return Err(io::Error::other("phase fixture changed"));
                }
                *remaining -= n as u64;
                Ok(n)
            }
            Self::Preload(data) => data.read(buf),
        }
    }
}

// Deterministic paths without symlinks. Allow nested input paths, but this phase
// fixture contains only nonempty files. Real CLI checks separately verify empties.
fn jobs(root: &Path) -> io::Result<Vec<Job>> {
    let mut result = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    let parent = root
        .parent()
        .ok_or_else(|| io::Error::other("need rooted fixture"))?;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_dir() {
                dirs.push(path);
            } else if ty.is_file() {
                let name = path
                    .strip_prefix(parent)
                    .expect("owned fixture path")
                    .to_str()
                    .ok_or_else(|| io::Error::other("fixture names need Unicode"))?
                    .replace('\\', "/");
                let len = entry.metadata()?.len();
                if len == 0 || result.len() >= 16_384 {
                    return Err(io::Error::other("empty or excessive phase fixture"));
                }
                result.push((path, name, len));
            } else {
                return Err(io::Error::other("non-file in phase fixture"));
            }
        }
    }
    result.sort_unstable_by(|a, b| a.1.cmp(&b.1));
    Ok(result)
}

fn prepare(
    block: &[Job],
    methods: Methods,
    preload: bool,
) -> io::Result<(PreparedBlock, Duration, Duration)> {
    let t = Instant::now();
    let mut entries = Vec::with_capacity(block.len());
    let mut data = Vec::with_capacity(block.len());
    for (path, name, len) in block {
        entries.push(ArchiveEntry::new_file(name));
        let input = if preload {
            let mut bytes = Vec::with_capacity(*len as usize);
            fs::File::open(path)?
                .take(len + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 != *len {
                return Err(io::Error::other("phase fixture changed"));
            }
            Input::Preload(Cursor::new(bytes))
        } else {
            Input::Stream {
                path: path.clone(),
                handle: None,
                remaining: *len,
                eof: false,
            }
        };
        data.push(SourceReader::new(input));
    }
    let input = t.elapsed();
    let encode = Instant::now();
    let prepared = prepare_block(methods, entries, data).map_err(io::Error::other)?;
    Ok((prepared, input, encode.elapsed()))
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [root, archive, block, workers, feed] = args.as_slice() else {
        return Err(io::Error::other(
            "ROOT OUT.7z BLOCK_MiB WORKERS stream|preload",
        ));
    };
    let root = fs::canonicalize(root)?;
    let block = block
        .to_str()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| [4, 16].contains(v))
        .ok_or_else(|| io::Error::other("block MiB must be 4 or 16"))?
        * MIB;
    let workers = workers
        .to_str()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| [1, 2, 4].contains(v))
        .ok_or_else(|| io::Error::other("workers must be 1, 2, or 4"))?;
    let preload = match feed.to_str() {
        Some("stream") => false,
        Some("preload") => true,
        _ => return Err(io::Error::other("feed must be stream or preload")),
    };
    let plan_start = Instant::now();
    let items = jobs(&root)?;
    let n: u64 = items.iter().map(|x| x.2).sum();
    if n == 0 || n > MAX_INPUT || items.iter().any(|entry| entry.2 > block) {
        return Err(io::Error::other(
            "fixture outside fixed policy budget; use real CLI for large singles",
        ));
    }
    let mut groups = Vec::new();
    let mut start = 0;
    let mut size = 0;
    for (i, entry) in items.iter().enumerate() {
        if size + entry.2 > block || i - start == FILES_PER_BLOCK {
            groups.push(&items[start..i]);
            start = i;
            size = 0;
        }
        size += entry.2;
    }
    groups.push(&items[start..]);
    let plan_wall = plan_start.elapsed();
    let methods = Arc::new(vec![Lzma2Options::from_level(0).into()]); // always one codec thread per block
    let file = fs::File::create_new(archive)?;
    let mut writer = ArchiveWriter::new(file).map_err(io::Error::other)?;
    let mut input_sum = Duration::ZERO;
    let mut encode_sum = Duration::ZERO;
    let mut append = Duration::ZERO;
    let processing = Instant::now();
    for wave in groups.chunks(workers) {
        thread::scope(|scope| -> io::Result<()> {
            let tasks: Vec<_> = wave
                .iter()
                .map(|group| {
                    let m = Arc::clone(&methods);
                    scope.spawn(move || prepare(group, m, preload))
                })
                .collect();
            // Publish in input order regardless of which worker completed first.
            for task in tasks {
                let (data, input, encode) = task
                    .join()
                    .map_err(|_| io::Error::other("worker exited"))??;
                input_sum += input;
                encode_sum += encode;
                let t = Instant::now();
                writer.push_prepared_block(data).map_err(io::Error::other)?;
                append += t.elapsed();
            }
            Ok(())
        })?;
    }
    let processing_wall = processing.elapsed();
    let finish = Instant::now();
    writer.finish()?.sync_all()?;
    let finish_wall = finish.elapsed();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        concat!(
            "{{\"entries\":{},\"input_bytes\":{},\"blocks\":{},\"block_mib\":{},\"workers\":{},\"preload\":{},",
            "\"plan_ms\":{:.6},\"processing_ms\":{:.6},\"sum_worker_input_setup_ms\":{:.6},\"sum_worker_prepare_ms\":{:.6},",
            "\"append_ms\":{:.6},\"finish_sync_ms\":{:.6}}}"
        ),
        items.len(),
        n,
        groups.len(),
        block / MIB,
        workers,
        preload,
        ms(plan_wall),
        ms(processing_wall),
        ms(input_sum),
        ms(encode_sum),
        ms(append),
        ms(finish_wall)
    );
    Ok(())
}
