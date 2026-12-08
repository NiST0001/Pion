//! Pure retained Dock geometry. Layout restoration never starts a backend or PTY.
use std::collections::BTreeMap;
use crate::p7_display::{DockNode, Visibility};
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub width: f32, pub height: f32 }
#[derive(Clone, Debug, PartialEq)]
pub struct Dock { pub root: DockNode, pub visible: BTreeMap<String, bool> }
fn panel(name: &str) -> DockNode { DockNode::Panel(name.into()) }
fn split(axis: &str, ratio: f64, first: DockNode, second: DockNode) -> DockNode {
    DockNode::Split { axis: axis.into(), ratio, first: Box::new(first), second: Box::new(second) }
}
impl Default for Dock {
    fn default() -> Self {
        Self { root: split("x", 0.2, panel("projects"), split("x", 0.68,
            split("y", 0.7, split("y", 0.6, panel("chat"), panel("gitCommitTree")), panel("terminal")), panel("review"))),
            visible: ["projects", "chat", "review", "terminal", "gitCommitTree"].into_iter()
                .map(|name| (name.into(), matches!(name, "projects" | "chat"))).collect() }
    }
}
impl Dock {
    pub fn shown(&self, name: &str) -> bool { name == "chat" || self.visible.get(name) == Some(&true) }
    pub fn set(&mut self, name: &str, visible: bool) {
        if name != "chat" { if let Some(value) = self.visible.get_mut(name) { *value = visible; } }
    }
    pub fn restore(&mut self, root: Option<&DockNode>, visibility: &Visibility) {
        if let Some(root) = root { self.root = root.clone(); }
        for (name, value) in [("projects", visibility.projects), ("review", visibility.review),
            ("terminal", visibility.terminal), ("gitCommitTree", visibility.git_commit_tree)] {
            if let Some(value) = value { self.set(name, value); }
        }
    }
    pub fn exchange(&mut self, a: &str, b: &str) -> bool {
        if a == b || !self.shown(a) || !self.shown(b) { return false; }
        fn swap(node: &mut DockNode, a: &str, b: &str) {
            match node {
                DockNode::Panel(name) if name == a => *name = b.into(),
                DockNode::Panel(name) if name == b => *name = a.into(),
                DockNode::Panel(_) => {},
                DockNode::Split { first, second, .. } => { swap(first, a, b); swap(second, a, b); }
            }
        }
        swap(&mut self.root, a, b);
        true
    }
    pub fn resize(&mut self, path: u8, ratio: f64) -> bool {
        fn node_at(node: &mut DockNode, path: u8) -> Option<&mut DockNode> {
            if path == 1 { return Some(node); }
            if path == 0 { return None; }
            let DockNode::Split { first, second, .. } = node_at(node, path / 2)? else { return None; };
            Some(if path % 2 == 0 { first } else { second })
        }
        let Some(DockNode::Split { ratio: current, .. }) = node_at(&mut self.root, path) else { return false; };
        if !ratio.is_finite() { return false; }
        let ratio = ratio.clamp(0.08, 0.92);
        if *current == ratio { return false; }
        *current = ratio; true
    }
    pub fn edit_json(&self) -> serde_json::Value {
        use serde_json::{Value, json};
        fn node_json(node: &DockNode) -> Value {
            match node {
                DockNode::Panel(panel) => json!({"type":"panel", "panel":panel}),
                DockNode::Split { axis, ratio, first, second } => json!({"type":"split", "axis":axis, "ratio":ratio,
                    "first":node_json(first), "second":node_json(second)}),
            }
        }
        json!({"layout":{"version":3, "root":node_json(&self.root)}, "visibility":self.visible})
    }
    pub fn rectangles(&self) -> BTreeMap<String, Rect> {
        fn present(dock: &Dock, node: &DockNode) -> bool { match node {
            DockNode::Panel(name) => dock.shown(name),
            DockNode::Split { first, second, .. } => present(dock, first) || present(dock, second),
        } }
        fn visit(dock: &Dock, node: &DockNode, rect: Rect, output: &mut BTreeMap<String, Rect>) { match node {
            DockNode::Panel(name) => { if dock.shown(name) { output.insert(name.clone(), rect); } },
            DockNode::Split { axis, ratio, first, second } => {
                let a = present(dock, first); let b = present(dock, second);
                match (a,b) {
                    (true,true) => { let r = *ratio as f32;
                        let (one,two) = if axis == "x" {
                            (Rect { width: rect.width*r, ..rect }, Rect { x:rect.x+rect.width*r, width:rect.width*(1.-r), ..rect })
                        } else { (Rect { height:rect.height*r, ..rect }, Rect { y:rect.y+rect.height*r, height:rect.height*(1.-r), ..rect }) };
                        visit(dock,first,one,output); visit(dock,second,two,output);
                    },
                    (true,false) => visit(dock,first,rect,output), (false,true) => visit(dock,second,rect,output), _ => {},
                }
            },
        } }
        let mut output=BTreeMap::new(); visit(self,&self.root,Rect{x:0.,y:0.,width:1.,height:1.},&mut output); output
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn hidden_branches_fold_without_changing_the_retained_tree() {
        let mut dock=Dock::default(); let tree=dock.root.clone();
        let rects=dock.rectangles(); assert_eq!(rects.len(),2); assert_eq!(rects["projects"].width,0.2);
        dock.set("projects",false); assert_eq!(dock.rectangles()["chat"].width,1.);
        dock.set("chat",false); assert!(dock.shown("chat")); assert_eq!(dock.root,tree);
        dock.set("projects",true); assert_eq!(dock.rectangles(),rects);
    }
    #[test] fn review_terminal_and_history_are_independent_visible_leaves() {
        let mut dock=Dock::default(); for name in ["review","terminal","gitCommitTree"] { dock.set(name,true); }
        assert_eq!(dock.rectangles().len(),5);
        let area:f32=dock.rectangles().values().map(|r|r.width*r.height).sum(); assert!((area-1.).abs()<0.0001);
    }
}
