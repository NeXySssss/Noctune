fn main() {
    println!("cargo:rerun-if-changed=src/macos_media.m");
    println!("cargo:rerun-if-changed=src/ios_media.m");

    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => {
            cc::Build::new()
                .file("src/macos_media.m")
                .flag("-fobjc-arc")
                .compile("noctune_macos_media");
            println!("cargo:rustc-link-lib=framework=MediaPlayer");
            println!("cargo:rustc-link-lib=framework=AppKit");
            println!("cargo:rustc-link-lib=framework=Foundation");
            println!("cargo:rustc-link-lib=framework=QuartzCore");
        }
        Ok("ios") => {
            cc::Build::new()
                .file("src/ios_media.m")
                .flag("-fobjc-arc")
                .compile("noctune_ios_media");
            println!("cargo:rustc-link-lib=framework=MediaPlayer");
            println!("cargo:rustc-link-lib=framework=UIKit");
            println!("cargo:rustc-link-lib=framework=Foundation");
        }
        _ => {}
    }
}
