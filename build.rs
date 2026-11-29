use std::fmt::Write;
use std::path::Path;

fn main() {
    glib_build_tools::compile_resources(
        &["data"],
        "data/portablr.gresource.xml",
        "portablr.gresource",
    );
    embed_translations();
    embed_catalog_snapshot();
}

/// Embeds a gzip-compressed copy of the catalog when
/// `PORTABLR_CATALOG_SNAPSHOT` points to one (release builds do this), so the
/// first start without a network connection still shows apps.
fn embed_catalog_snapshot() {
    println!("cargo:rerun-if-env-changed=PORTABLR_CATALOG_SNAPSHOT");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("catalog_snapshot.rs");
    let code = match std::env::var("PORTABLR_CATALOG_SNAPSHOT") {
        Ok(file) if Path::new(&file).is_file() => {
            println!("cargo:rerun-if-changed={file}");
            format!("pub static SNAPSHOT: Option<&[u8]> = Some(include_bytes!({file:?}));\n")
        }
        _ => "pub static SNAPSHOT: Option<&[u8]> = None;\n".to_owned(),
    };
    std::fs::write(out, code).unwrap();
}

/// Embeds every `i18n/<code>.json` file into the binary, so the AppImage needs
/// no locale files on disk.
fn embed_translations() {
    println!("cargo:rerun-if-changed=i18n");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let dir = Path::new(&manifest).join("i18n");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p: &std::path::PathBuf| p.extension().is_some_and(|e| e == "json"));
    files.sort();
    let mut code = String::from("pub static TRANSLATIONS: &[(&str, &str)] = &[\n");
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        let language = file.file_stem().unwrap().to_string_lossy();
        writeln!(
            code,
            "    ({language:?}, include_str!({:?})),",
            file.display().to_string()
        )
        .unwrap();
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("translations.rs");
    std::fs::write(out, code).unwrap();
}
