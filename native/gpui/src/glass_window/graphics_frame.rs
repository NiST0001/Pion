//! Same-device underlay and overlay handoff, with accepted renderer inputs and resolved colour.
use std::{cell::RefCell, rc::Rc, sync::Arc, time::Instant};
use gpui::{App, Window, px, size};
use gpui_wgpu::{FramePhase, SenderGlow, TextOutline, TitleGlow, UnderlayFrame, UnderlayRegistration, register_frame_underlay, wgpu};
use pion_raytrace_lab::{glass_surface::{ChatGlassSurface, GlassPose, GlassSurface},
    renderer::Renderer, ui_material::{UiEmission, UiLight, UiMaterialSnapshot}};
use raw_window_handle::HasWindowHandle;
use crate::topbar::HeldTitle;
use super::{Graphics, GraphicsState, ms, shutdown, startup,
    replay_layout::{LayoutGlass, foreground_faces, glass_budget, layout_foreground, popup_replay_bounds}};

pub(super) fn register(window: &Window, cx: &mut App, window_state: &Graphics,
    registration: &RefCell<Option<UnderlayRegistration>>, startup_probe: Option<Instant>,
) {
    // Capture the original device even if underlay registration fails.
    if let Some((device, errors)) = crate::desktop::startup_toplevel(window).and_then(|t| t.shared_gpu()) {
        let mut state = window_state.borrow_mut();
        state.gpu_watch = Some(startup::watch_gpu(&errors, Rc::downgrade(window_state), cx.to_async()));
        state.gpu_device = Some(device);
        state.gpu_errors = Some(errors);
    }
    let frame_state = window_state.clone();
    let frame_app = cx.to_async();
    match HasWindowHandle::window_handle(window).map_err(|error| error.to_string()).and_then(|handle| {
        register_frame_underlay(handle.as_raw(), move |mut frame| {
            let mut state = frame_state.borrow_mut();
            let material = match state.draw(&mut frame) {
                Ok(material) => material,
                Err(error) => {
                    if state.gpu_identity_changed || state.gpu_errors.as_ref().is_some_and(|errors| errors.completion_error().is_some()) {
                        state.fail(error.clone());
                        drop(state);
                        shutdown::request(&frame_state, &frame_app);
                        anyhow::bail!(error);
                    }
                    eprintln!("[oneiron-native] frame skipped: {error}");
                    if frame.phase == FramePhase::Underlay { clear_frame(&mut frame); }
                    return Ok(());
                }
            };
            let (width, height) = frame.size;
            if material && !state.reported_frame {
                if let Some(start) = startup_probe {
                    eprintln!("[oneiron-startup] stage=first_frame_submit elapsed_ms={:.3} size={}x{} present_feedback=none",
                        ms(start.elapsed()), width, height);
                }
                let owner = Rc::downgrade(&frame_state);
                let app = frame_app.clone();
                frame.after_present(move || startup::after_material_present(owner, app, (width, height)));
            }
            Ok(())
        }).map_err(|error| error.to_string())
    }) {
        Ok(guard) => {
            let mut state = window_state.borrow_mut();
            state.registration_error = Some(guard.error_state());
            state.gpu_paused = Some(guard.startup_gpu_pause());
            *registration.borrow_mut() = Some(guard);
            if state.gpu_device.is_none() {
                state.fail("original Wayland GPU unavailable; material startup stopped".into());
                drop(state);
                shutdown::request(window_state, &cx.to_async());
            }
        }
        Err(error) => {
            window_state.borrow_mut().fail(error);
            shutdown::request(window_state, &cx.to_async());
        }
    }
}

#[derive(Default)]
pub(super) struct LayoutInputs {
    size: Option<(u32, u32)>,
    slabs: Option<[Option<GlassSurface>; 3]>,
    control: Option<UiMaterialSnapshot>,
    chat: Option<LayoutGlass>,
    lights: Option<Vec<UiLight>>,
}

impl LayoutInputs {
    pub(super) fn retire_lighting(&mut self) {
        self.control = None;
        self.lights = None;
    }

    fn sync_lights<I: Iterator<Item = UiLight> + Clone>(&mut self, enabled: bool,
        items: impl FnOnce() -> I, publish: impl FnOnce(&[UiLight]) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if enabled {
            sync_layout_list(&mut self.lights, items(), publish)
        } else {
            // A known empty snapshot retires old lamps without sampling producers.
            sync_layout_list(&mut self.lights, std::iter::empty(), publish)
        }
    }
}

// Exact, already resolved colour, before GPUI. No optical history,
// reprojection, or sampling of a previously presented surface.
#[derive(Default)]
pub(super) struct AcceptedUnderlay {
    pub(super) texture: Option<wgpu::Texture>,
    accepted: bool,
    reported_reuse: bool,
}

impl AcceptedUnderlay {
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture,
        view: &wgpu::TextureView, cacheable: bool, dirty: bool,
        render: impl FnOnce(&wgpu::Texture, &wgpu::TextureView) -> Result<(), String>,
    ) -> Result<bool, String> {
        // True only for a copy of previously resolved color, not a cache fill.
        // A static wallpaper says nothing about the lamps. Populate the cache
        // only on a repeat of accepted renderer inputs, after prepaint updates.
        // A dirty frame still resolves exactly once, straight into this target.
        if dirty {
            self.texture = None;
            self.accepted = false;
            return render(target, view).map(|()| false);
        }
        let extent = target.size();
        let format = target.format();
        if !cacheable || !target.usage().contains(wgpu::TextureUsages::COPY_DST) {
            *self = Self::default();
            return render(target, view).map(|()| false);
        }
        if self.texture.as_ref().is_none_or(|texture| texture.size() != extent || texture.format() != format) {
            self.accepted = false;
            self.texture = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("pion-accepted-wallpaper-underlay"), size: extent, format,
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            }));
        }
        let texture = self.texture.as_ref().expect("underlay allocated for this target");
        let reused = self.accepted;
        if !reused {
            self.accepted = false;
            render(texture, &texture.create_view(&Default::default()))?;
            self.accepted = true;
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("pion-copy-accepted-underlay"),
        });
        encoder.copy_texture_to_texture(texture.as_image_copy(), target.as_image_copy(), extent);
        queue.submit(Some(encoder.finish()));
        if reused && !self.reported_reuse {
            eprintln!("[oneiron-native] reused resolved wallpaper underlay at {}x{}", extent.width, extent.height);
            self.reported_reuse = true;
        }
        Ok(reused)
    }
}

impl GraphicsState {
    // True only at the end of a complete material frame's overlay phase.
    fn draw(&mut self, frame: &mut UnderlayFrame<'_>) -> Result<bool, String> {
        if self.closing { return Ok(false); }
        if self.gpu_device.is_none() {
            self.gpu_device = Some((*frame.context.device).clone());
            self.gpu_errors = Some(frame.context.errors().clone());
        }
        if self.format.is_none() { self.format = Some(frame.format); }
        if self.gpu_device.as_ref() != Some(frame.context.device.as_ref()) || self.format != Some(frame.format)
            || !self.gpu_errors.as_ref().is_some_and(|errors| Arc::ptr_eq(errors, frame.context.errors())) {
            self.gpu_identity_changed = true;
            return Err("shared GPU identity changed; original resources retained".into());
        }
        if let Some(error) = self.gpu_errors.as_ref().and_then(|errors| errors.completion_error()) {
            return Err(error);
        }
        if let Some(error) = self.gpu_errors.as_ref().and_then(|errors| errors.observe_error(&mut self.error_generation)) {
            return Err(error);
        }
        if frame.phase == FramePhase::Underlay && self.renderer.is_none() && self.error.is_none() {
            self.build_first_underlay(frame)?;
        }
        if !self.reported_frame && (self.renderer.is_none() || self.error.is_some()) {
            if frame.phase == FramePhase::Underlay { clear_frame(frame); }
            return Ok(false);
        }
        if frame.phase == FramePhase::Underlay || !self.static_wallpaper { self.settle_clock(); }
        if let Some(error) = &self.error { return Err(error.clone()); }
        let moving = self.moving();
        // Startup restore can happen after this frame's GPUI prepaint.
        let ui_lights = self.options.ui_lights && !self.lights_need_prepaint;
        let renderer = self.renderer.as_mut().expect("initialized material renderer");
        debug_assert!(renderer.uses_device(frame.context.device.as_ref()));
        if frame.phase == FramePhase::Underlay {
            let glyph_feedback = self.active && !self.closing;
            let held_title = if glyph_feedback { self.topbar.borrow().held_title } else { None };
            let sender_glow = if glyph_feedback && !self.composer_hidden { self.chat_frame.borrow().sender_glow } else { None };
            *frame.text_outline = native_text_outline(self.scale, self.preferences.forced_colors, held_title, sender_glow);
            renderer.set_oneiron_ui(self.oneiron)?;
            let inputs = &mut self.layout_inputs;
            if inputs.size != Some(frame.size) {
                renderer.resize(frame.size.0, frame.size.1)?;
                // Renderer clears transient glass descriptors on resize, even if logical bounds match.
                *inputs = LayoutInputs { size: Some(frame.size), ..Default::default() };
            }
            if let Some(svg) = &mut self.svg && let Some((seconds, frame)) = svg.pending.take() {
                renderer.update_svg_background(frame.width, frame.height, &frame.rgba)?;
                svg.uploaded = seconds;
            }
            if let Some(media) = self.pending_video.take() && !self.preferences.forced_colors {
                renderer.update_media_background(media.source, media.sequence, media.width, media.height, &media.rgba)?;
                self.video_has_frame = true;
                if self.video_frame_reports < 2 {
                    eprintln!("[oneiron-native] video source={} frame={} pts={:.6} accepted for background/rear plane", media.source, media.sequence, media.pts_seconds);
                    self.video_frame_reports += 1;
                }
            }
            // Match GPUI's logical-to-physical mapping exactly, including fractional DPI.
            let viewport = [frame.size.0 as f32 / self.scale, frame.size.1 as f32 / self.scale];
            if self.preferences.forced_colors || self.video.is_none() || self.video_has_frame {
                let measured = self.bounds.borrow().filter(|m| !self.composer_hidden && m.bounds.size.width > px(0.) && m.bounds.size.height > px(0.));
                let composer = measured.map(|m| GlassSurface {
                    x: m.bounds.origin.x.into(), y: m.bounds.origin.y.into(),
                    width: m.bounds.size.width.into(), height: m.bounds.size.height.into(),
                    viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: m.corner_radius,
                });
                renderer.set_composer_clip(measured.map(|m| [m.clip.left().into(), m.clip.top().into(),
                    m.clip.right().into(), m.clip.bottom().into()]))?;
                let control = self.attachment.borrow();
                let ui_material = measured.filter(|_| !self.oneiron).and(control.geometry).map_or(UiMaterialSnapshot::default(), |geometry| {
                    let button = geometry.glass;
                    UiMaterialSnapshot {
                        glass: Some(GlassSurface {
                            x: button.origin.x.into(), y: button.origin.y.into(),
                            width: button.size.width.into(), height: button.size.height.into(),
                            viewport_width: viewport[0], viewport_height: viewport[1],
                            corner_radius: f32::from(button.size.width.min(button.size.height)) * 0.5,
                        }),
                        emission: ui_lights.then(|| {
                            let icon = geometry.icon;
                            UiEmission {
                                center: [f32::from(icon.origin.x + icon.size.width * 0.5), f32::from(icon.origin.y + icon.size.height * 0.5)],
                                viewport,
                                rotation: geometry.frame.rotation, scale: geometry.frame.scale, size: icon.size.width.into(),
                                power: control.emission_power(self.preferences.forced_colors),
                            }
                        }),
                    }
                });
                if inputs.control != Some(ui_material) {
                    renderer.set_ui_materials(ui_material)?;
                    inputs.control = Some(ui_material);
                }
                let sidebar = self.sidebar.borrow();
                let topbar = self.topbar.borrow();
                let normalize = |surface: GlassSurface| GlassSurface { viewport_width: viewport[0], viewport_height: viewport[1], ..surface };
                // Every route uses the measured topbar as the same 3003 base plate.
                // Only explicit media registers the measured rail as 3002.
                let rail = if self.oneiron { None } else { self.sidebar_glass.get().map(normalize) };
                let slabs = [composer, rail, topbar.glass.map(normalize)];
                if inputs.slabs != Some(slabs) {
                    renderer.set_composer_visible(composer.is_some());
                    if let Some(surface) = composer { renderer.set_glass_surface(surface)?; }
                    renderer.set_glass_panels(slabs[1], slabs[2])?;
                    inputs.slabs = Some(slabs);
                }
                // Compare the complete ordered, normalized prepaint snapshots in place.
                // The first empty snapshot still retires any default renderer inputs.
                let chat = self.chat_frame.borrow();
                let dividers = self.divider_glass.get();
                let overlays = [self.project_glass.get(), self.media_glass.get(), self.session_menu_glass.get(),
                    self.history_preview_glass.get(), self.history_bottom_glass.get()];
                let deferred = &self.deferred_glass;
                let popup = if Renderer::FOREGROUND_TRANSCRIPT_OPTICS && self.oneiron && !self.preferences.forced_colors
                    && self.active && !self.closing {
                    deferred.owner(overlays)
                } else { None };
                // Geometry keeps its foreground depth even when replay has no
                // sole admitted owner. Every class shares content_glass::MAX_LAYERS slots.
                let overlays_front = foreground_faces(self.selected_session_glass.get(), overlays, deferred);
                let legacy_front_count = overlays_front.iter().filter(|(surface, _)| surface.is_some()).count();
                let cards = self.session_card_glass.borrow();
                let divider_count = dividers.iter().flatten().count();
                let content = self.content_glass.borrow();
                let layers = if self.preferences.forced_colors { &[][..] } else { content.surfaces.as_slice() };
                let bases = layers.iter().filter_map(|&(face, level)| level.depth().is_none().then_some(face));
                let base_count = bases.clone().count();
                let budget = glass_budget(legacy_front_count + divider_count, chat.history_marks.len(),
                    if self.oneiron { cards.len() } else { 0 }, chat.glass.len(), base_count, layers.len() - base_count);
                let normalize_patch = |p: ChatGlassSurface| ChatGlassSurface { surface: normalize(p.surface), ..p };
                let cards = &cards[..budget.cards];
                let mut poses: Vec<_> = content.poses.iter().chain(cards.iter().filter(|(_, pose)| pose.lifted()))
                    .map(|&(face, pose)| (normalize_patch(face), pose)).collect();
                let project = overlays[0].filter(|_| self.project_picker_open);
                if let Some(panel) = project {
                    poses.push((normalize_patch(panel), GlassPose::default().selection_card()));
                }
                if let Some(panel) = deferred.requests.face.get() {
                    poses.push((normalize_patch(panel), deferred.requests.pose.get().request_panel()));
                }
                if let Some((panel, pose)) = deferred.parent_menu.get() {
                    poses.push((normalize_patch(panel), pose));
                }
                if let Some(panel) = deferred.menu.get() {
                    poses.push((normalize_patch(panel), deferred.menu_pose.get()));
                }
                if let Some(menu) = overlays[2] {
                    poses.push((normalize_patch(menu), GlassPose::default().context_menu()));
                }
                let (normal_front, transcript) = layout_foreground(layers, budget.raised, overlays_front);
                // Both kinds consume the shared Raised budget; only normal_front ends in the popup suffix.
                let popup = popup.map(|face| (face, legacy_front_count + budget.raised));
                let normalize_front = |(face, z, body)| (normalize_patch(face), z, body);
                LayoutGlass::sync_scoped(&mut inputs.chat, bases.take(budget.bases)
                    .chain(chat.glass.iter().take(budget.bubbles).copied())
                    .chain(chat.history_marks.iter().take(budget.marks).chain(dividers.iter().flatten()).copied())
                    .map(normalize_patch), divider_count, &poses, normal_front.map(normalize_front),
                    cards.iter().map(|&(face, _)| normalize_patch(face)), transcript.map(normalize_front),
                    |patches, front, cards, transcript| {
                        let (ordinary, strips) = patches.split_at(patches.len() - divider_count);
                        renderer.set_posed_layout_glass(ordinary, strips, front, cards, transcript, &poses)
                    })?;
                // One ordered replacement per viewport, from all admitted hosts.
                let forced = self.preferences.forced_colors;
                let composer_active = renderer.oneiron_composer_active();
                let lamps_changed = inputs.sync_lights(ui_lights, || {
                    let corners = measured.filter(|m| m.corner_gain > 0. && composer_active && !forced && self.active)
                        .into_iter().flat_map(move |m| crate::controls::orange_corner_lights(m.bounds, px(m.corner_radius), m.clip,
                            size(px(viewport[0]), px(viewport[1])), 12_640, m.corner_gain));
                    topbar.lights.iter().chain(&sidebar.lights).chain(&chat.status_lights).chain(&chat.history_mark_lights).chain(&content.lights)
                        .copied().chain(chat.message_lights(budget.bubbles, slabs[2], measured.filter(|m| m.over_transcript).map(|m| m.clip)))
                        .chain(self.dock_close_lights.get().into_iter().flatten())
                        .map(move |light| UiLight { viewport, ..light }).chain(corners)
                }, |lights| renderer.set_ui_lights(lights))?;
                let mut renderer = renderer.glass_frame();
                // Query dirty state after all producer updates. Renderer owns optical,
                // display, and capture invalidation; a moving lamp is still dirty.
                let lower = composer_active || deferred.requests.face.get().is_some();
                let source = measured.filter(|face| face.over_transcript && lower && !forced)
                    .and_then(|face| frame.set_transcript_glass(
                        gpui_wgpu::TranscriptGlass { bounds: deferred.requests.transcript_bounds(face.clip),
                            chamfer: px(face.corner_radius).min(face.clip.size.width.min(face.clip.size.height) * 0.5) },
                        self.scale, |bytes| renderer.admits_transcript_source(bytes)));
                let foreground_source = popup.and_then(|(popup, expected_front_count)| {
                    let bounds = popup_replay_bounds(popup)?;
                    // Resolve the actual guide ID after renderer clipping/packing.
                    // Count both kinds of submitted Raised faces and the legacy
                    // suffix. Any renderer cull still makes ownership ambiguous.
                    let id = renderer.foreground_transcript_owner(expected_front_count)?;
                    frame.add_foreground_glass(bounds, self.scale, id,
                        |rect, _| renderer.admits_glass_sources(source, None, Some((rect, id))))
                        .map(|rect| (rect, id))
                });
                let bar_source = topbar.replay_crop.filter(|_| self.oneiron && !forced)
                    .and_then(|bounds| frame.add_topbar_glass(bounds, self.scale,
                        |rect, _| renderer.admits_glass_sources(source, Some(rect), foreground_source)));
                // Both unread faces share one seat. Crop their projected, clipped
                // union, independent of the popup and its own foreground labels.
                let sidebar_source = layers.iter().filter_map(|&(face, level)| {
                    (level == crate::controls::content_glass::SurfaceLevel::SidebarOverlay)
                        .then(|| popup_replay_bounds(face)).flatten()
                }).reduce(|a, b| a.union(&b)).and_then(|bounds| frame.add_sidebar_glass(bounds, self.scale,
                    |rect, bytes| renderer.admits_sidebar_source(rect, bytes)));
                let replay = source.is_some() || bar_source.is_some() || foreground_source.is_some() || sidebar_source.is_some();
                // Never replay a resolved status-tick cache containing an old transcript.
                let dirty = replay || renderer.had_transcript_source() || renderer.needs_frame(moving);
                let cacheable = !dirty && !self.lights_need_prepaint && self.static_wallpaper && self.status_animating && !forced
                    && !self.page_animating && !sidebar.animating && !topbar.animating
                    && !control.needs_frame()
                    && frame.target.format().block_copy_size(None).is_some_and(|stride|
                        renderer.admits_host_frame_image(u64::from(frame.size.0) * u64::from(frame.size.1) * u64::from(stride)));
                let composited_guide = renderer.transcript_guide_view();
                let (context, target, view) = (frame.context, frame.target, frame.view);
                let reused = self.underlay.draw(&context.device, &context.queue, target, view, cacheable, dirty,
                    |target, view| if replay {
                        renderer.render_into_with_sidebar_source(moving, forced, target, view,
                            source, bar_source, foreground_source, sidebar_source, |encoder, source, band| {
                                if let Some(guide) = &composited_guide {
                                    frame.paint_transcript_source_for_composited(band, encoder, source, guide,
                                        if band == 4 { 3 } else { 0 }).map_err(|e| format!("{e:#}"))
                                } else {
                                    frame.paint_transcript_source_for(encoder, source, band).map_err(|e| format!("{e:#}"))
                                }
                            })?;
                        let (hdr, guide, reflected) = renderer.transcript_planes().ok_or("missing accepted replay optics")?;
                        frame.finish_transcript_glass(hdr, guide, reflected);
                        Ok(())
                    } else {
                        renderer.render_into(moving, forced, view)
                    })?;
                if let Some(profile) = frame.profile() {
                    if reused {
                        profile.copied_cached();
                    } else {
                        profile.rendered(renderer.last_accepted_optics_dispatch());
                    }
                    if !forced {
                        // Disabled lights admit a known empty list. Do not count
                        // retained producer snapshots as continuous lamp activity.
                        profile.sampled_lamps(lamps_changed, ui_lights && self.status_animating && !chat.status_lights.is_empty());
                    }
                }
            } else {
                // The video owns the background; show black until its first actual frame.
                clear_frame(frame);
            }
            if let Some(start) = self.startup_probe.filter(|_| !self.reported_frame) {
                eprintln!("[oneiron-startup] stage=glass_submit_return elapsed_ms={:.3}", ms(start.elapsed()));
            }
        } else {
            if let Some(svg) = &mut self.svg && svg.uploaded > 0.0 && !svg.reported {
                svg.reported = true;
                eprintln!("[oneiron-native] animated SVG frame submitted for background and glass at {:.3}s", svg.uploaded);
            }
            // A hidden video is not part of the complete high-contrast scene.
            // In ordinary colors, a video placeholder still cannot admit the workspace.
            return Ok(!self.lights_need_prepaint
                && (self.preferences.forced_colors || self.video.is_none() || self.video_has_frame));
        }
        Ok(false)
    }
}

fn clear_frame(frame: &UnderlayFrame<'_>) {
    let mut encoder = frame.context.device.create_command_encoder(&Default::default());
    { let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: frame.view, depth_slice: None,
            resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
        ..Default::default()
    }); }
    frame.context.queue.submit(Some(encoder.finish()));
}

fn native_text_outline(scale: f32, forced_colors: bool, held_title: Option<HeldTitle>, sender_glow: Option<SenderGlow>) -> Option<TextOutline> {
    // Both scopes only affect atlas glyphs. The sender measurement is already
    // snapped to physical pixels to match its glyph clip.
    (!forced_colors).then(|| TextOutline {
        radius: scale,
        sender_glow,
        title_glow: held_title.map(|title| {
            let rim = gpui::rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
            TitleGlow { bounds: title.bounds.map(|edge| edge * scale), strength: title.strength,
                color: [rim.r, rim.g, rim.b] }
        }),
    })
}

fn sync_layout_list<T: Copy + PartialEq>(previous: &mut Option<Vec<T>>, items: impl Iterator<Item = T> + Clone,
    publish: impl FnOnce(&[T]) -> Result<bool, String>,
) -> Result<bool, String> {
    if previous.as_ref().is_some_and(|old| items.clone().eq(old.iter().copied())) { return Ok(false); }
    let next: Vec<_> = items.collect();
    let changed = publish(&next)?;
    *previous = Some(next);
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pion_raytrace_lab::renderer::RenderOptions;

    #[test]
    fn host_and_renderer_share_the_complete_visible_glass_capacity() {
        assert_eq!(crate::controls::content_glass::MAX_LAYERS, Renderer::MAX_LAYOUT_GLASS);
    }

    #[test]
    fn unchanged_ordered_layout_skips_publication_and_failed_updates_do_not_commit() {
        let mut accepted = None;
        let mut calls = 0;
        for (items, changed) in [([1, 2], true), ([1, 2], false), ([2, 1], true), ([2, 1], false)] {
            assert_eq!(sync_layout_list(&mut accepted, items.into_iter(), |_| { calls += 1; Ok(true) }).unwrap(), changed);
        }
        assert_eq!(calls, 2);
        let fail = sync_layout_list(&mut accepted, std::iter::empty(), |_| Err("rejected".into()));
        assert!(fail.is_err());
        assert_eq!(accepted.as_deref(), Some(&[2, 1][..]));
        // A new layout snapshot can map to the same effective renderer inputs.
        assert!(!sync_layout_list(&mut accepted, std::iter::empty(), |items| { assert!(items.is_empty()); Ok(false) }).unwrap());
        assert_eq!(accepted, Some(vec![]));
    }

    #[test]
    fn disabled_lights_clear_once_and_reenable_from_a_fresh_snapshot() {
        use pion_raytrace_lab::ui_material::UiLightShape;
        let light = UiLight { id: 1, center: [20., 20.], viewport: [100., 100.],
            color: [1.; 3], power: 1., shape: UiLightShape::Disc { radius: 2. } };
        let mut inputs = LayoutInputs::default();
        let off = || -> std::iter::Once<UiLight> { panic!("disabled lights sampled producers") };
        inputs.sync_lights(true, || std::iter::once(light), |_| Ok(true)).unwrap();
        assert!(inputs.sync_lights(false, off, |_| Err("rejected".into())).is_err());
        assert_eq!(inputs.lights.as_deref(), Some(&[light][..]));
        assert!(inputs.sync_lights(false, off, |items| { assert!(items.is_empty()); Ok(true) }).unwrap());
        assert_eq!(inputs.lights.as_deref(), Some(&[][..]));
        assert!(!inputs.sync_lights(false, off, |_| panic!("repeated empty publication")).unwrap());
        inputs.control = Some(UiMaterialSnapshot::default());
        inputs.size = Some((100, 100));
        inputs.retire_lighting();
        assert!(inputs.control.is_none() && inputs.lights.is_none());
        assert_eq!(inputs.size, Some((100, 100)));
        let fresh = UiLight { center: [40., 40.], ..light };
        assert!(inputs.sync_lights(true, || std::iter::once(fresh), |items| { assert_eq!(items, &[fresh]); Ok(true) }).unwrap());
    }

    fn read_bgra(device: &wgpu::Device, queue: &wgpu::Queue, target: &wgpu::Texture) -> Vec<u8> {
        let row = target.width() * 4;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("accepted underlay readback"), size: u64::from(row * target.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        }, target.size());
        let submission = queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
        device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(std::time::Duration::from_secs(20)) }).unwrap();
        rx.try_recv().unwrap().unwrap();
        let pixels = buffer.get_mapped_range(..).unwrap().to_vec();
        buffer.unmap();
        pixels
    }

    #[test]
    #[ignore = "requires a headless Vulkan GPU"]
    fn wallpaper_status_reuses_accepted_underlay_on_fresh_targets() {
        use pion_raytrace_lab::ui_material::UiLightShape;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN, ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()), ..Default::default()
        })).unwrap();
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let mut renderer = pollster::block_on(Renderer::new_shared(&adapter, device.clone(), queue.clone(),
            256, 160, format, RenderOptions::default(), false)).unwrap();
        renderer.set_image_background(1, 1, &[64, 128, 192, 255]).unwrap();
        let surface = GlassSurface { x: 24., y: 20., width: 96., height: 40., corner_radius: 8., viewport_width: 256., viewport_height: 160. };
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut reference = Vec::new();
        for reuse in [false, true] {
            let mut layout = LayoutInputs::default();
            let mut publishes = 0;
            let mut changes = 0;
            let mut resolves = 0;
            let mut cache = AcceptedUnderlay::default();
            // Cold, moving lamp twice, clean/cached, geometry edit, clean/cached,
            // no COPY_DST, clean. Restart lamp position on the second replay.
            for i in 0..10 {
                let surface = GlassSurface { x: if i >= 5 { 32. } else { surface.x }, ..surface };
                renderer.set_ui_lights(&[UiLight {
                    id: 400, center: [50. + 25. * i.min(2) as f32, 40.], viewport: [256., 160.],
                    color: [1., 0.5, 0.1], power: 2., shape: UiLightShape::Disc { radius: 3. },
                }]).unwrap();
                let items = [ChatGlassSurface { surface, clip: [0., 0., 256., 160.] }];
                let mut publish = |items: &[ChatGlassSurface]| {
                    publishes += 1;
                    let changed = renderer.set_chat_glass(items)?;
                    changes += u32::from(changed);
                    Ok(changed)
                };
                if reuse { LayoutGlass::sync(&mut layout.chat, items.into_iter(), |items| publish(items)).unwrap(); }
                else { publish(&items).unwrap(); }
                let target = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("fresh host fixture target"), size: wgpu::Extent3d { width: 256, height: 160, depth_or_array_layers: 1 },
                    mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
                        | if i != 8 { wgpu::TextureUsages::COPY_DST } else { wgpu::TextureUsages::empty() },
                    view_formats: &[],
                });
                let dirty = renderer.needs_frame(false);
                assert_eq!(dirty, matches!(i, 0..=2 | 5), "frame {i}");
                let reused = cache.draw(&device, &queue, &target, &target.create_view(&Default::default()), reuse, dirty, |texture, view| {
                    assert_eq!(texture == &target, !reuse || dirty || i == 8, "frame {i}");
                    renderer.render_into(false, false, view)?;
                    assert_eq!(renderer.last_accepted_optics_dispatch(), Some(matches!(i, 0..=2 | 5)), "frame {i}");
                    resolves += 1;
                    Ok(())
                }).unwrap();
                assert_eq!(reused, reuse && matches!(i, 4 | 7), "frame {i}");
                assert_eq!(cache.texture.is_some(), reuse && matches!(i, 3 | 4 | 6 | 7 | 9));
                assert_eq!(resolves, if reuse { [1, 2, 3, 4, 4, 5, 6, 6, 7, 8][i] } else { i + 1 });
                let pixels = read_bgra(&device, &queue, &target);
                if reuse {
                    assert!(pixels == reference[i], "fresh target disagreed with direct resolve at frame {i}");
                } else {
                    if matches!(i, 1 | 2 | 5) { assert!(pixels != reference[i - 1], "edit at frame {i} changed no pixels"); }
                    reference.push(pixels);
                }
            }
            assert_eq!(changes, 2);
            assert_eq!(publishes, if reuse { 2 } else { 10 });
            eprintln!("10 fresh targets (reuse={reuse}): {publishes} chat setter calls, {changes} changed snapshots, {resolves} accepted resolves");
        }
        assert_eq!(renderer.finish(), Ok(None));
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    #[test]
    fn native_text_outline_keeps_both_glyph_scopes_and_respects_forced_colors() {
        assert_eq!(native_text_outline(1.5, false, None, None), Some(TextOutline { radius: 1.5, title_glow: None, sender_glow: None }));
        let held = Some(HeldTitle { bounds: [20., 30., 68., 62.], strength: 0.7 });
        let sender = Some(SenderGlow { bounds: [700., 510., 780., 540.], strength: 0.4 });
        let outline = native_text_outline(1.5, false, held, sender).unwrap();
        let glow = outline.title_glow.unwrap();
        assert_eq!(glow.bounds, [30., 45., 102., 93.]);
        assert_eq!(glow.strength, 0.7);
        let blue = gpui::rgb(pion_raytrace_lab::ui_material::UI_BLUE_SRGB);
        assert_eq!(glow.color, [blue.r, blue.g, blue.b]);
        assert_eq!(outline.sender_glow, sender);
        assert_eq!(native_text_outline(1.5, true, held, sender), None);
    }
}
