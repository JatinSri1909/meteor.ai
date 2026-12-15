use super::*;
impl Scene {
    pub fn set_collection_parent(
        &mut self,
        child: &str,
        parent: Option<&str>,
    ) -> Result<(), String> {
        if !self.data.collections.contains_key(child) {
            return Err(format!("Collection '{}' not found", child));
        }
        if let Some(p) = parent {
            if p == child {
                return Err(format!("Collection '{}' cannot be its own parent", child));
            }
            if !self.data.collections.contains_key(p) {
                return Err(format!("Parent collection '{}' not found", p));
            }
            // Cycle detection: walk ancestors of `p`
            let mut curr = Some(p);
            let mut guard = 0usize;
            while let Some(anc) = curr {
                if anc == child {
                    return Err(format!(
                        "Setting parent '{}' on '{}' would create a collection cycle",
                        p, child
                    ));
                }
                guard += 1;
                if guard > self.data.collections.len() + 1 {
                    break;
                }
                curr = self.data.collection_parents.get(anc).map(|s| s.as_str());
            }
        }
        self.push_undo(format!("set_collection_parent:{}", child));
        if let Some(p) = parent {
            self.data
                .collection_parents
                .insert(child.to_string(), p.to_string());
        } else {
            self.data.collection_parents.remove(child);
        }
        Ok(())
    }

    pub fn collection_descendants(&self, root: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut queue = vec![root.to_string()];
        visited.insert(root.to_string());
        while let Some(curr) = queue.pop() {
            let mut children: Vec<String> = self
                .data
                .collection_parents
                .iter()
                .filter_map(|(ch, par)| if par == &curr { Some(ch.clone()) } else { None })
                .collect();
            children.sort();
            for ch in children {
                if visited.insert(ch.clone()) {
                    out.push(ch.clone());
                    queue.push(ch);
                }
            }
        }
        out
    }

    pub fn collection_members_recursive(&self, root: &str) -> Vec<String> {
        let mut cols = vec![root.to_string()];
        cols.extend(self.collection_descendants(root));
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        for c in cols {
            if let Some(objs) = self.data.collections.get(&c) {
                for name in objs {
                    if seen.insert(name.clone()) {
                        members.push(name.clone());
                    }
                }
            }
        }
        members
    }
}
