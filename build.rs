fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // GPUI runs its Windows event loop and nested view rendering on the
        // main thread. Unoptimized builds can exhaust MSVC's 1 MiB default.
        // Reserve 4 MiB for the launcher while keeping the default commit size.
        println!("cargo:rustc-link-arg-bin=multi_launcher=/STACK:4194304");
    }

    // no custom macros are passed to the resource compiler
    println!("cargo:rerun-if-changed=Resources/windows.rc");
    println!("cargo:rerun-if-changed=Resources/Green_MultiLauncher.ico");
    embed_resource::compile("Resources/windows.rc", embed_resource::NONE);
}
