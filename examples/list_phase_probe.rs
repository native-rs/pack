//! QA-only instrumentation of `native_pack list`; not compiled into Pack.
use std::{
    env,
    hint::black_box,
    io::{self, BufWriter, IsTerminal, Write},
    path::Path,
    time::Instant,
};

use native_pack::{Entry, list};

#[derive(Clone, Copy)]
struct Sample {
    wall: Instant,
    cpu: Option<f64>,
}
impl Sample {
    fn start() -> Self {
        Self {
            wall: Instant::now(),
            cpu: cpu_ms(),
        }
    }
    fn finish(self) -> (f64, Option<f64>) {
        let wall = self.wall.elapsed().as_secs_f64() * 1_000.0;
        let cpu = cpu_ms().zip(self.cpu).map(|(end, start)| end - start);
        (wall, cpu)
    }
}

#[cfg(windows)]
fn cpu_ms() -> Option<f64> {
    use std::ffi::c_void;
    #[derive(Default)]
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    impl FileTime {
        fn ticks(&self) -> u64 {
            (u64::from(self.high) << 32) | u64::from(self.low)
        }
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let (mut birth, mut exit, mut kernel, mut user) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    // The pseudo-handle needs no CloseHandle; all FILETIMEs are distinct writable values.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut birth,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    (ok != 0).then(|| (kernel.ticks() + user.ticks()) as f64 / 10_000.0)
}
#[cfg(not(windows))]
fn cpu_ms() -> Option<f64> {
    None // Linux local runs check byte/exit parity only; no claimed Windows CPU measurement.
}

fn legacy(entries: &[Entry]) {
    // Exact 0.3.1 list output branch, including `println!` behavior on the terminal.
    for entry in entries {
        if entry.is_dir {
            println!("       —  {}", entry.name);
        } else {
            println!("{:>8}  {}", entry.size, entry.name);
        }
    }
}
fn rows(entries: &[Entry], mut out: impl Write) -> io::Result<()> {
    for entry in entries {
        if entry.is_dir {
            writeln!(out, "       —  {}", entry.name)?;
        } else {
            writeln!(out, "{:>8}  {}", entry.size, entry.name)?;
        }
    }
    out.flush()
}
#[derive(Default)]
struct CountSink {
    bytes: usize,
    calls: usize,
}
impl Write for CountSink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = black_box(data).len();
        self.bytes += n;
        self.calls += 1;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn pipe_result(result: io::Result<()>) {
    // Keep the 0.3.1 nonzero panic behavior for the controlled reader-close test.
    // The QA prototype does not silently succeed on BrokenPipe or alter shipping CLI policy.
    if let Err(error) = result {
        panic!("failed printing to stdout: {error}");
    }
}
fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = args.next().and_then(|arg| arg.into_string().ok());
    let file = args.next();
    let (Some(mode), Some(file), None) = (mode.as_deref(), file, args.next()) else {
        return Err(io::Error::other("list_phase_probe MODE ARCHIVE"));
    };
    if !matches!(mode, "parse" | "format" | "legacy" | "locked" | "buffered") {
        return Err(io::Error::other("unknown list probe mode"));
    }
    let input = Sample::start();
    let entries = list(Path::new(&file))?;
    let (parse_wall, parse_cpu) = input.finish();
    black_box(&entries);
    let mut sink = CountSink::default();
    let output = Sample::start();
    match mode {
        "parse" => {}
        "format" => rows(&entries, &mut sink)?,
        "legacy" => legacy(&entries),
        "locked" => pipe_result(rows(&entries, io::stdout().lock())),
        "buffered" => {
            let stdout = io::stdout();
            if stdout.is_terminal() {
                legacy(&entries);
            } else {
                // Explicit flush inside rows() means delayed errors are observed before exit.
                pipe_result(rows(
                    &entries,
                    BufWriter::with_capacity(64 * 1024, stdout.lock()),
                ));
            }
        }
        _ => unreachable!(),
    }
    let phase = (mode != "parse").then(|| output.finish());
    let render = |n: Option<f64>| match n {
        Some(x) => format!("{x:.6}"),
        None => "null".into(),
    };
    eprintln!(
        "{{\"entries\":{},\"parse_wall_ms\":{parse_wall:.6},\"parse_cpu_ms\":{},\
         \"phase_wall_ms\":{},\"phase_cpu_ms\":{},\"format_bytes\":{},\"format_write_calls\":{}}}",
        entries.len(),
        render(parse_cpu),
        render(phase.map(|p| p.0)),
        render(phase.and_then(|p| p.1)),
        sink.bytes,
        sink.calls,
    );
    Ok(())
}
