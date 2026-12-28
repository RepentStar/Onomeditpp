fn main() {
    println!("cargo:rerun-if-changed=assets/onomedit.rc");
    println!("cargo:rerun-if-changed=assets/onomedit.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let version = env!("CARGO_PKG_VERSION");
    let parts: Vec<_> = version
        .split('.')
        .map(|part| {
            part.parse::<u16>()
                .expect("invalid Windows version component")
        })
        .collect();
    assert_eq!(parts.len(), 3, "expected a major.minor.patch version");
    let template = include_str!("assets/onomedit.rc")
        .replace("@VERSION@", version)
        .replace("@NUMBERS@", &version.replace('.', ","))
        .replace("@ROOT@", &env!("CARGO_MANIFEST_DIR").replace('\\', "/"));
    // embed-resource derives the output filename from the input stem.
    for (bin, description) in [
        ("onomedit", "Onomedit (CLI and GUI)"),
        ("onomedit-cli", "Onomedit (CLI only)"),
        ("onomedit-gui", "Onomedit (GUI only)"),
    ] {
        let path = out.join(format!("{bin}.rc"));
        let resource = template
            .replace("@BIN@", bin)
            .replace("@DESCRIPTION@", description);
        std::fs::write(&path, resource).expect("failed to write Windows resources");
        embed_resource::compile_for(path, [bin], embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed Windows resources");
    }
}
