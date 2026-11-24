//! Pure, instance-local XY dragging. Object identity survives BVH permutation.
use std::collections::BTreeMap;
use crate::scene::Scene;

#[derive(Clone, Copy)]
struct Drag {
    object: u32,
    start: [f32; 2],
    before: Option<[f32; 2]>,
}
#[derive(Default)]
pub struct Interaction {
    offsets: BTreeMap<u32, [f32; 2]>,
    selected: Option<u32>,
    drag: Option<Drag>,
}
impl Interaction {
    pub fn offsets(&self) -> &BTreeMap<u32, [f32; 2]> { &self.offsets }
    pub fn selected(&self) -> Option<u32> { self.selected }
    pub fn is_dragging(&self) -> bool { self.drag.is_some() }
    pub fn begin(&mut self, scene: &Scene, point: [f32; 2], radius: f32) -> bool {self.begin_filtered(scene,point,radius,[true;4])}
    pub fn begin_filtered(&mut self, scene: &Scene, point: [f32;2],radius:f32,enabled:[bool;4])->bool {
        if self.drag.is_some() { return false; }
        let Some(object) = scene.pick_ui_filtered(point, radius, enabled) else { return false; };
        self.selected = Some(object);
        self.drag = Some(Drag { object, start: point, before: self.offsets.get(&object).copied() });
        true
    }
    pub fn move_to(&mut self, point: [f32; 2]) -> bool {
        if !point.iter().all(|n| n.is_finite()) { return false; }
        let Some(drag) = self.drag else { return false; };
        let before = drag.before.unwrap_or([0.0; 2]);
        let next = std::array::from_fn(|axis| (before[axis] as f64 + point[axis] as f64 - drag.start[axis] as f64).clamp(-4.0, 4.0) as f32);
        if self.offsets.get(&drag.object).copied().unwrap_or([0.0; 2]) == next { return false; }
        self.offsets.insert(drag.object, next);
        true
    }
    pub fn finish(&mut self, commit: bool) -> bool {
        // Retire ownership before restoring a cancelled drag.
        let Some(drag) = self.drag.take() else { return false; };
        if !commit {
            match drag.before {
                Some(before) => { self.offsets.insert(drag.object, before); }
                None => { self.offsets.remove(&drag.object); }
            }
        }
        true
    }
    pub fn retire_missing_selection(&mut self, scene: &Scene) {
        if self.selected.is_some_and(|id| !scene.contains_object(id)) {
            self.finish(false);
            self.selected = None;
        }
    }
}

/// Same fixed orthographic projection as lens_optics.wgsl, applied to logical UV.
pub fn world_from_uv(uv: [f32; 2], aspect: f32) -> Option<[f32; 2]> {
    if !uv.iter().all(|v| v.is_finite()) || !aspect.is_finite() || aspect <= 0.0 { return None; }
    let point = [(uv[0]-1.0)*aspect+0.8, 0.5-uv[1]];
    point.iter().all(|v| v.is_finite()).then_some(point)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn committed_and_cancelled_drags_use_stable_objects() {
        let mut scene = Scene::reference(true);
        let mut edit = Interaction::default();
        assert!(edit.begin(&scene, [0.30, 0.02], 0.0));
        assert_eq!(edit.selected(), Some(3000));
        assert!(edit.move_to([0.40, 0.12]));
        assert!(edit.finish(true));
        assert!(scene.set_pose(0.0, edit.offsets()));
        let before = edit.offsets().get(&3000).copied().unwrap();
        assert!(edit.begin(&scene, [0.40, 0.12], 0.0));
        assert!(edit.move_to([0.80, 0.32]));
        assert!(edit.finish(false));
        assert_eq!(edit.offsets().get(&3000), Some(&before));
        assert!(!edit.move_to([0.90, 0.32]));
        edit.retire_missing_selection(&Scene::reference(false));
        assert_eq!(edit.selected(), None);
    }
    #[test]
    fn projection_uses_normalized_logical_coordinates() {
        assert_eq!(world_from_uv([1.0, 0.5], 2.0), Some([0.8, 0.0]));
        assert!(world_from_uv([f32::NAN, 0.0], 2.0).is_none());
        assert!(world_from_uv([0.0, 0.0], 0.0).is_none());
    }
}
