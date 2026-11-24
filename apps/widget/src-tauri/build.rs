fn main() {
    let windows_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows_msvc {
        // The app manifest (Common Controls v6, which Tauri needs) goes in
        // through the linker rather than tauri-build's resource file, so every
        // binary gets it: test harnesses too. Without it they die before main
        // with STATUS_ENTRYPOINT_NOT_FOUND. Tauri's own workspace does the same
        // for its tests (tauri/build.rs, `embed_manifest_for_tests`).
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("windows-app-manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
        let windows = tauri_build::WindowsAttributes::new_without_app_manifest();
        tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
            .expect("failed to run tauri-build");
    } else {
        tauri_build::build();
    }
    // The apple-vision crate links Swift, and the Swift UI/Vision runtime is
    // referenced as @rpath/libswift_Concurrency.dylib at link time. Without an
    // LC_RPATH the binary dies at launch with "Library not loaded:
    // @rpath/libswift_Concurrency.dylib … no LC_RPATH's found". /usr/lib/swift
    // is the Apple-sanctioned location macOS resolves from its dyld shared
    // cache (same path every other libswift* reference resolves from).
    //
    // This is emitted for BIN and TEST targets (the test harness is its own
    // target and would otherwise still need DYLD_LIBRARY_PATH, which loads the
    // Xcode toolchain's second copy of libswift_Concurrency and triggers the
    // noisy "Class SwiftNativeNSObject is implemented in both …" warning).
    #[cfg(target_os = "macos")]
    {
        // rustc-link-arg (no suffix) covers every target, including the lib
        // unit-test harness, so DYLD_LIBRARY_PATH is never needed.
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
