use std::{
    env,
    io::{self, BufWriter, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

use native_pack::{Entry, Format, create, extract, list};

const REDIRECTED_LIST_BUFFER: usize = 64 * 1024;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let Some(command) = args.next() else {
        return usage();
    };
    let paths: Vec<PathBuf> = args.map(PathBuf::from).collect();
    match (command.to_str(), paths.as_slice()) {
        (Some("list"), [archive]) => {
            let entries = list(archive)?;
            let stdout = io::stdout();
            if stdout.is_terminal() {
                // Keep terminal output, including Windows console handling, unchanged.
                for entry in entries {
                    if entry.is_dir {
                        println!("       —  {}", entry.name);
                    } else {
                        println!("{:>8}  {}", entry.size, entry.name);
                    }
                }
            } else if let Err(error) = write_redirected_list(&entries, stdout.lock()) {
                // Match println!: a closed pipe or any other stdout failure exits nonzero.
                panic!("failed printing to stdout: {error}");
            }
        }
        (Some("extract"), [archive, destination]) => {
            let result = extract(archive, destination, || false, |_| {})?;
            println!("Извлечено файлов: {}", result.files);
        }
        (Some("create"), [destination, sources @ ..]) if !sources.is_empty() => {
            if !matches!(
                Format::from_path(destination),
                Some(Format::Zip | Format::Seven | Format::Tar | Format::TarGz)
            ) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Для нового архива укажите расширение .zip, .7z, .tar, .tar.gz или .tgz.",
                ));
            }
            let result = create(sources, destination, || false, |_| {})?;
            println!("Добавлено файлов: {}", result.files);
        }
        (Some("--help" | "-h"), []) => {
            println!("{}", help());
        }
        _ => return usage(),
    }
    Ok(())
}

fn write_redirected_list(entries: &[Entry], out: impl Write) -> io::Result<()> {
    let mut buffer = BufWriter::with_capacity(REDIRECTED_LIST_BUFFER, out);
    let result = write_list(entries, &mut buffer);
    // Flush was explicit. On failure, dropping BufWriter must not silently retry the tail.
    let _ = buffer.into_parts();
    result
}

fn write_list(entries: &[Entry], mut out: impl Write) -> io::Result<()> {
    for entry in entries {
        if entry.is_dir {
            writeln!(out, "       —  {}", entry.name)?;
        } else {
            writeln!(out, "{:>8}  {}", entry.size, entry.name)?;
        }
    }
    out.flush()
}

fn help() -> &'static str {
    "native-pack list <архив.zip>\nnative-pack extract <архив.zip> <новая папка>\nnative-pack create <новый.zip> <файл или папка>…"
}

fn usage() -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::InvalidInput, help()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Sink {
        bytes: Vec<u8>,
        writes: usize,
        flushes: usize,
        write_error: Option<io::ErrorKind>,
        flush_error: Option<io::ErrorKind>,
    }

    impl Write for Sink {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.writes += 1;
            if let Some(kind) = self.write_error {
                return Err(io::Error::new(kind, "injected write failure"));
            }
            self.bytes.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            match self.flush_error {
                Some(kind) => Err(io::Error::new(kind, "injected flush failure")),
                None => Ok(()),
            }
        }
    }

    #[test]
    fn redirected_list_preserves_bytes_and_order_and_flushes() {
        let entries = [
            Entry {
                name: "каталог/".into(),
                size: 15,
                is_dir: true,
            },
            Entry {
                name: "資料.txt".into(),
                size: u64::MAX,
                is_dir: false,
            },
            Entry {
                name: "каталог/пустой".into(),
                size: 0,
                is_dir: false,
            },
        ];
        let mut sink = Sink::default();
        write_redirected_list(&entries, &mut sink).unwrap();
        assert_eq!(
            sink.bytes,
            "       —  каталог/\n18446744073709551615  資料.txt\n       0  каталог/пустой\n"
                .as_bytes()
        );
        assert_eq!((sink.writes, sink.flushes), (1, 1));
    }

    #[test]
    fn redirected_list_returns_a_draining_pipe_error_without_retrying() {
        let mut sink = Sink {
            write_error: Some(io::ErrorKind::BrokenPipe),
            ..Sink::default()
        };
        let entries = [Entry {
            name: "file.txt".into(),
            size: 1,
            is_dir: false,
        }];
        let error = write_redirected_list(&entries, &mut sink).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(error.to_string(), "injected write failure");
        assert_eq!((sink.writes, sink.flushes), (1, 0));
    }

    #[test]
    fn redirected_list_returns_non_pipe_flush_error() {
        let mut sink = Sink {
            flush_error: Some(io::ErrorKind::PermissionDenied),
            ..Sink::default()
        };
        let entries = [Entry {
            name: "file.txt".into(),
            size: 1,
            is_dir: false,
        }];
        let error = write_redirected_list(&entries, &mut sink).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(error.to_string(), "injected flush failure");
        assert_eq!((sink.writes, sink.flushes), (1, 1));
        assert_eq!(sink.bytes, b"       1  file.txt\n");
    }
}
