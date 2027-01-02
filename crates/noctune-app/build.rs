use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }

    // Windows accepts PNG frames in an ICO. Reuse the Noctune icon artwork.
    let out = PathBuf::from(
        env::var_os("OUT_DIR")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Cargo did not provide OUT_DIR"))?,
    );
    let sizes = [48u32, 64, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut frames = Vec::new();
    for sz in sizes {
        let path = format!("../../assets/icons/icon_{sz}.png");
        println!("cargo:rerun-if-changed={path}");
        let png = fs::read(path)?;
        let offset = 6 + 16 * sizes.len() + frames.len();
        // PNG IHDR stores width and height in big-endian order; 256 is encoded as 0 in ICO dir entry.
        let dim = if sz >= 256 { 0u8 } else { sz as u8 };
        ico.extend([dim, dim, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        frames.extend(png);
    }
    ico.extend(frames);
    let icon = out.join("player.ico");
    fs::write(&icon, ico)?;
    let rc = out.join("player.rc");
    // GPUI loads the application icon from Windows resource ID 1.
    // Embedding VERSIONINFO ensures Windows SMTC / ModernFlyouts / Volume Mixer display "Noctune".
    let path = icon.to_string_lossy().replace('\\', "/").replace('"', "\"\"");
    let pkg_ver = env::var("CARGO_PKG_VERSION").map_err(|e| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("missing CARGO_PKG_VERSION: {e}"),
        )
    })?;
    let pkg_ver_rc = pkg_ver.replace('\\', "\\\\").replace('"', "\"\"");
    let ver_nums: Vec<u16> = pkg_ver
        .split(['.', '-'])
        .take(3)
        .map(|part| part.parse::<u16>().unwrap_or(0))
        .collect();
    let (v_maj, v_min, v_pat) = (
        ver_nums.first().copied().unwrap_or(0),
        ver_nums.get(1).copied().unwrap_or(0),
        ver_nums.get(2).copied().unwrap_or(0),
    );
    let rc_body = format!(
        "1 ICON \"{path}\"\n\
1 VERSIONINFO\n\
FILEVERSION {v_maj},{v_min},{v_pat},0\n\
PRODUCTVERSION {v_maj},{v_min},{v_pat},0\n\
FILEOS 0x40004\n\
FILETYPE 0x1\n\
BEGIN\n\
    BLOCK \"StringFileInfo\"\n\
    BEGIN\n\
        BLOCK \"040904B0\"\n\
        BEGIN\n\
            VALUE \"CompanyName\", \"Noctune\\0\"\n\
            VALUE \"FileDescription\", \"Noctune\\0\"\n\
            VALUE \"FileVersion\", \"{pkg_ver_rc}\\0\"\n\
            VALUE \"InternalName\", \"noctune\\0\"\n\
            VALUE \"OriginalFilename\", \"noctune.exe\\0\"\n\
            VALUE \"ProductName\", \"Noctune\\0\"\n\
            VALUE \"ProductVersion\", \"{pkg_ver_rc}\\0\"\n\
        END\n\
    END\n\
    BLOCK \"VarFileInfo\"\n\
    BEGIN\n\
        VALUE \"Translation\", 0x0409, 1200\n\
    END\n\
END\n"
    );
    fs::write(&rc, rc_body)?;
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .map_err(|e| io::Error::other(format!("failed to embed Windows application icon: {e}")))?;
    Ok(())
}
