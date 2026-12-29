/// Wintun's license, for the notices page, from the driver archive the package
/// carries (`PROXYFILTER_WINTUN_LICENSE`). Empty in a build without it.
fn wintun_license() {
    println!("cargo:rerun-if-env-changed=PROXYFILTER_WINTUN_LICENSE");
    let text = std::env::var_os("PROXYFILTER_WINTUN_LICENSE").map_or_else(String::new, |path| {
        let path = std::path::PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        std::fs::read_to_string(&path).expect("read the Wintun license")
    });
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("wintun_license.txt"), text).expect("write wintun_license.txt");
}

fn main() {
    wintun_license();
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
