// SPDX-License-Identifier: MIT

const UI_MATERIAL: &str = include_str!("shaders/ui_material.wgsl");
const TEMPLATE: &str = include_str!("shaders/trace.wgsl");
const DECLARATION: &str = "const BVH_STACK_CAPACITY: u32 = 64u;";

pub(crate) fn trace_source(capacity: u32) -> String {
    assert!((1..=64).contains(&capacity));
    assert_eq!(TEMPLATE.matches(DECLARATION).count(), 1);
    format!(
        "{UI_MATERIAL}\n{}",
        TEMPLATE.replacen(
            DECLARATION,
            &format!("const BVH_STACK_CAPACITY: u32 = {capacity}u;"),
            1,
        )
    )
}
