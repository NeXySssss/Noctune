fn main() {
    println!("cargo:rerun-if-changed=src/sink/ios_session.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        cc::Build::new()
            .file("src/sink/ios_session.m")
            .flag("-fobjc-arc")
            .compile("noctune_ios_audio_session");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=AudioToolbox");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
}
