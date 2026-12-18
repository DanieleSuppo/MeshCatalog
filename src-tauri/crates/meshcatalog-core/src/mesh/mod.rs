//! Bounded mesh parsing shared by the renderer and viewer.

mod glb;
mod obj;
mod ply;
mod stl;
pub(crate) mod threemf;
pub mod viewer_loader;

use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub const AUTOMATIC_TRIANGLE_LIMIT: u64 = 3_000_000;
const DIRECT_VIEWER_TRIANGLES: u64 = 15_000_000;

#[derive(Debug, Error)]
pub enum MeshError {
    #[error("Formato mesh non supportato.")]
    Unsupported,
    #[error("Il contenuto decompresso supera il limite di sicurezza.")]
    TooLarge,
    #[error("Geometria non valida.")]
    Corrupt,
    #[error("La mesh supera il limite di triangoli ({0}).")]
    TriangleLimit(u64),
    #[error("Operazione annullata.")]
    Cancelled,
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
        self.encode_msh1(None)
    }

    fn encode_msh1(&self, cancel: Option<&CancellationToken>) -> MeshResult<Vec<u8>> {
        let (count, bytes) = msh1_layout(self.positions.len() as u64)?;
        let mut out = Vec::new();
        out.try_reserve_exact(bytes)
            .map_err(|_| MeshError::TooLarge)?;
        out.extend(b"MSH1");
        out.extend(1_u32.to_le_bytes());
        out.extend(self.triangle_count().to_le_bytes());
        for value in self.bbox {
            out.extend(value.to_le_bytes());
        }
        out.extend(count.to_le_bytes());
        for (index, vertex) in self.positions.iter().chain(&self.normals).enumerate() {
            if index & 0xFFFF == 0 {
                check_cancel(cancel)?;
            }
            for value in vertex {
                out.extend(value.to_le_bytes());
            }
        }
        Ok(out)
    }
}

fn msh1_layout(vertices: u64) -> MeshResult<(u32, usize)> {
    let count = u32::try_from(vertices).map_err(|_| MeshError::TooLarge)?;
    let size = usize::try_from(count)
        .ok()
        .and_then(|n| n.checked_mul(24)?.checked_add(28))
        .filter(|&n| n <= isize::MAX as usize)
        .ok_or(MeshError::TooLarge)?;
    Ok((count, size))
}

fn check_cancel(cancel: Option<&CancellationToken>) -> MeshResult<()> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(MeshError::Cancelled);
    }
    Ok(())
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
    parse_with_builder(ext, bytes, MeshBuilder::new(triangle_limit))
}

fn parse_with_builder(
    ext: &str,
    bytes: &[u8],
    mut mesh: MeshBuilder,
) -> MeshResult<NormalizedMesh> {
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

type ProgressFn = std::sync::Arc<dyn Fn(u64, Option<u64>) + Send + Sync>;

struct MeshBuilder {
    positions: Vec<Vertex>,
    normals: Vec<Vertex>,
    limit: u64,
    confirmation_limit: Option<u64>,
    confirmation_count: Option<u64>,
    triangles: u64,
    expected_triangles: Option<u64>,
    cancel: Option<tokio_util::sync::CancellationToken>,
    progress: Option<ProgressFn>,
}

impl MeshBuilder {
    fn new(limit: u64) -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            limit,
            confirmation_limit: None,
            confirmation_count: None,
            triangles: 0,
            expected_triangles: None,
            cancel: None,
            progress: None,
        }
    }

    fn for_viewer(confirmed: bool) -> Self {
        Self {
            confirmation_limit: (!confirmed).then_some(DIRECT_VIEWER_TRIANGLES),
            ..Self::new(u64::MAX)
        }
    }

    pub(crate) fn with_viewer_progress(
        mut self,
        expected_triangles: Option<u64>,
        cancel: tokio_util::sync::CancellationToken,
        progress: ProgressFn,
    ) -> Self {
        self.expected_triangles = expected_triangles;
        self.cancel = Some(cancel);
        self.progress = Some(progress);
        self
    }

    pub(super) fn hint_total_triangles(&mut self, total: u64) {
        self.expected_triangles = Some(total);
        if self.confirmation_count.is_none() {
            if let Some(progress) = &self.progress {
                progress(self.triangles, Some(total));
            }
        }
    }

    fn budget(&mut self, additional: u64) -> MeshResult<()> {
        let total = self
            .triangles
            .checked_add(additional)
            .ok_or(MeshError::Corrupt)?;
        if total > self.limit {
            return Err(MeshError::TriangleLimit(total));
        }
        msh1_layout(total.checked_mul(3).ok_or(MeshError::TooLarge)?)?;
        if self.confirmation_limit.is_some_and(|limit| total > limit) {
            // Count the remaining faces without retaining geometry before consent.
            if self.confirmation_count.is_none() {
                self.positions = Vec::new();
                self.normals = Vec::new();
            }
            self.confirmation_count = Some(self.confirmation_count.unwrap_or(0).max(total));
        }
        Ok(())
    }

    fn push(&mut self, positions: [Vertex; 3]) -> MeshResult<()> {
        self.budget(1)?;
        self.triangles += 1;
        if self.triangles & 0xFFFF == 0 {
            check_cancel(self.cancel.as_ref())?;
            if self.confirmation_count.is_none() {
                if let Some(progress) = &self.progress {
                    progress(self.triangles, self.expected_triangles);
                }
            }
        }
        if !positions.iter().flatten().all(|coord| coord.is_finite()) {
            return Ok(());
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
        if self.confirmation_count.is_some() {
            return Ok(());
        }
        self.positions
            .try_reserve(3)
            .map_err(|_| MeshError::TooLarge)?;
        self.normals
            .try_reserve(3)
            .map_err(|_| MeshError::TooLarge)?;
        self.positions.extend(positions);
        self.normals.extend([cross.map(|n| (n / len) as f32); 3]);
        Ok(())
    }

    fn finish(mut self) -> MeshResult<NormalizedMesh> {
        if let Some(count) = self.confirmation_count {
            return Err(MeshError::TriangleLimit(count));
        }
        if let Some(progress) = &self.progress {
            progress(self.triangles, Some(self.triangles));
        }
        let mut lo = *self.positions.first().ok_or(MeshError::Corrupt)?;
        let mut hi = lo;
        for (index, vertex) in self.positions.iter().enumerate() {
            if index & 0xFFFF == 0 {
                check_cancel(self.cancel.as_ref())?;
            }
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
        for (index, vertex) in self.positions.iter_mut().enumerate() {
            if index & 0xFFFF == 0 {
                check_cancel(self.cancel.as_ref())?;
            }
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

#[cfg(test)]
mod viewer_budget_tests {
    use super::*;

    #[test]
    fn viewer_confirms_above_the_direct_limit_without_the_old_cap() {
        let mut direct = MeshBuilder::for_viewer(false);
        assert!(direct.budget(15_000_000).is_ok());
        assert_eq!(direct.confirmation_count, None);
        assert!(direct.budget(15_000_001).is_ok());
        assert_eq!(direct.confirmation_count, Some(15_000_001));
        assert!(direct.budget(25_000_001).is_ok());
        assert_eq!(direct.confirmation_count, Some(25_000_001));

        let mut confirmed = MeshBuilder::for_viewer(true);
        assert!(confirmed.budget(25_000_001).is_ok());
        assert_eq!(confirmed.confirmation_count, None);
    }

    #[test]
    fn viewer_rejects_an_unrepresentable_vertex_count_without_allocating() {
        let mut confirmed = MeshBuilder::for_viewer(true);
        let fits = u64::from(u32::MAX).min(((isize::MAX as usize - 28) / 24) as u64) / 3;
        assert!(confirmed.budget(fits).is_ok());
        assert!(matches!(
            confirmed.budget(fits + 1),
            Err(MeshError::TooLarge)
        ));
    }

    #[test]
    fn streaming_geometry_is_counted_after_crossing_the_confirmation_limit() {
        let mut mesh = MeshBuilder {
            confirmation_limit: Some(1),
            ..MeshBuilder::new(2)
        };
        let triangle = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        mesh.push(triangle).unwrap();
        mesh.push(triangle).unwrap();
        assert!(mesh.positions.is_empty());
        assert!(mesh.normals.is_empty());
        assert!(matches!(
            mesh.push(triangle),
            Err(MeshError::TriangleLimit(3))
        ));
    }
}
