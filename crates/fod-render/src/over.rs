//! What is ours in the picture: the options over the game, and the buttons in the game's hints.

use fod_overlay::Shape;
use fod_overlay::buttons::{Button, Look, button};
use fod_overlay::shape::{SHADER, picture};
use std::collections::HashMap;

/// Draws the shapes of `fod-overlay`.
pub struct Over {
    module: wgpu::ShaderModule,
    layout: wgpu::BindGroupLayout,
    pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
}

impl Over {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("options"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("options"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        Self { module, layout, pipelines: HashMap::new() }
    }

    fn pipeline(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let make = || {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&self.layout)],
                ..Default::default()
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("options"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &self.module,
                    entry_point: Some("corner"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Shape>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                    })],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &self.module,
                    entry_point: Some("shape"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        self.pipelines.entry(format).or_insert_with(make).clone()
    }

    /// Draws `shapes` over what `view` has already, which is `size` large.
    pub fn draw(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        (view, format): (&wgpu::TextureView, wgpu::TextureFormat),
        size: [f32; 2],
        shapes: &[Shape],
    ) {
        if shapes.is_empty() {
            return;
        }
        let pipeline = self.pipeline(device, format);
        // They are few and seldom drawn, so each picture has its own.
        let buffer = |bytes: &[u8], usage| {
            let b = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("options"),
                size: bytes.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&b, 0, bytes);
            b
        };
        let vertices = buffer(bytemuck::cast_slice(shapes), wgpu::BufferUsages::VERTEX);
        let uniform = buffer(bytemuck::cast_slice(&[size[0], size[1], 0.0, 0.0]), wgpu::BufferUsages::UNIFORM);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, vertices.slice(..));
        pass.draw(0..6, 0..shapes.len() as u32);
    }
}

/// The game's own pictures of buttons, by the hash of their points.
const KNOWN: &[(u64, Button)] = &[
    (0x8a11_71f3_22d6_9d08, Button::Cross),
    (0xb3f0_8c7a_08cf_7129, Button::Circle),
    (0x0dcf_4ed5_ddd2_2211, Button::Square),
    (0x2b06_bf57_b9fb_aff9, Button::Triangle),
    (0xb4fa_0964_964e_c806, Button::L1),
    (0x0486_5703_0de3_6968, Button::R1),
    (0x7af4_b7ce_16cc_8859, Button::L1),
    (0xd503_a237_c29e_577d, Button::R1),
    (0x820a_f1cf_74c7_c70a, Button::L2),
    (0x6819_e77f_dbc5_bfcb, Button::R2),
    (0xde94_9bf6_8ba9_64f0, Button::L3),
    (0xd4ea_f3e1_b2c8_1968, Button::R3),
    (0x1c82_267d_d240_7535, Button::Start),
    (0xa789_959b_3d7a_a162, Button::Select),
    (0x6a48_b33e_4447_bc0b, Button::Pad),
    (0xe8ef_cc32_8174_95d5, Button::Up),
    (0x0db2_0cc1_238a_4bc0, Button::Down),
    (0xcee9_fe73_edaf_c602, Button::Left),
    (0x60a4_fa8c_d698_de04, Button::Right),
];

/// Which button a picture of the game's shows.
pub fn known(points: &[u8]) -> Option<Button> {
    let hash = xxhash_rust::xxh3::xxh3_64(points);
    KNOWN.iter().find(|k| k.0 == hash).map(|k| k.1)
}

/// Which pictures of buttons are shown: whose, whether for a menu, and how large they are made.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shown {
    pub look: Look,
    pub menu: bool,
    pub size: u32,
}

impl Shown {
    /// The points of our picture of a button.
    pub fn points(&self, b: Button) -> Vec<u8> {
        let size = self.size as f32;
        let shapes: Vec<_> = button(b, self.look, self.menu).into_iter().map(|s| s.placed(size, [0.0; 2])).collect();
        picture(&shapes, self.size as usize, self.size as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_games_pictures_are_known() {
        assert_eq!(known(&[0; 64 * 64 * 4]), None);
        let mut hashes: Vec<_> = KNOWN.iter().map(|k| k.0).collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), KNOWN.len());
    }

    /// For developers: the hashes of pictures in the folder `FOD_GLYPHS`, files of alpha, red, green and blue.
    #[test]
    #[ignore = "needs the game's pictures"]
    fn print_hashes() {
        let folder = std::env::var("FOD_GLYPHS").expect("a folder");
        for f in std::fs::read_dir(folder).expect("a folder").flatten() {
            if f.path().extension().is_some_and(|e| e == "argb") {
                let mut b = std::fs::read(f.path()).expect("a file");
                b.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.rotate_left(1));
                println!("{:#018x} {}", xxhash_rust::xxh3::xxh3_64(&b), f.file_name().display());
            }
        }
    }
}
