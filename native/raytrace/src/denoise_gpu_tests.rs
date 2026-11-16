//! Synthetic targets only; extends the explicitly authorized hardware-GPU fixture.
use super::*;
use crate::panel::{Control, PanelEdit};
fn read(renderer: &mut Renderer, target: &wgpu::Texture, view: &wgpu::TextureView, bgra: bool) -> Vec<u8> {
    renderer.render_into(false, &crate::panel::PanelDraw::default(), 1.0, false, target, view).unwrap();
    let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("optical denoise synthetic readback"), size: 512*64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: target, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(512), rows_per_image: Some(64) } },
        wgpu::Extent3d { width: 128, height: 64, depth_or_array_layers: 1 });
    renderer.queue.submit([encoder.finish()]);
    let (tx,rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |r| { let _ = tx.send(r); });
    renderer.device.poll(wgpu::PollType::wait_indefinitely()).unwrap(); rx.recv().unwrap().unwrap();
    let mapped = buffer.get_mapped_range(..).unwrap();
    let pixels = mapped.chunks_exact(4).map(|c| c[if bgra {2} else {0}]).collect();
    drop(mapped); buffer.unmap(); pixels
}
pub(super) fn check(renderer: &mut Renderer, target: &wgpu::Texture, view: &wgpu::TextureView, format: wgpu::TextureFormat) {
    let bgra = matches!(format,wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
    renderer.set_ui_materials(crate::ui_material::UiMaterialSnapshot::default()).unwrap();
    renderer.set_glass_surface(crate::glass_surface::GlassSurface {
        x: 8.0,y: 8.0,width:112.0,height:48.0,viewport_width:128.0,viewport_height:64.0,corner_radius:12.0,
    }).unwrap();
    let mut fixture = Vec::new();
    for y in 0..64 { for x in 0..128 {
        let c = if (x/4+y/4)%2 == 0 {225} else {65};
        fixture.extend_from_slice(&[c,c,c,255]);
    }}
    renderer.update_media_background(1,1000,128,64,&fixture).unwrap();
    for (control,value) in [(Control::ReflectionStrength,0.04),(Control::ReflectionRoughness,0.0),
        (Control::BackgroundBlur,0.0),(Control::Opacity,0.0),(Control::Sharpen,0.0),
        (Control::Denoise,0.0),(Control::GlassSamples,512.0)] {
        renderer.apply_panel_edit(PanelEdit::scalar(control,value)).unwrap();
    }
    let reference = read(renderer,target,view,bgra);
    renderer.apply_panel_edit(PanelEdit::scalar(Control::GlassSamples,1.0)).unwrap();
    let noisy = read(renderer,target,view,bgra);
    let history_count = renderer.sample_count();
    renderer.apply_panel_edit(PanelEdit::scalar(Control::Denoise,1.0)).unwrap();
    let denoised = read(renderer,target,view,bgra);
    assert_eq!(renderer.sample_count(),history_count,"static toggle keeps actual path history");
    let repeated = read(renderer,target,view,bgra);
    assert_eq!(denoised,repeated,"post-only redraw must rebuild the overwritten raster scratch");
    let mut noisy_error = 0.0; let mut filtered_error = 0.0;
    let mut contrast = [0.0;2]; let mut ref_contrast = [0.0;2]; let mut count = [0.0;2];
    for y in 20..44 { for x in 24..104 {
        let i = y*128+x;
        noisy_error += (f64::from(noisy[i])-f64::from(reference[i])).powi(2);
        filtered_error += (f64::from(denoised[i])-f64::from(reference[i])).powi(2);
        let group = (x/4+y/4)%2;
        contrast[group] += f64::from(denoised[i]); ref_contrast[group] += f64::from(reference[i]); count[group] += 1.0;
    }}
    let detail = contrast[0]/count[0]-contrast[1]/count[1];
    let ref_detail = ref_contrast[0]/count[0]-ref_contrast[1]/count[1];
    println!("{format:?}: one-path MSE {:.2} -> {:.2}, checker contrast {:.2} / reference {:.2}",noisy_error/1920.0,filtered_error/1920.0,detail,ref_detail);
    assert!(filtered_error < noisy_error*0.85,"{format:?}: residual reconstruction must improve low-path error");
    assert!(detail > ref_detail*0.85,"{format:?}: preserve high-frequency transmitted detail");
    for i in 0..128 { assert_eq!(denoised[i],noisy[i],"uncovered background stays untouched"); }
    renderer.apply_panel_edit(PanelEdit::scalar(Control::Denoise,0.0)).unwrap();
    assert_eq!(noisy,read(renderer,target,view,bgra),"display filter never feeds back to original history");
}
