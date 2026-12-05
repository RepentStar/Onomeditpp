fn main() {
    println!("cargo:rerun-if-changed=assets/onomedit.rc");
    println!("cargo:rerun-if-changed=assets/onomedit.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    embed_resource::compile_for(
        "assets/onomedit.rc",
        ["onomedit", "onomedit-cli", "onomedit-gui"],
        embed_resource::NONE,
    )
    .manifest_required()
    .expect("failed to embed the Onomedit executable icon");
}
