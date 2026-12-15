use std::{env, fs, path::PathBuf};

#[path = "src/payload.rs"]
mod payload;

fn main() {
    for file in [
        "../../packaging/sirius.ico",
        "setup.manifest",
        "setup.rc",
        "src/payload.rs",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    embed_resource::compile("setup.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
    println!("cargo:rerun-if-env-changed=SIRIUS_BUNDLE");
    let mut manifest = String::from("&[\n");
    if let Some(bundle) = env::var_os("SIRIUS_BUNDLE") {
        let bundle = PathBuf::from(bundle);
        assert!(
            bundle.is_absolute(),
            "SIRIUS_BUNDLE must be an absolute staging directory"
        );
        println!("cargo:rerun-if-changed={}", bundle.display());
        let modern = payload::MODERN
            .iter()
            .any(|name| bundle.join(name).exists());
        for name in payload::names() {
            let path = bundle.join(name);
            if !modern && payload::MODERN.contains(&name) {
                continue;
            }
            assert!(
                path.symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0),
                "missing, linked or empty payload: {}",
                path.display()
            );
            println!("cargo:rerun-if-changed={}", path.display());
            manifest.push_str(&format!("({name:?},include_bytes!({path:?}) as &[u8]),\n"));
        }
    }
    manifest.push(']');
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("bundle.rs"),
        manifest,
    )
    .unwrap();
}
