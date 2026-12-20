fn main() {
    println!("cargo:rerun-if-changed=packaging/ios/ios_platform.m");
    println!("cargo:rerun-if-changed=packaging/ios/Info.plist");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        cc::Build::new()
            .file("packaging/ios/ios_platform.m")
            .flag("-fobjc-arc")
            .compile("noctune_ios_platform");
        println!("cargo:rustc-link-lib=framework=UIKit");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=UserNotifications");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=ImageIO");
    }
}
