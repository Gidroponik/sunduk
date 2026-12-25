fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    // GPUI brings its own application manifest; this adds the icon and the version details.
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = version.split(['.', '-']).take(3).collect::<Vec<_>>().join(",");
    embed_resource::compile(
        "app.rc",
        [format!("APP_VERSION=\"{version}\""), format!("APP_VERSION_NUMBERS={numbers},0")],
    )
    .manifest_required()
    .unwrap();
}
