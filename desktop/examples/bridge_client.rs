#[cfg(windows)]
#[expect(
    clippy::zombie_processes,
    reason = "The Windows desktop harness takes ownership by PID and closes Pack after verifying extraction"
)]
fn main() {
    use native_contracts::{
        Action,
        runtime::{request, start_archive},
    };
    let mut args = std::env::args_os().skip(1);
    let exe = std::path::PathBuf::from(args.next().unwrap());
    let archive = args.next().unwrap().into_string().unwrap();
    let req = request("native.path", Action::OpenArchive { archive }).unwrap();
    let child = start_archive(&exe, &req).expect("Pack must acknowledge request");
    println!("{}", child.id());
}
#[cfg(not(windows))]
fn main() {}
