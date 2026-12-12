use native_fs::{scan, sort_by_name};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let directory = PathBuf::from(args.next().ok_or("pass a fixture directory")?);
    let count = args
        .next()
        .map(|value| value.to_string_lossy().parse::<usize>())
        .transpose()?
        .unwrap_or(20);
    println!("run,items,first_batch_ms,scan_ms,sort_ms");
    for iteration in 1..=count {
        let started = Instant::now();
        let mut rows = Vec::new();
        let mut first = None;
        let items = scan(
            &directory,
            512,
            || false,
            |batch| {
                first.get_or_insert_with(|| started.elapsed());
                rows.extend(batch);
            },
        )?;
        let scan_time = started.elapsed();
        let started = Instant::now();
        sort_by_name(&mut rows);
        println!(
            "{iteration},{items},{},{:.3},{:.3}",
            first
                .map(|time| format!("{:.3}", time.as_secs_f64() * 1000.))
                .unwrap_or_default(),
            scan_time.as_secs_f64() * 1000.,
            started.elapsed().as_secs_f64() * 1000.
        );
    }
    Ok(())
}
