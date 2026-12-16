use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    // Windows accepts PNG frames in an ICO. Reuse the project's original artwork.
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
    let sizes = ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut frames = Vec::new();
    for density in sizes {
        let path = format!("../ym-mobile/resources/android/res/mipmap-{density}/ic_launcher.png");
        println!("cargo:rerun-if-changed={path}");
        let png = fs::read(path)?;
        let offset = 6 + 16 * sizes.len() + frames.len();
        // PNG IHDR stores width and height in big-endian order.
        ico.extend([png[19], png[23], 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        frames.extend(png);
    }
    ico.extend(frames);
    let icon = out.join("player.ico");
    fs::write(&icon, ico)?;
    let rc = out.join("player.rc");
    // GPUI loads the application icon from Windows resource ID 1.
    let path = icon.to_string_lossy().replace('\\', "/");
    fs::write(&rc, format!("1 ICON \"{path}\"\n"))?;
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .expect("failed to embed Windows application icon");
    Ok(())
}
