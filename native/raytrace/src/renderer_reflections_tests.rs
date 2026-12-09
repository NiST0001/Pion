use super::{LensRecipeKey, PreparedReflections, ReflectionPreparation, RenderOptions};

#[test]
fn alternate_key_only_tracks_static_lens_inputs() {
    let options = RenderOptions { glass_reflections: false, ..RenderOptions::default() };
    let active = LensRecipeKey::from(options);
    let alternate = active.opposite();
    assert_eq!(alternate, LensRecipeKey::from(RenderOptions { glass_reflections: true, ..options }));
    assert_ne!(alternate, active);
    for ui_lights in [false, true] {
        let live = RenderOptions { ui_lights, render_scale: 0.5, ..options };
        assert_eq!(active, LensRecipeKey::from(live));
        assert_eq!(alternate, LensRecipeKey::from(live).opposite());
    }
}

#[test]
fn background_result_and_global_adoption_keep_the_original_device_route() {
    fn send<T: Send>() {}
    fn cloneable<T: Clone>() {}
    send::<ReflectionPreparation>();
    send::<PreparedReflections>();
    cloneable::<PreparedReflections>();

    let source = include_str!("renderer_reflections.rs");
    let (run, adoption) = source.split_once("impl Renderer").unwrap();
    let (prepare, complete) = adoption.split_once("pub fn complete_reflections").unwrap();
    assert!(run.contains("LensPipelines::create_optics(&device, key, resolve)"));
    assert!(run.contains("record_error(&errors, error)"));
    assert!(!run.contains(".submit("));
    assert!(!run.contains(".poll("));
    assert!(prepare.contains("device: self.device.clone()"));
    assert!(prepare.contains("Arc::clone(&self.errors)"));
    assert!(prepare.contains("Arc::clone(&self.device_loss)"));

    let adopted = complete.find("optics.pipelines.alternate_lens = Some(").unwrap();
    let apply = complete.find("self.set_live_options(RenderOptions { glass_reflections: enabled, ..self.options })?").unwrap();
    let authored = complete.find("self.global_appearance_mask |= Control::GlassReflections.bit()").unwrap();
    assert!(complete.find("Arc::ptr_eq(&self.errors, &prepared.errors)").unwrap() < adopted);
    assert!(complete.find("self.uses_device(&prepared.device)").unwrap() < adopted);
    assert!(adopted < apply && apply < authored);
    assert!(!complete.contains("apply_panel_edit"));
    assert!(!complete.contains("with_reflection_mode"));
}
