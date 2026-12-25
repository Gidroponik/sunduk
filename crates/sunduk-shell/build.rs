fn main() {
    println!("cargo:rerun-if-changed=menu.rc");
    println!("cargo:rerun-if-changed=icons");
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = version.split(['.', '-']).take(3).collect::<Vec<_>>().join(",");
    embed_resource::compile(
        "menu.rc",
        [format!("APP_VERSION=\"{version}\""), format!("APP_VERSION_NUMBERS={numbers},0")],
    )
    .manifest_required()
    .unwrap();
}
