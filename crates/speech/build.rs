//! macOS only (ADR-0010): lets the speech crate's test binaries (they link FFmpeg through the engine) find the FFmpeg dylibs, whose install
//! names are `@rpath/lib<name>.<major>.dylib`. Dev builds and tests (not the release profile) get
//! an rpath to `FFMPEG_LIBS_DIR` (set by `pnpm setup:ffmpeg`) or `<repo>/.ffmpeg/lib`; an rpath
//! rather than `DYLD_LIBRARY_PATH`, which System Integrity Protection strips whenever `/bin/sh`
//! runs. The app's own rpaths are in `src-tauri/build.rs`. Nothing is emitted for other targets,
//! so Windows builds are unchanged.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    println!("cargo:rerun-if-env-changed=FFMPEG_LIBS_DIR");
    if std::env::var("PROFILE").as_deref() != Ok("release") {
        let dir = std::env::var("FFMPEG_LIBS_DIR").unwrap_or_else(|_| {
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../.ffmpeg/lib").to_owned()
        });
        println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
    }
}
