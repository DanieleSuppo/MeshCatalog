use std::{
    sync::{mpsc, Mutex, OnceLock},
    time::Duration,
};

use thiserror::Error;
use wgpu::{util::DeviceExt, *};

use crate::mesh::NormalizedMesh;

#[derive(Debug, Clone, Copy, Error)]
pub enum RenderError {
    #[error("Nessun adattatore grafico disponibile.")]
    NoAdapter,
    #[error("Rendering miniatura non riuscito.")]
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbnailAxes {
    YUp,
    ZUp,
}

impl ThumbnailAxes {
    pub(crate) fn for_extension(ext: &str) -> Self {
        match ext {
            "stl" | "3mf" | "ply" => Self::ZUp,
            _ => Self::YUp,
        }
    }
}

pub trait MeshThumbnailRenderer: Send + Sync {
    fn render_four_angles(&self, mesh: &NormalizedMesh) -> Result<Vec<u8>, RenderError>;

    fn render_four_angles_with_axes(
        &self,
        mesh: &NormalizedMesh,
        _: ThumbnailAxes,
    ) -> Result<Vec<u8>, RenderError> {
        self.render_four_angles(mesh)
    }
}

/// Deterministic renderer for pipeline tests, independent of the host GPU.
pub struct MockThumbnailRenderer;
impl MeshThumbnailRenderer for MockThumbnailRenderer {
    fn render_four_angles(&self, mesh: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
        let value = mesh.hero_score().to_bits() as u8;
        let image = image::RgbaImage::from_fn(1024, 256, |x, _| {
            image::Rgba([value, (x / 256) as u8 * 53, 133, 255])
        });
        Ok(image.into_raw())
    }
}

#[derive(Default)]
pub struct WgpuThumbnailRenderer {
    gpu: OnceLock<Result<Mutex<Gpu>, RenderError>>,
}
impl MeshThumbnailRenderer for WgpuThumbnailRenderer {
    fn render_four_angles(&self, mesh: &NormalizedMesh) -> Result<Vec<u8>, RenderError> {
        self.render_four_angles_with_axes(mesh, ThumbnailAxes::YUp)
    }

    fn render_four_angles_with_axes(
        &self,
        mesh: &NormalizedMesh,
        axes: ThumbnailAxes,
    ) -> Result<Vec<u8>, RenderError> {
        let gpu = self
            .gpu
            .get_or_init(|| pollster::block_on(Gpu::new()).map(Mutex::new))
            .as_ref()
            .map_err(|e| *e)?;
        gpu.lock()
            .map_err(|_| RenderError::Failed)?
            .render(mesh, axes)
    }
}

const STUDIO_SHADER: &str = include_str!("studio.wgsl");
const VIEW: u32 = 512;
const SIZE: Extent3d = Extent3d {
    width: VIEW * 4,
    height: VIEW,
    depth_or_array_layers: 1,
};
const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;
const STRIDE: u32 = SIZE.width * 4;
const READBACK: u64 = (STRIDE * SIZE.height) as u64;

#[cfg(test)]
#[test]
fn studio_shader_validates_without_a_gpu() {
    let shader = naga::front::wgsl::parse_str(STUDIO_SHADER).unwrap();
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&shader)
    .unwrap();
}

#[cfg(test)]
#[test]
fn studio_z_up_basis_maps_to_y_up_without_reflection() {
    // Inspect the shader's actual matrix, not an independent copy of its transform.
    use naga::{Expression, Literal};
    let shader = naga::front::wgsl::parse_str(STUDIO_SHADER).unwrap();
    let (_, basis) = shader
        .constants
        .iter()
        .find(|(_, c)| c.name.as_deref() == Some("Z_UP_TO_Y_UP"))
        .expect("studio Z-up rotation matrix");
    let expressions = &shader.global_expressions;
    let Expression::Compose { components, .. } = &expressions[basis.init] else {
        panic!("rotation must be a matrix of basis vectors");
    };
    let columns: Vec<Vec<f32>> = components
        .iter()
        .map(|&column| {
            let Expression::Compose { components, .. } = &expressions[column] else {
                panic!("expected basis vector");
            };
            components
                .iter()
                .map(|&scalar| match expressions[scalar] {
                    Expression::Literal(Literal::F32(value)) => value,
                    _ => panic!("expected a constant basis component"),
                })
                .collect()
        })
        .collect();
    // X stays X, +Z becomes +Y, and transformed X × Y equals transformed Z.
    assert_eq!(columns, [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]]);
}

struct Gpu {
    device: Device,
    queue: Queue,
    pipeline: RenderPipeline,
}

impl Gpu {
    async fn new() -> Result<Self, RenderError> {
        let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
        let mut device = None;
        for (power_preference, force_fallback_adapter) in [
            (PowerPreference::HighPerformance, false),
            (PowerPreference::LowPower, false),
            (PowerPreference::None, true),
        ] {
            let options = RequestAdapterOptions {
                power_preference,
                force_fallback_adapter,
                compatible_surface: None,
            };
            if let Ok(adapter) = instance.request_adapter(&options).await {
                if let Ok(pair) = adapter.request_device(&DeviceDescriptor::default()).await {
                    device = Some(pair);
                    break;
                }
            }
        }
        let (device, queue) = device.ok_or(RenderError::NoAdapter)?;
        let scope = device.push_error_scope(ErrorFilter::Validation);
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("MeshCatalog studio"),
            source: ShaderSource::Wgsl(STUDIO_SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Four-view studio"),
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: Some("vertex_main"),
                compilation_options: Default::default(),
                buffers: &[
                    VertexBufferLayout {
                        array_stride: 12,
                        step_mode: VertexStepMode::Vertex,
                        attributes: &vertex_attr_array![0 => Float32x3],
                    },
                    VertexBufferLayout {
                        array_stride: 12,
                        step_mode: VertexStepMode::Vertex,
                        attributes: &vertex_attr_array![1 => Float32x3],
                    },
                ],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("fragment_main"),
                compilation_options: Default::default(),
                targets: &[Some(COLOR.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        if scope.pop().await.is_some() {
            return Err(RenderError::Failed);
        }
        Ok(Self {
            device,
            queue,
            pipeline,
        })
    }

    fn render(&self, mesh: &NormalizedMesh, axes: ThumbnailAxes) -> Result<Vec<u8>, RenderError> {
        let d = &self.device;
        let validation = d.push_error_scope(ErrorFilter::Validation);
        let oom = d.push_error_scope(ErrorFilter::OutOfMemory);
        let buffer = |contents, usage| {
            d.create_buffer_init(&util::BufferInitDescriptor {
                label: None,
                contents,
                usage,
            })
        };
        let vertices = buffer(bytemuck::cast_slice(mesh.positions()), BufferUsages::VERTEX);
        let normals = buffer(bytemuck::cast_slice(mesh.normals()), BufferUsages::VERTEX);
        let radius = mesh
            .bbox_mm()
            .iter()
            .map(|&x| f64::from(x).powi(2))
            .sum::<f64>()
            .sqrt()
            * 0.5;
        let scale = (0.86 / radius) as f32;
        if !scale.is_finite() || scale <= 0.0 {
            return Err(RenderError::Failed);
        }
        let settings = buffer(
            bytemuck::cast_slice(&[
                scale,
                if axes == ThumbnailAxes::ZUp { 1. } else { 0. },
                0.,
                0.,
            ]),
            BufferUsages::UNIFORM,
        );
        let bindings = d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[BindGroupEntry {
                binding: 0,
                resource: settings.as_entire_binding(),
            }],
        });
        let texture = |format, usage| {
            d.create_texture(&TextureDescriptor {
                label: None,
                size: SIZE,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(
            COLOR,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let depth = texture(DEPTH, TextureUsages::RENDER_ATTACHMENT);
        let output = d.create_buffer(&BufferDescriptor {
            label: None,
            size: READBACK,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = d.create_command_encoder(&CommandEncoderDescriptor::default());
        {
            let color_view = color.create_view(&TextureViewDescriptor::default());
            let depth_view = depth.create_view(&TextureViewDescriptor::default());
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color {
                            r: 27.0 / 255.0,
                            g: 31.0 / 255.0,
                            b: 36.0 / 255.0,
                            a: 1.0,
                        }),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.0),
                        store: StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_vertex_buffer(1, normals.slice(..));
            for frame in 0..4 {
                pass.set_viewport(
                    (frame * VIEW) as f32,
                    0.0,
                    VIEW as f32,
                    VIEW as f32,
                    0.0,
                    1.0,
                );
                pass.draw(0..mesh.positions().len() as u32, frame..frame + 1);
            }
        }
        encoder.copy_texture_to_buffer(
            color.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &output,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(STRIDE),
                    rows_per_image: Some(SIZE.height),
                },
            },
            SIZE,
        );
        let submitted = self.queue.submit([encoder.finish()]);
        let oom = oom.pop();
        let validation = validation.pop();
        let (tx, rx) = mpsc::channel();
        let slice = output.slice(..);
        slice.map_async(MapMode::Read, move |status| {
            let _ = tx.send(status);
        });
        d.poll(PollType::Wait {
            submission_index: Some(submitted),
            timeout: Some(Duration::from_secs(30)),
        })
        .map_err(|_| RenderError::Failed)?;
        if pollster::block_on(oom).is_some() || pollster::block_on(validation).is_some() {
            return Err(RenderError::Failed);
        }
        rx.recv_timeout(Duration::from_secs(1))
            .map_err(|_| RenderError::Failed)?
            .map_err(|_| RenderError::Failed)?;
        let raw = slice.get_mapped_range();
        let mut atlas = image::RgbaImage::new(1024, 256);
        // Box filter each 2x2 supersampled pixel. No neighboring-frame bleeding.
        for (x, y, pixel) in atlas.enumerate_pixels_mut() {
            let base = (y * 2 * STRIDE + x * 8) as usize;
            *pixel = image::Rgba(std::array::from_fn(|channel| {
                let p = base + channel;
                (u16::from(raw[p])
                    + u16::from(raw[p + 4])
                    + u16::from(raw[p + STRIDE as usize])
                    + u16::from(raw[p + STRIDE as usize + 4]))
                .div_ceil(4) as u8
            }));
        }
        drop(raw);
        output.unmap();
        Ok(atlas.into_raw())
    }
}
