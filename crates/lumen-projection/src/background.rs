//! Background image sources.
//!
//! Per the spec (§3, §8) the compositor must not depend on *how* a background is
//! produced, so it talks only to the [`BackgroundSource`] trait. Today the only
//! implementation is a static [`ImageBackground`]; a future `VideoBackground`
//! would implement the same trait (uploading a fresh frame each redraw) and drop
//! in with no compositor changes.

use std::path::Path;

use anyhow::{Context, Result};

/// Raw decoded pixels, produced off the event-loop thread so a slow image
/// decode never blocks rendering. The (fast) GPU upload happens on the render
/// thread via [`ImageBackground::from_decoded`].
pub struct DecodedImage {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// Decode a PNG/JPEG to RGBA8. Pure CPU work — safe to call on a worker thread.
pub fn decode_image(path: &std::path::Path) -> Result<DecodedImage> {
    let img = image::open(path)
        .with_context(|| format!("decoding background image {}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Ok(DecodedImage {
        rgba: img.into_raw(),
        w,
        h,
    })
}

/// Something that can supply a texture to use as the projection background.
pub trait BackgroundSource {
    /// The texture view to sample this frame.
    fn view(&self) -> &wgpu::TextureView;
    /// Pixel dimensions, used for cover-fit math.
    fn dimensions(&self) -> (u32, u32);
    // A future video source would add e.g. `fn advance(&mut self, queue, now)`.
}

/// A static image uploaded once into a GPU texture.
pub struct ImageBackground {
    // Held to keep the texture alive; the view borrows from it internally.
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl ImageBackground {
    /// Decode a PNG/JPEG from disk and upload it.
    pub fn from_path(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        path: &Path,
    ) -> Result<ImageBackground> {
        let img = image::open(path)
            .with_context(|| format!("decoding background image {}", path.display()))?
            .to_rgba8();
        let (w, h) = img.dimensions();
        Ok(Self::from_rgba8(device, queue, w, h, &img))
    }

    /// A built-in vertical gradient, so the app renders something sensible with
    /// zero asset files present (and gives a dark, text-friendly default).
    pub fn gradient(device: &wgpu::Device, queue: &wgpu::Queue) -> ImageBackground {
        let (w, h) = (1920u32, 1080u32);
        // sRGB-encoded endpoints (the texture is sRGB; values are used directly).
        let top = [22.0f32, 28.0, 48.0];
        let bottom = [6.0f32, 8.0, 14.0];
        let mut data = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let t = y as f32 / (h - 1) as f32;
            let r = (top[0] + (bottom[0] - top[0]) * t) as u8;
            let g = (top[1] + (bottom[1] - top[1]) * t) as u8;
            let b = (top[2] + (bottom[2] - top[2]) * t) as u8;
            let row = (y * w * 4) as usize;
            for x in 0..w as usize {
                let i = row + x * 4;
                data[i] = r;
                data[i + 1] = g;
                data[i + 2] = b;
                data[i + 3] = 255;
            }
        }
        Self::from_rgba8(device, queue, w, h, &data)
    }

    /// Upload already-decoded pixels (the fast half of `from_path`, run on the
    /// render thread after a worker thread did the decode).
    pub fn from_decoded(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        d: &DecodedImage,
    ) -> ImageBackground {
        Self::from_rgba8(device, queue, d.w, d.h, &d.rgba)
    }

    /// A 1x1 solid-color texture (used for "Blank" = fade to black).
    pub fn solid(device: &wgpu::Device, queue: &wgpu::Queue, rgb: [u8; 3]) -> ImageBackground {
        Self::from_rgba8(device, queue, 1, 1, &[rgb[0], rgb[1], rgb[2], 255])
    }

    fn from_rgba8(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> ImageBackground {
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("background-texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // sRGB: the sampler returns linear values, the shader passes them
            // through, and the sRGB surface re-encodes on store -> correct colors.
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        // wgpu 25 renamed these from ImageCopy*/ImageDataLayout to TexelCopy*.
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            size,
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        ImageBackground {
            _texture: texture,
            view,
            size: (w, h),
        }
    }
}

impl BackgroundSource for ImageBackground {
    fn view(&self) -> &wgpu::TextureView {
        &self.view
    }
    fn dimensions(&self) -> (u32, u32) {
        self.size
    }
}
