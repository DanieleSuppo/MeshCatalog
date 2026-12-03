//! Bounded mesh parsing shared by the renderer and viewer.

mod glb;
mod obj;
mod ply;
mod stl;
pub(crate) mod threemf;
pub mod viewer_loader;

use thiserror::Error;

pub const AUTOMATIC_TRIANGLE_LIMIT: u64 = 3_000_000;
// MSH1 uses 72 bytes per triangle. Independently cap expansion from archives/instances.
pub const MAX_VIEWER_TRIANGLES: u64 = (524_288_000 - 28) / 72;

#[derive(Debug, Error)]
pub enum MeshError {
    #[error("Formato mesh non supportato.")]
    Unsupported,
    #[error("Geometria non valida.")]
    Corrupt,
    #[error("La mesh supera il limite di triangoli ({0}).")]
    TriangleLimit(u64),
}

type MeshResult<T> = Result<T, MeshError>;
type Vertex = [f32; 3];

#[derive(Debug)]
pub struct NormalizedMesh {
    positions: Vec<Vertex>,
    normals: Vec<Vertex>,
    bbox: Vertex,
}

impl NormalizedMesh {
    pub fn positions(&self) -> &[[f32; 3]] {
        &self.positions
    }
    pub fn normals(&self) -> &[[f32; 3]] {
        &self.normals
    }
    pub fn triangle_count(&self) -> u32 {
        (self.positions.len() / 3) as u32
    }
    pub fn bbox_mm(&self) -> [f32; 3] {
        self.bbox
    }
    pub fn hero_score(&self) -> f64 {
        self.bbox
            .map(|n| f64::from(n).powi(2))
            .iter()
            .sum::<f64>()
            .sqrt()
            * f64::from(self.triangle_count())
    }

    pub fn msh1_bytes(&self) -> MeshResult<Vec<u8>> {
        let count = u32::try_from(self.positions.len()).map_err(|_| MeshError::Corrupt)?;
        let bytes = self
            .positions
            .len()
            .checked_mul(24)
            .and_then(|n| n.checked_add(28))
            .ok_or(MeshError::Corrupt)?;
        let mut out = Vec::new();
        out.try_reserve_exact(bytes)
            .map_err(|_| MeshError::Corrupt)?;
        out.extend(b"MSH1");
        out.extend(1_u32.to_le_bytes());
        out.extend(self.triangle_count().to_le_bytes());
        for value in self.bbox {
            out.extend(value.to_le_bytes());
        }
        out.extend(count.to_le_bytes());
        for value in self.positions.iter().chain(&self.normals).flatten() {
            out.extend(value.to_le_bytes());
        }
        Ok(out)
    }
}

pub fn is_mesh_ext(ext: &str) -> bool {
    matches!(ext, "stl" | "obj" | "ply" | "glb" | "3mf")
}

pub(crate) fn is_sliced_3mf_name(ext: &str, filename: &str) -> bool {
    const SUFFIX: &[u8; 10] = b".gcode.3mf";
    ext == "3mf"
        && filename
            .as_bytes()
            .last_chunk::<{ SUFFIX.len() }>()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(SUFFIX))
}

pub fn parse_mesh(ext: &str, bytes: &[u8], triangle_limit: u64) -> MeshResult<NormalizedMesh> {
    let mut mesh = MeshBuilder {
        positions: Vec::new(),
        normals: Vec::new(),
        limit: triangle_limit.min(MAX_VIEWER_TRIANGLES),
    };
    match ext {
        "stl" => stl::parse(bytes, &mut mesh)?,
        "obj" => obj::parse(bytes, &mut mesh)?,
        "ply" => ply::parse(bytes, &mut mesh)?,
        "glb" => glb::parse(bytes, &mut mesh)?,
        "3mf" => threemf::parse(bytes, &mut mesh)?,
        _ => return Err(MeshError::Unsupported),
    }
    mesh.finish()
}

struct MeshBuilder {
    positions: Vec<Vertex>,
    normals: Vec<Vertex>,
    limit: u64,
}

impl MeshBuilder {
    fn budget(&self, additional: u64) -> MeshResult<()> {
        let total = (self.positions.len() as u64 / 3)
            .checked_add(additional)
            .ok_or(MeshError::Corrupt)?;
        if total > self.limit {
            Err(MeshError::TriangleLimit(total))
        } else {
            Ok(())
        }
    }

    fn push(&mut self, positions: [Vertex; 3]) -> MeshResult<()> {
        self.budget(1)?;
        if !positions.iter().flatten().all(|coord| coord.is_finite()) {
            return Err(MeshError::Corrupt);
        }
        let edge = |i: usize| {
            std::array::from_fn::<_, 3, _>(|j| {
                f64::from(positions[i][j]) - f64::from(positions[0][j])
            })
        };
        let a = edge(1);
        let b = edge(2);
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len = cross.iter().map(|n| n * n).sum::<f64>().sqrt();
        if len == 0.0 {
            return Ok(());
        }
        self.positions
            .try_reserve(3)
            .map_err(|_| MeshError::Corrupt)?;
        self.normals
            .try_reserve(3)
            .map_err(|_| MeshError::Corrupt)?;
        self.positions.extend(positions);
        self.normals.extend([cross.map(|n| (n / len) as f32); 3]);
        Ok(())
    }

    fn finish(mut self) -> MeshResult<NormalizedMesh> {
        let mut lo = *self.positions.first().ok_or(MeshError::Corrupt)?;
        let mut hi = lo;
        for vertex in &self.positions {
            for i in 0..3 {
                lo[i] = lo[i].min(vertex[i]);
                hi[i] = hi[i].max(vertex[i]);
            }
        }
        let bbox = std::array::from_fn(|i| hi[i] - lo[i]);
        if !bbox.iter().all(|n| n.is_finite()) || bbox == [0.; 3] {
            return Err(MeshError::Corrupt);
        }
        let center: Vertex = std::array::from_fn(|i| lo[i].midpoint(hi[i]));
        for vertex in &mut self.positions {
            for i in 0..3 {
                vertex[i] -= center[i];
            }
        }
        Ok(NormalizedMesh {
            positions: self.positions,
            normals: self.normals,
            bbox,
        })
    }
}

// Column-major, with translations in column 3.
type Matrix = [[f32; 4]; 4];
const IDENTITY: Matrix = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

fn multiply(lhs: Matrix, rhs: Matrix) -> Matrix {
    std::array::from_fn(|col| {
        std::array::from_fn(|row| (0..4).map(|k| lhs[k][row] * rhs[col][k]).sum())
    })
}

fn transform(matrix: Matrix, vertex: Vertex) -> Vertex {
    std::array::from_fn(|i| {
        matrix[0][i] * vertex[0]
            + matrix[1][i] * vertex[1]
            + matrix[2][i] * vertex[2]
            + matrix[3][i]
    })
}
