fn main() {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("xcrun")
            .args(["--find", "clang"])
            .output()
        {
            let clang_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if let Some(toolchain_bin) = std::path::Path::new(&clang_path).parent() {
                let lib_dir = toolchain_bin.parent().unwrap().join("lib/clang");
                if let Ok(entries) = std::fs::read_dir(lib_dir) {
                    for entry in entries.flatten() {
                        let darwin_lib = entry.path().join("lib/darwin");
                        if darwin_lib.exists() {
                            println!("cargo:rustc-link-search=native={}", darwin_lib.display());
                            println!("cargo:rustc-link-lib=static=clang_rt.osx");
                        }
                    }
                }
            }
        }
    }
}
