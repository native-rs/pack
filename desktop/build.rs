fn main() {
    println!("cargo:rerun-if-changed=pack.rc");
    println!("cargo:rerun-if-changed=../installer/art/pack.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("pack.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("compile Pack icon");
    }
}
