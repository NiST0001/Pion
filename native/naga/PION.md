# Oneiron Vulkan layout patch

Source: the locked `naga 30.0.1` crates.io archive, SHA-256
`a616d2fb8c89516ac2723a581f69d6c18576046bed761bd6b305e5618e6ae130`
(wgpu revision `40f4a34ebaf56f9a046231f54125ad046239d3f3`).
The normalized manifest, original manifest, build script, upstream source and
[MIT](LICENSE.MIT) / [Apache-2.0](LICENSE.APACHE) licenses are retained.
Both native Cargo roots select this local source. No registry-cache edits or
build-time source rewriting are required.

The upstream SPIR-V writer decorates array and struct types when declaring
them, even when a variable of that type lives in Function, Private or Workgroup
storage. Vulkan's explicit layout rules (VUID-StandaloneSpirv-None-10684)
apply by storage class. One WGSL type can be used both as a buffer record and
as such a variable.

Local changes are confined to `src/back/spv/{buffer_layout,writer,block,mod}.rs`.
For the ordinary vertex, fragment and compute modules used by Oneiron on SPIR-V
1.4+, declare value composites without layout. For the aggregate types
reachable from uniform, storage and push-constant buffers, also declare a
logically matching memory type with the original nested offsets, array and
matrix strides, matrix orientation and block wrappers. Pointers select their
pointee by storage class; whole buffer loads/stores use `OpCopyLogical` across
that boundary. Numeric arithmetic, synchronization, resources and sampling
continue through the checked WGSL pipeline.

Scope is intentionally narrower than a general upstream compiler change.
Pre-1.4 output and modules with binding arrays, uniform two-row matrices or
special ray/mesh/cooperative interfaces keep upstream lowering. A two-row matrix
in a *storage* buffer, as in the GPUI sprite transform, stays on the corrected
path. Re-evaluate this patch when updating Naga. The ordinary application GPU
admission, high-contrast choice and device-loss/close handling remain separate.

Regressions: [Vulkan validation and software pixel fixture](../raytrace/src/lens_layout_tests.rs).
See [incident evidence and remaining hardware gate](../../docs/native/history/gpui-dev-startup-cold-warm.md#编译器修正接入开发构建).
