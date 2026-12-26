fn main() {
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    // The same label the desktop program shows.
    let manifest = include_str!("../../Cargo.toml");
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("display-version = "))
        .expect("workspace display-version")
        .trim_matches('"');
    println!("cargo:rustc-env=PF_DISPLAY_VERSION={version}");
}
