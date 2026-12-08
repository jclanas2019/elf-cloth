//! Compiles ../../proto/elf_cloth.proto with protox (pure Rust: no `protoc` needed) and prost.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto");
    println!("cargo:rerun-if-changed={dir}/elf_cloth.proto");
    let descriptors = protox::compile(["elf_cloth.proto"], [dir])?;
    prost_build::Config::new().compile_fds(descriptors)?;
    Ok(())
}
