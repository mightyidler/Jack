// LTAC addition to the Apache-licensed GPUI renderer.
use super::*;
use gpui::{Bounds, Hsla, PaintQuad, Pixels, Window, fill};
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BOX};

// GPUI 0.3 has no backdrop primitive. Tag a regular tinted quad through its
// unused border color. Hue is normally in [0, 1] and this border has no width.
const BACKDROP_MARKER: f32 = -16.;
const LAYER_END: f32 = -17.;
const LAYER_START: f32 = -64.;
const MAX_LAYER_SIGMA: f32 = 16.;

/// Isolate and blur the primitives painted by `paint`. The bounds describe
/// the unfiltered content. Use on sibling elements rather than nested groups.
pub fn blur_layer(
    window: &mut Window,
    cx: &mut gpui::App,
    bounds: Bounds<Pixels>,
    sigma: f32,
    paint: impl FnOnce(&mut Window, &mut gpui::App),
) {
    let sigma = (sigma * window.scale_factor()).min(MAX_LAYER_SIGMA);
    let pad = (sigma * 3.).ceil();
    let clip = window.content_mask().bounds;
    let top = (f32::from(bounds.top()) * window.scale_factor() - pad)
        .floor()
        .max(f32::from(clip.top()) * window.scale_factor());
    let bottom = (f32::from(bounds.bottom()) * window.scale_factor() + pad)
        .ceil()
        .min(f32::from(clip.bottom()) * window.scale_factor());
    if sigma < 0.1 || bottom <= top {
        paint(window, cx);
        return;
    }

    // Full clip bounds are an ordering barrier: GPUI can reorder primitives
    // that don't overlap. Store the narrower render strip in the marker.
    let marker = |window: &mut Window, hue: f32| {
        window.paint_layer(|window| {
            window.paint_quad(fill(clip, gpui::white()).border_color(Hsla {
                h: hue,
                s: top,
                l: bottom,
                a: 0.,
            }));
        });
    };
    marker(window, LAYER_START - sigma);
    let mode = cx.text_rendering_mode();
    cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
    paint(window, cx);
    cx.set_text_rendering_mode(mode);
    marker(window, LAYER_END);
}

/// Paint a Gaussian blur of the preceding GPUI layers, then the specified tint.
/// Call during paint with a rectangle in logical pixels.
pub fn backdrop_blur(window: &mut Window, bounds: Bounds<Pixels>, tint: Hsla, sigma: f32) {
    let marker = Hsla {
        h: BACKDROP_MARKER,
        s: sigma * window.scale_factor(),
        l: 0.,
        a: 0.,
    };
    let quad: PaintQuad = fill(bounds, tint).border_color(marker);
    window.paint_quad(quad);
}

pub(super) enum BlurMarker {
    Backdrop,
    StartLayer,
    EndLayer,
}

impl BlurMarker {
    pub(super) fn from_quad(quad: &Quad) -> Option<Self> {
        match quad.border_color.h {
            BACKDROP_MARKER => Some(Self::Backdrop),
            LAYER_END => Some(Self::EndLayer),
            hue if ((LAYER_START - MAX_LAYER_SIGMA)..LAYER_START).contains(&hue) => {
                Some(Self::StartLayer)
            }
            _ => None,
        }
    }
}

struct Texture {
    texture: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    target: Option<ID3D11RenderTargetView>,
}

impl Texture {
    fn new(device: &ID3D11Device, size: (u32, u32), renderable: bool) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: RENDER_TARGET_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE
                | if renderable {
                    D3D11_BIND_RENDER_TARGET
                } else {
                    Default::default()
                })
            .0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        let mut view = None;
        let mut target = None;
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.context("creating backdrop texture")?;
            device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            if renderable {
                device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
            }
            Ok(Self {
                texture,
                view,
                target,
            })
        }
    }
}

pub(super) struct Backdrop {
    size: (u32, u32),
    small_viewport: D3D11_VIEWPORT,
    capture: Texture,
    downsampled: Texture,
    horizontal: Texture,
    vertical: Texture,
    program: BlurProgram,
}

impl Backdrop {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> Result<Self> {
        let small = (size.0.div_ceil(4), size.1.div_ceil(4));
        Ok(Self {
            size,
            small_viewport: D3D11_VIEWPORT {
                Width: small.0 as f32,
                Height: small.1 as f32,
                MaxDepth: 1.,
                ..Default::default()
            },
            capture: Texture::new(device, size, false)?,
            downsampled: Texture::new(device, small, true)?,
            horizontal: Texture::new(device, small, true)?,
            vertical: Texture::new(device, small, true)?,
            program: BlurProgram::new(device)?,
        })
    }
}

struct BlurProgram {
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    constants: Option<ID3D11Buffer>,
}

impl BlurProgram {
    fn new(device: &ID3D11Device) -> Result<Self> {
        Ok(Self {
            vertex: create_vertex_shader(
                device,
                shader_bytes(ShaderModule::Backdrop, ShaderStage::Vertex)?,
            )?,
            fragment: create_fragment_shader(
                device,
                shader_bytes(ShaderModule::Backdrop, ShaderStage::Fragment)?,
            )?,
            constants: create_constant_buffer::<[f32; 8]>(device)?,
        })
    }

    fn bind(&self, ctx: &ID3D11DeviceContext, sampler: &Option<ID3D11SamplerState>) {
        unsafe {
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.VSSetShader(&self.vertex, None);
            ctx.PSSetShader(&self.fragment, None);
            ctx.VSSetConstantBuffers(2, Some(slice::from_ref(&self.constants)));
            ctx.PSSetConstantBuffers(2, Some(slice::from_ref(&self.constants)));
            ctx.PSSetSamplers(0, Some(slice::from_ref(sampler)));
        }
    }

    fn pass(
        &self,
        context: &ID3D11DeviceContext,
        source: &Texture,
        target: &Option<ID3D11RenderTargetView>,
        viewport: &D3D11_VIEWPORT,
        params: [f32; 8],
    ) -> Result<()> {
        update_buffer(
            context,
            self.constants.as_ref().context("backdrop constants")?,
            &[params],
        )?;
        unsafe {
            context.OMSetRenderTargets(Some(slice::from_ref(target)), None);
            context.RSSetViewports(Some(slice::from_ref(viewport)));
            context.PSSetShaderResources(0, Some(slice::from_ref(&source.view)));
            context.Draw(4, 0);
            context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }
}

pub(super) struct Foreground {
    size: (u32, u32),
    source: Texture,
    horizontal: Texture,
    program: BlurProgram,
    composite: ID3D11BlendState,
}

impl Foreground {
    fn new(device: &ID3D11Device, size: (u32, u32)) -> Result<Self> {
        Ok(Self {
            size,
            source: Texture::new(device, size, true)?,
            horizontal: Texture::new(device, size, true)?,
            program: BlurProgram::new(device)?,
            composite: create_blend_state_with_source(device, D3D11_BLEND_ONE)?,
        })
    }
}

pub(super) struct ActiveLayer {
    strip: D3D11_VIEWPORT,
    sigma: f32,
}

impl ActiveLayer {
    pub(super) fn draw_viewport(&self, window: D3D11_VIEWPORT) -> D3D11_VIEWPORT {
        D3D11_VIEWPORT {
            TopLeftY: -self.strip.TopLeftY,
            ..window
        }
    }
}

impl D3D11Renderer {
    pub(super) fn begin_blur_layer(&mut self, quad: &Quad, depth_scale: f32) -> Result<()> {
        anyhow::ensure!(self.active_layer.is_none(), "nested foreground blur");
        let resources = self.resources.as_ref().context("blur layer resources")?;
        let devices = self.devices.as_ref().context("blur layer device")?;
        let top = quad.border_color.s.floor().max(0.);
        let bottom = quad.border_color.l.ceil().min(resources.viewport.Height);
        self.set_global_params(depth_scale, true, top)?;
        let strip = D3D11_VIEWPORT {
            TopLeftY: top,
            Width: resources.viewport.Width,
            // A clipped/tiny layer still needs a valid viewport to balance
            // its start/end markers.
            Height: (bottom - top).max(1.),
            MaxDepth: 1.,
            ..Default::default()
        };
        let size = (
            strip.Width as u32,
            (strip.Height as u32).next_multiple_of(64),
        );
        if self
            .foreground
            .as_ref()
            .is_none_or(|blur| blur.size.0 != size.0 || blur.size.1 < size.1)
        {
            self.foreground = Some(Foreground::new(&devices.device, size)?);
        }
        let blur = self.foreground.as_ref().unwrap();
        let active = ActiveLayer {
            strip,
            sigma: LAYER_START - quad.border_color.h,
        };
        unsafe {
            devices.device_context.ClearRenderTargetView(
                blur.source.target.as_ref().context("foreground target")?,
                &[0.; 4],
            );
            devices
                .device_context
                .OMSetRenderTargets(Some(slice::from_ref(&blur.source.target)), None);
            devices.device_context.RSSetViewports(Some(slice::from_ref(
                &active.draw_viewport(resources.viewport),
            )));
        }
        self.active_layer = Some(active);
        Ok(())
    }

    pub(super) fn end_blur_layer(&mut self) -> Result<()> {
        let active = self
            .active_layer
            .take()
            .context("missing foreground blur start")?;
        let blur = self
            .foreground
            .as_ref()
            .context("missing foreground textures")?;
        let resources = self.resources.as_ref().context("blur layer resources")?;
        let devices = self.devices.as_ref().context("blur layer device")?;
        let ctx = &devices.device_context;
        let width = blur.size.0 as f32;
        let height = blur.size.1 as f32;
        let texture_viewport = D3D11_VIEWPORT {
            Width: width,
            Height: height,
            MaxDepth: 1.,
            ..Default::default()
        };
        blur.program.bind(ctx, &self.globals.sampler);
        unsafe { ctx.OMSetBlendState(None, None, u32::MAX) };
        blur.program.pass(
            ctx,
            &blur.source,
            &blur.horizontal.target,
            &texture_viewport,
            [1., 1., 0., 0., active.sigma / width, 0., 0., 0.],
        )?;
        unsafe { ctx.OMSetBlendState(&blur.composite, None, u32::MAX) };
        let result = blur.program.pass(
            ctx,
            &blur.horizontal,
            &resources.render_target_view,
            &active.strip,
            [
                1.,
                active.strip.Height / height,
                0.,
                0.,
                0.,
                active.sigma / height,
                0.,
                0.,
            ],
        );
        unsafe {
            ctx.OMSetRenderTargets(
                Some(slice::from_ref(&resources.render_target_view)),
                resources.depth_stencil_view.as_ref(),
            );
            ctx.RSSetViewports(Some(slice::from_ref(&resources.viewport)));
        }
        result
    }

    pub(super) fn draw_backdrop(&mut self, quad: &Quad) -> Result<()> {
        let resources = self
            .resources
            .as_ref()
            .context("backdrop render resources")?;
        let bounds = quad.bounds.intersect(&quad.content_mask.bounds);
        let left = bounds.origin.x.0.max(0.);
        let top = bounds.origin.y.0.max(0.);
        let right = bounds.right().0.min(resources.viewport.Width);
        let bottom = bounds.bottom().0.min(resources.viewport.Height);
        if right <= left || bottom <= top {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("backdrop device")?;
        let ctx = &devices.device_context;
        let sigma = quad.border_color.s;
        // Capture only the header, the Gaussian kernel's margin, and enough
        // extra pixels for the downsampling footprint.
        let width = resources.viewport.Width;
        let height = (bottom + 3. * sigma + 4.)
            .ceil()
            .min(resources.viewport.Height);
        let size = (width as u32, height as u32);
        if self.backdrop.as_ref().is_none_or(|blur| blur.size != size) {
            self.backdrop = Some(Backdrop::new(&devices.device, size)?);
        }
        let blur = self.backdrop.as_ref().unwrap();
        let source = resources
            .render_target
            .as_ref()
            .context("backdrop source")?;
        let crop = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: size.0,
            bottom: size.1,
            back: 1,
        };
        let viewport = D3D11_VIEWPORT {
            TopLeftX: left,
            TopLeftY: top,
            Width: right - left,
            Height: bottom - top,
            MinDepth: 0.,
            MaxDepth: 1.,
        };
        unsafe {
            ctx.OMSetRenderTargets(None, None);
            ctx.CopySubresourceRegion(&blur.capture.texture, 0, 0, 0, 0, source, 0, Some(&crop));
            ctx.OMSetBlendState(None, None, u32::MAX);
        }
        blur.program.bind(ctx, &self.globals.sampler);
        let result = (|| {
            blur.program.pass(
                ctx,
                &blur.capture,
                &blur.downsampled.target,
                &blur.small_viewport,
                [1., 1., 0., 0., 0., 0., 1. / width, 1. / height],
            )?;
            blur.program.pass(
                ctx,
                &blur.downsampled,
                &blur.horizontal.target,
                &blur.small_viewport,
                [1., 1., 0., 0., sigma / width, 0., 0., 0.],
            )?;
            blur.program.pass(
                ctx,
                &blur.horizontal,
                &blur.vertical.target,
                &blur.small_viewport,
                [1., 1., 0., 0., 0., sigma / height, 0., 0.],
            )?;
            blur.program.pass(
                ctx,
                &blur.vertical,
                &resources.render_target_view,
                &viewport,
                [
                    (right - left) / width,
                    (bottom - top) / height,
                    left / width,
                    top / height,
                    0.,
                    0.,
                    0.,
                    0.,
                ],
            )
        })();
        unsafe {
            ctx.OMSetRenderTargets(
                Some(slice::from_ref(&resources.render_target_view)),
                resources.depth_stencil_view.as_ref(),
            );
            ctx.RSSetViewports(Some(slice::from_ref(&resources.viewport)));
        }
        result
    }
}
