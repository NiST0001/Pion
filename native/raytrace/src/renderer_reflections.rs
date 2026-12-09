//! Cold reflection compilation on the host's existing background executor.
use super::{RenderOptions, Renderer, check_device_error, record_error};
use super::lens::{LensPipelines, LensRecipeKey, LensResolve};
use crate::panel::Control;
use std::{panic::{AssertUnwindSafe, catch_unwind}, sync::{Arc, Mutex, OnceLock}};

/// Single-use work for compiling the missing alternate on the original device.
pub struct ReflectionPreparation {
    device: wgpu::Device,
    key: LensRecipeKey,
    resolve: LensResolve,
    errors: Arc<Mutex<Option<String>>>,
    device_loss: Arc<OnceLock<String>>,
}

/// Validated alternate pipeline handles. Cloning shares the completed work.
#[derive(Clone)]
pub struct PreparedReflections {
    device: wgpu::Device,
    errors: Arc<Mutex<Option<String>>>,
    key: LensRecipeKey,
    lens: LensPipelines,
}

impl ReflectionPreparation {
    /// Blocks for compilation and collection of creation errors, with no queue submission or wait.
    pub fn run(self) -> Result<PreparedReflections, String> {
        let Self { device, key, resolve, errors, device_loss } = self;
        check_device_error(&errors, &device_loss)?;
        // wgpu's native error scopes are thread-local. Leave the original device
        // callbacks installed and collect all scopes on this worker, even on a compile panic.
        let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let compiled = catch_unwind(AssertUnwindSafe(|| LensPipelines::create_optics(&device, key, resolve)));
        let validation = pollster::block_on(validation.pop());
        let internal = pollster::block_on(internal.pop());
        let oom = pollster::block_on(oom.pop());
        // Prioritize the creation failure over any dependent validation error.
        let fault = oom.or(internal).map(|error| format!("F12 reflection creation: {error}"))
            .or_else(|| validation.map(|error| format!("F12 reflection validation: {error}")));
        if let Some(error) = fault { record_error(&errors, error); }
        let lens = compiled.map_err(|panic| {
            let detail = panic.downcast_ref::<String>().map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("unknown panic payload");
            let error = format!("F12 reflection compilation panicked: {detail}");
            record_error(&errors, error.clone());
            error
        })?;
        check_device_error(&errors, &device_loss)?;
        Ok(PreparedReflections { device, errors, key, lens })
    }
}

impl Renderer {
    /// Returns a cold job only when switching reflection mode needs a new lens.
    /// `Ok(None)` lets the host apply the original edit immediately. While a job
    /// is in flight, the host retains it and updates only the latest intent.
    pub fn prepare_reflections(&self, enabled: bool) -> Result<Option<ReflectionPreparation>, String> {
        self.check_error()?;
        let Some(optics) = &self.optics else { return Ok(None); };
        if self.options.glass_reflections == enabled || optics.pipelines.alternate_lens.is_some() {
            return Ok(None);
        }
        Ok(Some(ReflectionPreparation {
            device: self.device.clone(),
            key: LensRecipeKey::from(self.options).opposite(),
            resolve: optics.pipelines.lens.share_resolve(),
            errors: Arc::clone(&self.errors),
            device_loss: Arc::clone(&self.device_loss),
        }))
    }

    /// Commits the latest explicit global reflection choice, which may have reversed
    /// while the job ran. `Ok(false)` means the prepared lens is no longer for the
    /// active recipe's alternate; the host should skip saving it.
    pub fn complete_reflections(&mut self, prepared: PreparedReflections, enabled: bool) -> Result<bool, String> {
        // The original error owner also witnesses the device and resolve's
        // provenance: native wgpu device IDs alone are local to an instance.
        if !Arc::ptr_eq(&self.errors, &prepared.errors) || !self.uses_device(&prepared.device)
            || prepared.key != LensRecipeKey::from(self.options).opposite()
        {
            return Ok(false);
        }
        self.check_error()?;
        let Some(optics) = &mut self.optics else { return Ok(false); };
        if optics.pipelines.alternate_lens.is_none() {
            optics.pipelines.alternate_lens = Some(prepared.lens);
        }
        // With the alternate populated, the existing lighting transaction only
        // rebuilds bindings as needed. Keep current settings and author globally.
        self.set_live_options(RenderOptions { glass_reflections: enabled, ..self.options })?;
        self.global_appearance_mask |= Control::GlassReflections.bit();
        Ok(true)
    }
}

#[cfg(test)]
#[path = "renderer_reflections_tests.rs"]
mod tests;
