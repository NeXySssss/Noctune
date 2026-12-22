use super::*;
#[path = "glass_d3d11.rs"]
mod glass_d3d11;
#[path = "glass_region.rs"]
mod glass_region;
#[path = "glass_shader.rs"]
mod glass_shader;

pub(super) use glass_d3d11::GlassPass;
use glass_d3d11::{Draw, Target};
use gpui::{GlassBackdrop, ScaledPixels};

fn create_pass(device: &ID3D11Device, target: &ID3D11Texture2D) -> Result<GlassPass> {
    let bytes = glass_shader::bytecode()?;
    GlassPass::new(device, target, bytes)
}

impl D3D11Renderer {
    pub(super) fn draw_backdrops(
        &mut self,
        backdrops: &[GlassBackdrop],
        has_paths: bool,
    ) -> Result<()> {
        if backdrops.is_empty() {
            return Ok(());
        }
        for window in backdrops.chunks(glass_region::WINDOW) {
            self.draw_glass_window(window, has_paths)?;
        }
        Ok(())
    }

    fn draw_glass_window(&mut self, window: &[GlassBackdrop], has_paths: bool) -> Result<()> {
        let size = [self.width, self.height];
        let mut draws = Vec::with_capacity(window.len());
        for lens in window {
            if let Some(draw) = glass_draw(self.width, self.height, lens) {
                draws.push(draw);
            }
        }
        if draws.is_empty() {
            return Ok(());
        }

        let Some(devices) = self.devices.as_ref() else {
            return Ok(());
        };
        let Some(resources) = self.resources.as_mut() else {
            return Ok(());
        };
        let Some(render_target) = resources.render_target.as_ref() else {
            return Ok(());
        };

        let render_target_view = std::array::from_ref(&resources.render_target_view);
        let viewport = std::array::from_ref(&resources.viewport);
        let depth_view = resources.depth_stencil_view.as_ref();

        for batch in glass_d3d11::plan(size, &draws) {
            let pass = resources.glass.get_or_init(|| {
                create_pass(&devices.device, render_target)
                    .map_err(|err| {
                        log::error!("D3D11 glass unavailable, skipping GPU backdrop: {err:#}");
                    })
                    .ok()
            });
            if let Some(pass) = pass {
                let target = Target {
                    texture: render_target,
                    view: render_target_view,
                    depth_view,
                    viewport,
                };
                if let Err(err) = pass.draw(&devices.device_context, target, &draws, &batch) {
                    log::error!("D3D11 backdrop unavailable, skipping GPU backdrop: {err:#}");
                }
            }
        }

        // Restore render targets, depth-stencil view, viewport, and shared shader bindings
        // before continuing subsequent primitive batches.
        unsafe {
            devices.device_context.OMSetRenderTargets(
                Some(slice::from_ref(&resources.render_target_view)),
                resources.depth_stencil_view.as_ref(),
            );
            devices
                .device_context
                .RSSetViewports(Some(slice::from_ref(&resources.viewport)));
            devices.device_context.VSSetConstantBuffers(
                0,
                Some(slice::from_ref(&self.globals.global_params_buffer)),
            );
            devices.device_context.VSSetConstantBuffers(
                1,
                Some(slice::from_ref(&self.globals.batch_params_buffer)),
            );
            devices.device_context.PSSetConstantBuffers(
                0,
                Some(slice::from_ref(&self.globals.global_params_buffer)),
            );
            if has_paths {
                let path_buffers = [
                    self.pipelines.path_curves.view.clone(),
                    self.pipelines.path_paints.view.clone(),
                ];
                devices
                    .device_context
                    .VSSetShaderResources(2, Some(&path_buffers));
                devices
                    .device_context
                    .PSSetShaderResources(2, Some(&path_buffers));
            }
        }

        Ok(())
    }
}

fn glass_draw(width: u32, height: u32, lens: &GlassBackdrop) -> Option<Draw> {
    let paint = if !lens.inactive
        && lens.increased_contrast == 0
        && (lens.members > 1 || lens.button || lens.spacing < 0.)
    {
        let pad = lens
            .scale
            .ceil()
            .max(lens.group_edge.shadow_outset(lens.scale));
        lens.bounds.dilate(ScaledPixels(pad))
    } else {
        lens.bounds
    };
    let clip = paint.intersect(&lens.content_mask.bounds);
    let x = clip.left().0.floor().max(0.);
    let y = clip.top().0.floor().max(0.);
    let right = clip.right().0.ceil().min(width as f32);
    let bottom = clip.bottom().0.ceil().min(height as f32);
    let opacity = lens.opacity.clamp(0., 1.);
    if right <= x || bottom <= y || opacity == 0. {
        return None;
    }

    // A full triangle in a sub-viewport clips writes. SV_Position remains in
    // swap chain coordinates so the lens can sample outside the clip.
    let viewport = D3D11_VIEWPORT {
        TopLeftX: x,
        TopLeftY: y,
        Width: right - x,
        Height: bottom - y,
        MinDepth: 0.,
        MaxDepth: 1.,
    };
    let hw = lens.bounds.size.width.0 * 0.5;
    let hh = lens.bounds.size.height.0 * 0.5;
    let [a, b, c] = lens.diameters;
    let [falloff, filtering] = lens.group_edge.normalized();
    let params: [f32; 28] = [
        lens.bounds.left().0 + hw,
        lens.bounds.top().0 + hh,
        hw,
        hh,
        lens.radius,
        lens.scale,
        lens.bend,
        lens.frost,
        lens.strength,
        if lens.dark { 1. } else { 0. },
        if lens.inactive { 1. } else { 0. },
        f32::from(lens.increased_contrast),
        lens.brightness,
        lens.center_offset,
        lens.spacing,
        f32::from(lens.members),
        a,
        b,
        c,
        f32::from(u8::from(lens.vertical) | (u8::from(lens.button) << 1)),
        f32::from(lens.group_edge.diffusion) / 255.,
        lens.finish.rim_width,
        lens.finish.highlight,
        lens.finish.halo,
        lens.finish.saturation,
        falloff,
        filtering,
        lens.group_edge.shadow_strength(),
    ];
    Some(Draw {
        viewport,
        params,
        opacity,
    })
}
