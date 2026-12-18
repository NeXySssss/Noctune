fn main() {
    println!("cargo:rerun-if-changed=src/macos_media.m");
    #[cfg(target_os = "macos")]
    {
        cc::Build::new()
            .file("src/macos_media.m")
            .flag("-fobjc-arc")
            .compile("noctune_macos_media");
        println!("cargo:rustc-link-lib=framework=MediaPlayer");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
    }
}
