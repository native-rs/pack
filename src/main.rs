use std::{env, io, path::PathBuf, process::ExitCode};

use native_pack::{Format, create, extract, list};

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
            for entry in list(archive)? {
                if entry.is_dir {
                    println!("       —  {}", entry.name);
                } else {
                    println!("{:>8}  {}", entry.size, entry.name);
                }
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

fn help() -> &'static str {
    "native-pack list <архив.zip>\nnative-pack extract <архив.zip> <новая папка>\nnative-pack create <новый.zip> <файл или папка>…"
}

fn usage() -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::InvalidInput, help()))
}
