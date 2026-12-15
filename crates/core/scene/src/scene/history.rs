use super::*;
impl Scene {
    pub fn disable_history(&mut self) {
        self.max_undo = 0;
    }

    pub fn push_undo(&mut self, label: impl Into<String>) {
        if self.max_undo == 0 {
            return;
        }
        if self.undo_stack.len() >= self.max_undo {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(HistorySnapshot {
            label: label.into(),
            data: self.data.clone(),
        });
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> Result<String, String> {
        let snap = self.undo_stack.pop().ok_or("Nothing to undo")?;
        self.redo_stack.push(HistorySnapshot {
            label: snap.label.clone(),
            data: self.data.clone(),
        });
        self.data = snap.data;
        self.cache = Default::default();
        Ok(snap.label)
    }

    pub fn redo(&mut self) -> Result<String, String> {
        let snap = self.redo_stack.pop().ok_or("Nothing to redo")?;
        self.undo_stack.push(HistorySnapshot {
            label: snap.label.clone(),
            data: self.data.clone(),
        });
        self.data = snap.data;
        self.cache = Default::default();
        Ok(snap.label)
    }

    pub fn save_checkpoint(&mut self, name: &str) {
        self.checkpoints.insert(name.to_string(), self.data.clone());
    }

    pub fn restore_checkpoint(&mut self, name: &str) -> Result<(), String> {
        let snap = self
            .checkpoints
            .get(name)
            .cloned()
            .ok_or_else(|| format!("Checkpoint '{}' not found", name))?;
        self.push_undo(format!("restore:{}", name));
        self.data = snap;
        self.cache = Default::default();
        Ok(())
    }

    pub fn rebuild_all_caches(&mut self) {
        self.cache = Default::default();
        for obj in &mut self.data.objects {
            if let ObjectData::Mesh { mesh } = &mut obj.data {
                mesh.rebuild_caches();
            }
        }
    }
}
