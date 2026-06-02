//! Draws a rounded-rectangle fill (a text box's background) over the scene,
//! alpha-blended. Replaces the old full-width scrim with an arbitrary box.

use bytemuck::{Pod, Zeroable};
use lumen_core::Rect;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BoxFillU {
    color: [f32; 4],
    rect: [f32; 4], // x, y, w, h px
    frame: [f32; 2],
    radius: f32,
    _pad: f32,
}

pub struct BoxFillPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl BoxFillPass {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> BoxFillPass {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("box_fill.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/box_fill.wgsl").into()),
        });

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("box-fill-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("box-fill-pl"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("box-fill-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        BoxFillPass { pipeline, layout }
    }

    /// Draw `color` filling `rect` (normalized 0..1) over `target`. `radius_px` is
    /// the corner radius already scaled to output pixels.
    pub fn render(
        &self,
        device: &wgpu::Device,
        _queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        rect: Rect,
        color: [f32; 4],
        radius_px: f32,
        frame: (u32, u32),
    ) {
        let (fw, fh) = (frame.0 as f32, frame.1 as f32);
        let u = BoxFillU {
            color,
            rect: [rect.x * fw, rect.y * fh, rect.w * fw, rect.h * fh],
            frame: [fw, fh],
            radius: radius_px,
            _pad: 0.0,
        };
        // A fresh uniform buffer per draw: several fills are recorded into one
        // submission, and a shared buffer would let later `write_buffer`s clobber
        // earlier draws' values (they all coalesce before the GPU runs the pass).
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("box-fill-uniform"),
            contents: bytemuck::bytes_of(&u),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("box-fill-bind"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("box-fill-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..6, 0..1);
    }
}
