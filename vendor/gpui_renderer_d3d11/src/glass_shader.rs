// Shared by native Windows builds, cross-built renderers and the WARP probe.
use ::windows::{
    Win32::Graphics::Direct3D::{Fxc::D3DCompile, ID3DBlob},
    core::PCSTR,
};
use anyhow::{Context, Result};
use std::sync::OnceLock;

/// Only the bytecode is device independent. Never cache a D3D device or
/// swap-chain texture here. A new pass can reuse these bytes after a resize.
pub(super) fn bytecode() -> Result<(&'static [u8], &'static [u8])> {
    type Pair = (Vec<u8>, Vec<u8>);
    static SHADERS: OnceLock<Result<Pair, String>> = OnceLock::new();
    let compile_pair = || -> Result<Pair> {
        Ok((
            compile(c"vertex", c"vs_4_1")?,
            compile(c"fragment", c"ps_4_1")?,
        ))
    };
    match SHADERS.get_or_init(|| compile_pair().map_err(|err| format!("{err:#}"))) {
        Ok((vs, ps)) => Ok((vs, ps)),
        Err(error) => anyhow::bail!("{error}"),
    }
}

fn compile(entry: &std::ffi::CStr, profile: &std::ffi::CStr) -> Result<Vec<u8>> {
    let source = include_bytes!("glass.hlsl");
    let mut blob = None;
    let mut errors = None;
    // D3DCompile takes the explicit source length. Entry and profile are nul terminated.
    unsafe {
        let result = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(profile.as_ptr().cast()),
            0,
            0,
            &mut blob,
            Some(&mut errors),
        );
        let bytes = |blob: &ID3DBlob| {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
                .to_vec()
        };
        result.with_context(|| {
            errors
                .as_ref()
                .map(|b| String::from_utf8_lossy(&bytes(b)).into_owned())
                .unwrap_or_else(|| "Compiling Glassloom".into())
        })?;
        Ok(bytes(&blob.context("D3DCompile returned no shader")?))
    }
}
