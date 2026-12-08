// macOS records a dylib's install name in every program linked against it. By
// default that is the absolute build path (target/.../deps/libifcnext.dylib),
// which does not exist on the user's machine; `@rpath/` makes programs find the
// library through their own rpath (`-Wl,-rpath,<dir>`) like on Linux.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libifcnext.dylib");
    }
}
