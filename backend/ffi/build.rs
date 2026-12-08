//! Regenerates the C header `include/elf_cloth.h` from the Rust API with cbindgen.
fn main() {
    println!("cargo:rerun-if-changed=src/lib.rs");
    println!("cargo:rerun-if-changed=cbindgen.toml");
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let config = cbindgen::Config::from_file(format!("{dir}/cbindgen.toml")).expect("cbindgen.toml");
    match cbindgen::Builder::new().with_crate(&dir).with_config(config).generate() {
        Ok(bindings) => {
            bindings.write_to_file(format!("{dir}/include/elf_cloth.h"));
        }
        // never break the library build because of the header: the committed one stays
        Err(e) => println!("cargo:warning=cbindgen could not regenerate include/elf_cloth.h: {e}"),
    }
}
