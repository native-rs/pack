//! QA-only SDK example copied into a pinned SDK checkout on a disposable runner.
//! Read and extract verified public Pack bytes, never execute either EXE.

use native_setup::Package;
use sha2::{Digest, Sha256};
use std::{env, fs, io, path::PathBuf};

const SHA256: &str = "e04de2a32be7d714ed7dca974d6b81cbbf81728db570108d6be4ecc074a0a5a7";
const LEN: u64 = 6_417_381;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [source, payload] = args.as_slice() else {
        return Err("expected exactly a checked setup EXE and a new scratch output folder".into());
    };
    let mut verified = fs::File::open(source)?;
    let mut sha = Sha256::new();
    if io::copy(&mut verified, &mut sha)? != LEN || format!("{:x}", sha.finalize()) != SHA256 {
        return Err("public Pack 0.3.2 size or digest differs".into());
    }
    let mut package = Package::open(source)?.ok_or("missing SDK setup footer")?;
    let m = &package.manifest;
    if package.is_uninstaller()
        || m.id != "native.pack"
        || m.version != "0.3.2"
        || m.arp != "native.Pack.Preview_is1"
        || m.exe != "Pack.exe"
        || m.dir.replace('/', "\\") != r"native\Pack Preview"
    {
        return Err("wrong SDK Pack 0.3.2 payload identity".into());
    }
    // Never refresh or overwrite an existing payload directory.
    fs::create_dir(payload)?;
    let paths = package.extract(payload, |_| {})?;
    let exe = payload.join("Pack.exe");
    if !exe.is_file() || !paths.iter().any(|file| file == "Pack.exe") {
        return Err("verified package does not contain Pack.exe".into());
    }
    let mut sha = Sha256::new();
    let count = io::copy(&mut fs::File::open(&exe)?, &mut sha)?;
    println!("Pack.exe {count} bytes SHA-256 {:x}", sha.finalize());
    Ok(())
}
