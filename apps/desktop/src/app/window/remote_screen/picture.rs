//! The shared screen's picture on this computer's graphics card. The viewer's thread leaves what it
//! decoded here, still as brightness and colour planes; painting uploads them and turns them into
//! the texture GPUI draws.
//!
//! CDXC:RemoteScreen 2026-12-22 WHY: a 4K picture is 33 MB as GPUI's BGRA and 12 MB as planes. The
//! viewer used to convert it on one core (21 ms), copy it, and give GPUI a new image to upload for
//! every frame, so it never showed more than about 20 a second however fast they arrived.
//!
//! Only the window's thread touches the card: the viewer's thread uploading on its own crashed in
//! NVIDIA's driver when the app quit with a screen open.

use std::sync::{Mutex, MutexGuard};

use anyhow::Result;
use gpui::{Bounds, DevicePixels, Window, size};
use gpui_wgpu::{WgpuContext, WgpuDynamicTexture, wgpu};

use super::decoder::Pixels;

/// Decoded stripes on their way from the viewer's thread to the window's.
#[derive(Default)]
pub(super) struct Decoded(Mutex<Stripes>);

#[derive(Default)]
struct Stripes {
    waiting: Vec<Stripe>,
    /// Drawn ones, kept for their memory.
    used: Vec<Pixels>,
}

#[derive(Default)]
struct Stripe {
    /// Of the whole screen, in pixels.
    screen: (u32, u32),
    top: u32,
    rows: u32,
    pixels: Pixels,
}

impl Decoded {
    fn stripes(&self) -> MutexGuard<'_, Stripes> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Memory for the next stripe.
    pub(super) fn spare(&self) -> Pixels {
        self.stripes().used.pop().unwrap_or_default()
    }

    /// Leaves a stripe for row `top` of a screen of this size, `rows` of it.
    pub(super) fn leave(&self, pixels: Pixels, screen: (u32, u32), top: u32, rows: u32) {
        let rows = rows.min(pixels.height).min(screen.1.saturating_sub(top));
        let mut stripes = self.stripes();
        let stripes = &mut *stripes;
        if pixels.width != screen.0 || rows == 0 {
            stripes.used.push(pixels);
            return;
        }
        // One this covers is never shown.
        let covered = stripes.waiting.extract_if(.., |old| {
            old.screen != screen || (old.top >= top && old.top + old.rows <= top + rows)
        });
        stripes.used.extend(covered.map(|old| old.pixels));
        stripes.waiting.push(Stripe {
            screen,
            top,
            rows,
            pixels,
        });
    }
}

/// The window's side: what it draws.
#[derive(Default)]
pub(super) struct Picture {
    context: Option<WgpuContext>,
    planes: Option<Planes>,
    /// The planes in colour.
    shown: Option<WgpuDynamicTexture>,
}

struct Planes {
    size: (u32, u32),
    /// Brightness, then the colours at half the size.
    textures: [wgpu::Texture; 2],
    inputs: wgpu::BindGroup,
    to_colour: wgpu::RenderPipeline,
}

impl Picture {
    /// Draws the latest of `decoded` over `bounds`, while the window paints.
    pub(super) fn paint(
        &mut self,
        decoded: &Decoded,
        window: &mut Window,
        bounds: Bounds<gpui::Pixels>,
    ) -> Result<()> {
        if self.context.as_ref().is_none_or(|c| c.device_lost()) {
            *self = Self {
                context: WgpuContext::current(),
                ..Self::default()
            };
        }
        let Some(context) = &self.context else {
            return Ok(());
        };
        let mut stripes = std::mem::take(&mut decoded.stripes().waiting);
        for stripe in &stripes {
            if self.planes.as_ref().is_none_or(|p| p.size != stripe.screen) {
                self.planes = Some(Planes::new(context, stripe.screen));
                let (width, height) = stripe.screen;
                self.shown = Some(context.create_dynamic_texture(size(
                    DevicePixels(width as i32),
                    DevicePixels(height as i32),
                ))?);
            }
            if let Some(planes) = &self.planes {
                planes.upload(context, stripe);
            }
        }
        let (Some(planes), Some(shown)) = (&self.planes, &self.shown) else {
            return Ok(());
        };
        if !stripes.is_empty() {
            shown.render(window, |view| {
                planes.colour(context, view);
                Ok(())
            })?;
            let drawn = stripes.drain(..).map(|stripe| stripe.pixels);
            decoded.stripes().used.extend(drawn);
        }
        shown.paint(window, bounds)
    }
}

impl Planes {
    fn new(context: &WgpuContext, (width, height): (u32, u32)) -> Self {
        let device = &context.device;
        let formats = [
            (1, wgpu::TextureFormat::R8Unorm),
            (2, wgpu::TextureFormat::Rg8Unorm),
        ];
        let textures = formats.map(|(shrunk, format)| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("remote screen plane"),
                size: wgpu::Extent3d {
                    width: width.div_ceil(shrunk),
                    height: height.div_ceil(shrunk),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("remote screen"),
            source: wgpu::ShaderSource::Wgsl(include_str!("picture.wgsl").into()),
        });
        let to_colour = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("remote screen"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("corner"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("pixel"),
                targets: &[Some(context.color_texture_format().into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let smooth = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let views = textures
            .each_ref()
            .map(|texture| texture.create_view(&Default::default()));
        let inputs = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("remote screen"),
            layout: &to_colour.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&views[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&smooth),
                },
            ],
        });
        Self {
            size: (width, height),
            textures,
            inputs,
            to_colour,
        }
    }

    fn upload(&self, context: &WgpuContext, stripe: &Stripe) {
        let pixels = &stripe.pixels;
        let planes = [
            (&pixels.brightness, pixels.width, 1),
            (&pixels.colour, pixels.colour_width() * 2, 2),
        ];
        for (texture, (bytes, row, shrunk)) in self.textures.iter().zip(planes) {
            context.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: stripe.top / shrunk,
                        z: 0,
                    },
                    ..texture.as_image_copy()
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: texture.width(),
                    height: stripe.rows.div_ceil(shrunk),
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn colour(&self, context: &WgpuContext, view: &wgpu::TextureView) {
        let mut commands = context.device.create_command_encoder(&Default::default());
        let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("remote screen"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.to_colour);
        pass.set_bind_group(0, &self.inputs, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        context.queue.submit([commands.finish()]);
    }
}
