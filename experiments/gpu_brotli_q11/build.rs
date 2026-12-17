// Builds cuda/g2.cu into a cubin with nvcc (build_cubin.bat sets up MSVC for it) and embeds it.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("g2.cubin");
    println!("cargo:rerun-if-changed=cuda");
    println!("cargo:rerun-if-changed=build_cubin.bat");
    println!("cargo:rerun-if-env-changed=G2_NVCC_FLAGS");
    let bat = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("build_cubin.bat");
    let st = Command::new("cmd")
        .arg("/c")
        .arg(&bat)
        .arg(&out)
        .status()
        .expect("cmd /c build_cubin.bat");
    assert!(st.success(), "nvcc failed");
}
