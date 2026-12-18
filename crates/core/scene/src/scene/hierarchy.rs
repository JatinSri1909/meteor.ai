use super::*;

#[derive(Debug, Clone, Default)]
pub struct ObjectTransformUpdate {
    pub location: Option<[f32; 3]>,
    pub rotation_deg: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
    pub delta: bool,
    pub visible: Option<bool>,
    pub parent: Option<Option<String>>,
    pub keep_transform: bool,
}

struct ReparentPlan {
    name: String,
    new_parent: Option<String>,
    location: [f32; 3],
    rotation_deg: [f32; 3],
    scale: [f32; 3],
    loc_keyframe_delta: Option<[f32; 3]>,
}

fn upper_3x3_matches(a: &Mat4, b: &Mat4, tol: f32) -> bool {
    for c in 0..3 {
        for r in 0..3 {
            if (a.cols[c][r] - b.cols[c][r]).abs() > tol {
                return false;
            }
        }
    }
    true
}

impl Scene {
    /// Returns true if `name` and every ancestor in its `parent` chain are visible.
    pub fn is_object_visible(&self, name: &str) -> bool {
        let mut curr = Some(name);
        let mut guard = 0usize;
        let limit = self.data.objects.len() + 1;
        while let Some(cname) = curr {
            if guard >= limit {
                return false;
            }
            guard += 1;
            let Some(obj) = self.find_object(cname) else {
                return false;
            };
            if !obj.visible {
                return false;
            }
            curr = obj.parent.as_deref();
        }
        true
    }

    fn has_object_transform_tracks(&self, name: &str) -> (bool, bool, bool) {
        let mut loc = false;
        let mut rot = false;
        let mut scl = false;
        for tr in &self.data.animation.tracks {
            if tr.keyframes.is_empty() {
                continue;
            }
            match &tr.target {
                AnimationTarget::ObjectLocation { object } if object == name => loc = true,
                AnimationTarget::ObjectRotation { object } if object == name => rot = true,
                AnimationTarget::ObjectScale { object } if object == name => scl = true,
                _ => {}
            }
        }
        (loc, rot, scl)
    }

    fn ancestors_have_transform_tracks(&self, start: Option<&str>) -> bool {
        let mut curr = start;
        let mut guard = 0usize;
        let limit = self.data.objects.len() + 1;
        while let Some(cname) = curr {
            if guard >= limit {
                break;
            }
            guard += 1;
            let (l, r, s) = self.has_object_transform_tracks(cname);
            if l || r || s {
                return true;
            }
            curr = self.find_object(cname).and_then(|o| o.parent.as_deref());
        }
        false
    }

    fn object_is_ancestor_of(&self, potential_ancestor: &str, node: &str) -> bool {
        let mut curr = self.find_object(node).and_then(|o| o.parent.as_deref());
        let mut guard = 0usize;
        let limit = self.data.objects.len() + 1;
        while let Some(anc) = curr {
            if anc == potential_ancestor {
                return true;
            }
            guard += 1;
            if guard >= limit {
                break;
            }
            curr = self.find_object(anc).and_then(|o| o.parent.as_deref());
        }
        false
    }

    fn plan_reparent(
        &self,
        child: &str,
        new_parent: Option<&str>,
        new_parent_world_override: Option<Mat4>,
        keep_transform: bool,
    ) -> Result<ReparentPlan, String> {
        let obj = self
            .find_object(child)
            .ok_or_else(|| format!("Object '{}' not found", child))?;

        if let Some(p) = new_parent {
            if p == child {
                return Err(format!("Object '{}' cannot be its own parent", child));
            }
            if new_parent_world_override.is_none() {
                if self.find_object(p).is_none() {
                    return Err(format!("Parent object '{}' not found", p));
                }
                if p == child || self.object_is_ancestor_of(child, p) {
                    return Err(format!(
                        "Setting parent '{}' on '{}' would create a hierarchy cycle",
                        p, child
                    ));
                }
            }
        }

        let old_parent = obj.parent.as_deref();
        if !keep_transform || (old_parent == new_parent && new_parent_world_override.is_none()) {
            return Ok(ReparentPlan {
                name: child.to_string(),
                new_parent: new_parent.map(|s| s.to_string()),
                location: obj.location,
                rotation_deg: obj.rotation_deg,
                scale: obj.scale,
                loc_keyframe_delta: None,
            });
        }

        let old_parent_world = old_parent
            .map(|p| self.object_world_matrix(p))
            .unwrap_or(Mat4::IDENTITY);
        let new_parent_world = match new_parent_world_override {
            Some(m) => m,
            None => new_parent
                .map(|p| self.object_world_matrix(p))
                .unwrap_or(Mat4::IDENTITY),
        };
        let new_parent_inv = new_parent_world
            .inverse()
            .ok_or_else(|| "Target parent has a non-invertible transform".to_string())?;
        let child_world = self.object_world_matrix(child);
        let local_mat = new_parent_inv * child_world;
        let (loc, rot, scl) = local_mat.try_decompose_trs(1e-3)?;

        let (has_loc, has_rot, has_scl) = self.has_object_transform_tracks(child);
        if self.ancestors_have_transform_tracks(old_parent)
            || self.ancestors_have_transform_tracks(new_parent)
        {
            return Err(format!(
                "Cannot preserve world transform when reparenting '{}' across animated parent hierarchies",
                child
            ));
        }
        let mut loc_keyframe_delta = None;
        if has_loc || has_rot || has_scl {
            if upper_3x3_matches(&old_parent_world, &new_parent_world, 1e-4) {
                if has_loc {
                    let old_origin_in_new = new_parent_inv
                        .transform_point(old_parent_world.transform_point(Vec3::ZERO));
                    loc_keyframe_delta = Some(old_origin_in_new.to_array());
                }
            } else {
                return Err(format!(
                    "Cannot preserve animated playback when reparenting '{}' across rotated or scaled parents",
                    child
                ));
            }
        }

        Ok(ReparentPlan {
            name: child.to_string(),
            new_parent: new_parent.map(|s| s.to_string()),
            location: loc.to_array(),
            rotation_deg: rot.to_array(),
            scale: scl.to_array(),
            loc_keyframe_delta,
        })
    }

    fn apply_reparent_plan(&mut self, plan: ReparentPlan) {
        if let Some(obj) = self.find_object_mut(&plan.name) {
            obj.parent = plan.new_parent;
            obj.location = plan.location;
            obj.rotation_deg = plan.rotation_deg;
            obj.scale = plan.scale;
        }
        if let Some(delta) = plan.loc_keyframe_delta {
            for tr in &mut self.data.animation.tracks {
                if matches!(&tr.target, AnimationTarget::ObjectLocation { object } if object == &plan.name)
                {
                    for kf in &mut tr.keyframes {
                        if kf.value.len() >= 3 {
                            kf.value[0] += delta[0];
                            kf.value[1] += delta[1];
                            kf.value[2] += delta[2];
                        }
                    }
                }
            }
        }
    }

    pub fn select_objects(
        &mut self,
        objects: &[String],
        active: Option<&str>,
        action: &str,
    ) -> Result<(), String> {
        for name in objects {
            if self.find_object(name).is_none() {
                return Err(format!("Object '{}' not found", name));
            }
        }
        if let Some(act) = active {
            if self.find_object(act).is_none() {
                return Err(format!("Object '{}' not found", act));
            }
        }

        match action {
            "clear" => {
                self.data.selected_objects.clear();
                self.data.active_object = None;
            }
            "set" => {
                let mut next = Vec::with_capacity(objects.len());
                for name in objects {
                    if !next.contains(name) {
                        next.push(name.clone());
                    }
                }
                self.data.active_object = active
                    .filter(|a| next.iter().any(|s| s == *a))
                    .map(|s| s.to_string())
                    .or_else(|| next.last().cloned());
                self.data.selected_objects = next;
            }
            "add" => {
                for name in objects {
                    if !self.data.selected_objects.contains(name) {
                        self.data.selected_objects.push(name.clone());
                    }
                }
                if let Some(act) =
                    active.filter(|a| self.data.selected_objects.iter().any(|s| s == *a))
                {
                    self.data.active_object = Some(act.to_string());
                } else if let Some(last) = objects.last() {
                    self.data.active_object = Some(last.clone());
                }
            }
            "remove" => {
                self.data.selected_objects.retain(|s| !objects.contains(s));
                if let Some(act) = &self.data.active_object {
                    if !self.data.selected_objects.contains(act) {
                        self.data.active_object = self.data.selected_objects.last().cloned();
                    }
                }
            }
            "toggle" => {
                let mut last_added = None;
                for name in objects {
                    if let Some(pos) = self.data.selected_objects.iter().position(|s| s == name) {
                        self.data.selected_objects.remove(pos);
                    } else {
                        self.data.selected_objects.push(name.clone());
                        last_added = Some(name.clone());
                    }
                }
                if let Some(act) =
                    active.filter(|a| self.data.selected_objects.iter().any(|s| s == *a))
                {
                    self.data.active_object = Some(act.to_string());
                } else if let Some(added) = last_added {
                    self.data.active_object = Some(added);
                } else if let Some(act) = &self.data.active_object {
                    if !self.data.selected_objects.contains(act) {
                        self.data.active_object = self.data.selected_objects.last().cloned();
                    }
                }
            }
            _ => return Err(format!("Unknown selection action '{}'", action)),
        }
        Ok(())
    }

    pub fn update_object_transform(
        &mut self,
        name: &str,
        update: ObjectTransformUpdate,
    ) -> Result<(), String> {
        let obj = self
            .find_object(name)
            .ok_or_else(|| format!("Object '{}' not found", name))?;

        let plan = if let Some(ref next_parent) = update.parent {
            Some(self.plan_reparent(name, next_parent.as_deref(), None, update.keep_transform)?)
        } else {
            None
        };

        let (mut loc, mut rot, mut scl) = match &plan {
            Some(p) => (p.location, p.rotation_deg, p.scale),
            None => (obj.location, obj.rotation_deg, obj.scale),
        };
        let mut vis = obj.visible;

        if let Some(v) = update.location {
            if update.delta {
                for (d, s) in loc.iter_mut().zip(v.iter()) {
                    *d += *s;
                }
            } else {
                loc = v;
            }
        }
        if let Some(v) = update.rotation_deg {
            if update.delta {
                for (d, s) in rot.iter_mut().zip(v.iter()) {
                    *d += *s;
                }
            } else {
                rot = v;
            }
        }
        if let Some(v) = update.scale {
            if update.delta {
                for (d, s) in scl.iter_mut().zip(v.iter()) {
                    *d *= *s;
                }
            } else {
                scl = v;
            }
        }
        if let Some(v) = update.visible {
            vis = v;
        }

        // Phase 2: single atomic undo + infallible apply
        self.push_undo(format!("object_transform:{}", name));
        if let Some(mut p) = plan {
            p.location = loc;
            p.rotation_deg = rot;
            p.scale = scl;
            self.apply_reparent_plan(p);
        } else if let Some(obj_mut) = self.find_object_mut(name) {
            obj_mut.location = loc;
            obj_mut.rotation_deg = rot;
            obj_mut.scale = scl;
        }
        if let Some(obj_mut) = self.find_object_mut(name) {
            obj_mut.visible = vis;
        }
        Ok(())
    }

    pub fn set_object_parent(
        &mut self,
        child: &str,
        parent: Option<&str>,
        keep_transform: bool,
    ) -> Result<(), String> {
        let plan = self.plan_reparent(child, parent, None, keep_transform)?;
        self.push_undo(format!("reparent:{}", child));
        self.apply_reparent_plan(plan);
        Ok(())
    }

    pub fn group_objects(
        &mut self,
        objects: &[String],
        name: Option<&str>,
    ) -> Result<String, String> {
        if objects.is_empty() {
            return Err("Select at least one object to group".into());
        }
        let mut unique = Vec::with_capacity(objects.len());
        for obj_name in objects {
            if self.find_object(obj_name).is_none() {
                return Err(format!("Object '{}' not found", obj_name));
            }
            if !unique.contains(obj_name) {
                unique.push(obj_name.clone());
            }
        }

        // Keep only top-most selected objects so nested hierarchies inside selection stay intact.
        let top_members: Vec<String> = unique
            .iter()
            .filter(|cand| {
                !unique
                    .iter()
                    .any(|other| other != *cand && self.object_is_ancestor_of(other, cand))
            })
            .cloned()
            .collect();

        let first_parent = self.find_object(&top_members[0]).unwrap().parent.clone();
        let common_parent = if top_members
            .iter()
            .all(|m| self.find_object(m).unwrap().parent == first_parent)
        {
            first_parent
        } else {
            None
        };

        // Compute group world center from evaluated AABBs (or world origins for non-meshes).
        let mut bounds = Aabb::empty();
        for m in &top_members {
            let wm = self.object_world_matrix(m);
            if let Some(eval) = self.evaluated_mesh(m) {
                for v in eval.verts.iter().flatten() {
                    bounds.expand_point(wm.transform_point(v.pos));
                }
            } else {
                bounds.expand_point(wm.transform_point(Vec3::ZERO));
            }
        }
        let world_center = if bounds.is_valid() {
            bounds.center()
        } else {
            Vec3::ZERO
        };

        let common_parent_world = common_parent
            .as_deref()
            .map(|p| self.object_world_matrix(p))
            .unwrap_or(Mat4::IDENTITY);
        let common_parent_inv = common_parent_world
            .inverse()
            .ok_or_else(|| "Common parent has a non-invertible transform".to_string())?;
        let group_local_loc = common_parent_inv.transform_point(world_center);
        let group_world = common_parent_world * Mat4::translation(group_local_loc);
        let group_name = self.unique_name(name.unwrap_or("Group"));

        // Validate every member reparent before mutating scene or history.
        let mut plans = Vec::with_capacity(top_members.len());
        for m in &top_members {
            plans.push(self.plan_reparent(m, Some(&group_name), Some(group_world), true)?);
        }
        let insert_idx = top_members
            .iter()
            .filter_map(|m| self.object_index(m))
            .min()
            .unwrap_or(self.data.objects.len());

        // Phase 2: single atomic undo + infallible apply
        self.push_undo(format!("group:{}", group_name));
        self.data.objects.insert(
            insert_idx,
            SceneObject {
                name: group_name.clone(),
                data: ObjectData::Empty,
                parent: common_parent,
                location: group_local_loc.to_array(),
                rotation_deg: [0.0, 0.0, 0.0],
                scale: [1.0, 1.0, 1.0],
                visible: true,
                modifiers: Vec::new(),
                materials: Vec::new(),
                geometry_graph: None,
            },
        );
        for plan in plans {
            self.apply_reparent_plan(plan);
        }
        self.data.active_object = Some(group_name.clone());
        self.data.selected_objects = vec![group_name.clone()];
        Ok(group_name)
    }

    pub fn ungroup_object(&mut self, group_name: &str) -> Result<Vec<String>, String> {
        let group_idx = self
            .object_index(group_name)
            .ok_or_else(|| format!("Object '{}' not found", group_name))?;
        let group_parent = self.data.objects[group_idx].parent.clone();
        let is_empty_group = matches!(self.data.objects[group_idx].data, ObjectData::Empty);

        let children: Vec<String> = self
            .data
            .objects
            .iter()
            .filter(|o| o.parent.as_deref() == Some(group_name))
            .map(|o| o.name.clone())
            .collect();

        if children.is_empty() && !is_empty_group {
            return Err(format!(
                "Object '{}' has no children to ungroup",
                group_name
            ));
        }

        let mut plans = Vec::with_capacity(children.len());
        for child in &children {
            plans.push(self.plan_reparent(child, group_parent.as_deref(), None, true)?);
        }

        let remove_group = is_empty_group && !self.has_instances(group_name);

        // Phase 2: single atomic undo + infallible apply
        self.push_undo(format!("ungroup:{}", group_name));
        for plan in plans {
            self.apply_reparent_plan(plan);
        }
        if remove_group {
            if let Some(idx) = self.object_index(group_name) {
                self.data.objects.remove(idx);
            }
            self.evict(group_name);
            for members in self.data.collections.values_mut() {
                members.retain(|m| m != group_name);
            }
            if self.data.active_camera.as_deref() == Some(group_name) {
                self.data.active_camera = None;
            }
        }
        if children.is_empty() {
            self.data.selected_objects.retain(|s| s != group_name);
            if self.data.active_object.as_deref() == Some(group_name) {
                self.data.active_object = self.data.objects.first().map(|o| o.name.clone());
            }
        } else {
            self.data.selected_objects = children.clone();
            self.data.active_object = children.first().cloned();
        }
        Ok(children)
    }

    pub fn rename_object(&mut self, old_name: &str, new_name: &str) -> Result<String, String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Object name cannot be empty".into());
        }
        if self.find_object(old_name).is_none() {
            return Err(format!("Object '{}' not found", old_name));
        }
        if trimmed == old_name {
            return Ok(old_name.to_string());
        }
        if self.find_object(trimmed).is_some() {
            return Err(format!("Object '{}' already exists", trimmed));
        }

        self.push_undo(format!("rename:{}->{}", old_name, trimmed));
        let next = trimmed.to_string();
        for obj in &mut self.data.objects {
            if obj.name == old_name {
                obj.name = next.clone();
            }
            if obj.parent.as_deref() == Some(old_name) {
                obj.parent = Some(next.clone());
            }
            if let ObjectData::Instance { source } = &mut obj.data {
                if source == old_name {
                    *source = next.clone();
                }
            }
            for m in &mut obj.modifiers {
                match m {
                    Modifier::Boolean { target_object, .. } if target_object == old_name => {
                        *target_object = next.clone();
                    }
                    Modifier::Armature { armature, .. } if armature == old_name => {
                        *armature = next.clone();
                    }
                    _ => {}
                }
            }
        }
        for members in self.data.collections.values_mut() {
            for m in members.iter_mut() {
                if m == old_name {
                    *m = next.clone();
                }
            }
        }
        if self.data.active_object.as_deref() == Some(old_name) {
            self.data.active_object = Some(next.clone());
        }
        if self.data.active_camera.as_deref() == Some(old_name) {
            self.data.active_camera = Some(next.clone());
        }
        for s in &mut self.data.selected_objects {
            if s == old_name {
                *s = next.clone();
            }
        }
        for tr in &mut self.data.animation.tracks {
            match &mut tr.target {
                AnimationTarget::ObjectLocation { object }
                | AnimationTarget::ObjectRotation { object }
                | AnimationTarget::ObjectScale { object }
                | AnimationTarget::ShapeKeyValue { object, .. }
                    if object == old_name =>
                {
                    *object = next.clone();
                }
                AnimationTarget::BoneLocation { armature, .. }
                | AnimationTarget::BoneRotation { armature, .. }
                | AnimationTarget::BoneScale { armature, .. }
                    if armature == old_name =>
                {
                    *armature = next.clone();
                }
                _ => {}
            }
        }
        self.evict(old_name);
        Ok(next)
    }

    pub fn reorder_objects(
        &mut self,
        objects: &[String],
        parent: Option<&str>,
        before: Option<&str>,
        keep_transform: bool,
    ) -> Result<(), String> {
        if objects.is_empty() {
            return Err("No objects specified for reorder".into());
        }
        let mut unique = Vec::with_capacity(objects.len());
        for name in objects {
            if self.find_object(name).is_none() {
                return Err(format!("Object '{}' not found", name));
            }
            if !unique.contains(name) {
                unique.push(name.clone());
            }
        }
        if let Some(p) = parent {
            if unique.iter().any(|u| u == p) {
                return Err("Cannot parent an object to itself".into());
            }
            if self.find_object(p).is_none() {
                return Err(format!("Parent object '{}' not found", p));
            }
        }
        if let Some(b) = before {
            if self.find_object(b).is_none() {
                return Err(format!("Target sibling '{}' not found", b));
            }
        }

        let mut plans = Vec::with_capacity(unique.len());
        for name in &unique {
            plans.push(self.plan_reparent(name, parent, None, keep_transform)?);
        }

        // Phase 2: single atomic undo + infallible apply
        self.push_undo("reorder");
        for plan in plans {
            self.apply_reparent_plan(plan);
        }

        let move_set: HashSet<String> = unique.iter().cloned().collect();
        let mut moved = Vec::with_capacity(unique.len());
        let mut remaining = Vec::with_capacity(self.data.objects.len());
        for obj in self.data.objects.drain(..) {
            if move_set.contains(&obj.name) {
                moved.push(obj);
            } else {
                remaining.push(obj);
            }
        }

        let insert_idx = if let Some(b) = before.filter(|b| !move_set.contains(*b)) {
            remaining
                .iter()
                .position(|o| o.name == b)
                .unwrap_or(remaining.len())
        } else if let Some(p) = parent {
            remaining
                .iter()
                .rposition(|o| o.parent.as_deref() == Some(p))
                .map(|i| i + 1)
                .or_else(|| remaining.iter().position(|o| o.name == p).map(|i| i + 1))
                .unwrap_or(remaining.len())
        } else {
            remaining.len()
        };

        remaining.splice(insert_idx..insert_idx, moved);
        self.data.objects = remaining;
        Ok(())
    }

    pub fn delete_objects(
        &mut self,
        objects: &[String],
        recursive: bool,
    ) -> Result<Vec<String>, String> {
        if objects.is_empty() {
            return Err("No objects specified for deletion".into());
        }
        for name in objects {
            if self.find_object(name).is_none() {
                return Err(format!("Object '{}' not found", name));
            }
        }

        let mut to_delete: HashSet<String> = objects.iter().cloned().collect();
        if recursive {
            let mut added = true;
            while added {
                added = false;
                for obj in &self.data.objects {
                    if !to_delete.contains(&obj.name)
                        && obj.parent.as_ref().is_some_and(|p| to_delete.contains(p))
                    {
                        to_delete.insert(obj.name.clone());
                        added = true;
                    }
                }
            }
        }

        for obj in &self.data.objects {
            if !to_delete.contains(&obj.name) {
                if let ObjectData::Instance { source } = &obj.data {
                    if to_delete.contains(source) {
                        return Err("Remove linked instances first".into());
                    }
                }
            }
        }

        let deleted: Vec<String> = self
            .data
            .objects
            .iter()
            .filter(|o| to_delete.contains(&o.name))
            .map(|o| o.name.clone())
            .collect();

        // Phase 2: single atomic undo
        self.push_undo(if deleted.len() == 1 {
            format!("delete_object:{}", deleted[0])
        } else {
            format!("delete_objects:{}", deleted.len())
        });

        for members in self.data.collections.values_mut() {
            members.retain(|m| !to_delete.contains(m));
        }
        self.data.objects.retain(|o| !to_delete.contains(&o.name));
        for name in &deleted {
            self.evict(name);
        }
        for o in &mut self.data.objects {
            if o.parent.as_ref().is_some_and(|p| to_delete.contains(p)) {
                o.parent = None;
            }
        }
        self.data
            .selected_objects
            .retain(|s| !to_delete.contains(s));
        if self
            .data
            .active_camera
            .as_ref()
            .is_some_and(|c| to_delete.contains(c))
        {
            self.data.active_camera = None;
        }
        if self
            .data
            .active_object
            .as_ref()
            .is_some_and(|a| to_delete.contains(a))
        {
            self.data.active_object = self.data.objects.first().map(|o| o.name.clone());
            if self.data.active_object.is_none() {
                self.data.mode = InteractionMode::Object;
            }
        }
        Ok(deleted)
    }
}
