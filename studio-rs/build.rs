// Import libraries the self-contained gnullvm kit lacks (made by tools/mkimplib.py) live in lib/.
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-search=native={dir}/lib");
    println!("cargo:rerun-if-changed=lib");
}
