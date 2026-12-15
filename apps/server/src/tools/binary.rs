use meteor::{bmesh::RenderMesh, scene::ViewportScenePayload};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

#[derive(Default)]
pub(super) struct MeshStore {
    current: HashMap<String, Arc<Chunk>>,
    serial: u64,
}
pub(super) struct Chunk {
    mesh: Arc<RenderMesh>,
    revision: String,
    encoded: OnceLock<Arc<[u8]>>,
}
impl MeshStore {
    pub fn publish(&mut self, scene: &mut ViewportScenePayload) {
        let mut current = HashMap::new();
        for obj in &mut scene.objects {
            for modifier in &mut obj.modifiers {
                if let meteor::modifiers::Modifier::Multires {
                    masks,
                    displacements,
                    ..
                } = modifier
                {
                    *masks = Default::default();
                    *displacements = Default::default();
                }
            }
            let Some(mesh) = obj.render_mesh.take() else {
                continue;
            };
            let chunk = self
                .current
                .remove(&obj.name)
                .filter(|c| Arc::ptr_eq(&mesh, &c.mesh))
                .unwrap_or_else(|| {
                    self.serial += 1;
                    Arc::new(Chunk {
                        mesh,
                        revision: self.serial.to_string(),
                        encoded: OnceLock::new(),
                    })
                });
            obj.mesh_rev = Some(chunk.revision.clone());
            current.insert(obj.name.clone(), chunk);
        }
        self.current = current;
    }
    pub fn lookup(&self, path: &str) -> Option<Arc<Chunk>> {
        let (name, rev) = path.strip_suffix(".bin")?.rsplit_once('/')?;
        let mut bytes = Vec::new();
        let mut iter = name.bytes();
        while let Some(c) = iter.next() {
            bytes.push(if c == b'%' {
                let hex = [iter.next()?, iter.next()?];
                u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
            } else {
                c
            });
        }
        self.current
            .get(std::str::from_utf8(&bytes).ok()?)
            .filter(|c| c.revision == rev)
            .cloned()
    }
}
impl Chunk {
    pub fn bytes(&self) -> Arc<[u8]> {
        self.encoded
            .get_or_init(|| encode(&self.mesh).into())
            .clone()
    }
}

// MET1, then scalar counts in little endian. Keep byte flags last for alignment.
pub(super) fn encode(m: &RenderMesh) -> Vec<u8> {
    let counts = [
        m.positions.len() * 3,
        m.normals.len() * 3,
        m.uvs.len() * 2,
        m.masks.len(),
        m.curvatures.len(),
        m.source_vert_ids.len(),
        m.indices.len(),
        m.material_indices.len(),
        m.wire_edges.len() * 2,
        m.wire_positions.len() * 3,
        m.vert_positions.len() * 3,
        m.vert_masks.len(),
        m.face_selected.len(),
        m.wire_selected.len(),
        m.vert_selected.len(),
    ];
    let mut out = Vec::with_capacity(
        68 + 4 * counts[..12].iter().sum::<usize>() + counts[12..].iter().sum::<usize>(),
    );
    out.extend_from_slice(b"MET1");
    out.extend_from_slice(&u32::from(m.closed).to_le_bytes());
    for n in counts {
        out.extend_from_slice(&(n as u32).to_le_bytes())
    }
    for a in [
        m.positions.as_flattened(),
        m.normals.as_flattened(),
        m.uvs.as_flattened(),
        &m.masks,
        &m.curvatures,
    ] {
        for x in a {
            out.extend_from_slice(&x.to_le_bytes())
        }
    }
    for x in m.source_vert_ids.iter().chain(&m.indices) {
        out.extend_from_slice(&x.to_le_bytes())
    }
    for &x in &m.material_indices {
        out.extend_from_slice(&(x as u32).to_le_bytes())
    }
    for x in m.wire_edges.as_flattened() {
        out.extend_from_slice(&x.to_le_bytes())
    }
    for a in [
        m.wire_positions.as_flattened(),
        m.vert_positions.as_flattened(),
        &m.vert_masks,
    ] {
        for x in a {
            out.extend_from_slice(&x.to_le_bytes())
        }
    }
    for a in [&m.face_selected, &m.wire_selected, &m.vert_selected] {
        out.extend(a.iter().map(|&v| v as u8))
    }
    out
}
