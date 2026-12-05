//! Separate Vulkan buffer layout from the same WGSL type used as a value.
//! Offsets and strides describe buffer interfaces, not function or workgroup memory.
use crate::{arena::HandleSet, AddressSpace, Module, ShaderStage, Type, TypeInner, VectorSize};

/// Return buffer-reachable composite types. Leave older SPIR-V and modules using
/// the backend's special interface rewrites on their original lowering path.
/// In particular a storage matCx2 is ordinary; a *uniform* matCx2 is reshaped.
pub(super) fn buffer_types(module: &Module, version: u32) -> Option<HandleSet<Type>> {
    if version < 0x10400 || module.entry_points.iter().any(|ep| !matches!(
        ep.stage, ShaderStage::Vertex | ShaderStage::Fragment | ShaderStage::Compute
    )) {
        return None;
    }

    let mut buffers = HandleSet::for_arena(&module.types);
    let mut uniform = HandleSet::for_arena(&module.types);
    for (_, var) in module.global_variables.iter() {
        match var.space {
            AddressSpace::Uniform => { buffers.insert(var.ty); uniform.insert(var.ty); }
            AddressSpace::Storage { .. } | AddressSpace::Immediate => { buffers.insert(var.ty); }
            AddressSpace::Function | AddressSpace::Private | AddressSpace::WorkGroup | AddressSpace::Handle => {}
            _ => return None,
        }
    }

    // Type dependencies precede their parent in the validated IR. Visit each
    // type once, including nested arrays/structs shared by several buffers.
    for (handle, ty) in module.types.iter().rev() {
        match ty.inner {
            TypeInner::BindingArray { .. } | TypeInner::CooperativeMatrix { .. }
            | TypeInner::RayQuery { .. } | TypeInner::AccelerationStructure { .. } => return None,
            TypeInner::Matrix { rows: VectorSize::Bi, .. } if uniform.contains(handle) => return None,
            _ => {}
        }
        if !buffers.contains(handle) { continue; }
        let is_uniform = uniform.contains(handle);
        let mut visit = |member| {
            buffers.insert(member);
            if is_uniform { uniform.insert(member); }
        };
        match &ty.inner {
            TypeInner::Struct { members, .. } => members.iter().for_each(|m| visit(m.ty)),
            TypeInner::Array { base, .. } => visit(*base),
            _ => { buffers.remove(handle); }
        }
    }
    Some(buffers)
}
