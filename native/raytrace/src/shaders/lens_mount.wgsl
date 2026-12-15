// SPDX-License-Identifier: MIT
// Physical light-plane placement shared by reflection and direct visibility.
const UI_LIGHT_MAX_STANDOFF_PX: f32 = 120.0;
// Local only; keep the mount identity alongside its shifted XY geometry.
struct LensMount { light: UiLight, tab_surface: bool }

fn lens_surface_emitter(mount: LensMount) -> bool {
    return mount.tab_surface || mount.light.shape.x == UI_LIGHT_MESSAGE_STRIP;
}

fn lens_light_mount_plane(front: f32, max_rise: f32) -> f32 {
    let rise = min(max_rise, 0.5 * max(UI_EMITTER_PLANE_Z - front, 0.0));
    return min(UI_EMITTER_PLANE_Z, front + rise);
}

fn lens_corner_mount_plane(light: UiLight, front: f32) -> f32 {
    return lens_light_mount_plane(front, -light.shape.y);
}

fn lens_topbar_plane(light: UiLight) -> f32 {
    let index = ui_style.indices.y;
    if (index >= min(u.counts.x,arrayLength(&primitives))) { return UI_EMITTER_PLANE_Z; }
    let bar = lens_panel(index,3u);
    if (!lens_registered(bar,3u)) { return UI_EMITTER_PLANE_Z; }
    let shape = lens_shape(bar);
    // Start from the highest point of glass under the source in Y, including
    // the joined bar's recessed seat. The mount only changes the source Z.
    let y = clamp(bar.a.y, light.params.y, light.params.w);
    let top = lens_face(vec2f(0.0, light.params.w - bar.a.y), shape);
    let seat = bar.a.z + lens_face(vec2f(0.0, y - bar.a.y), shape).height;
    let bottom = bar.a.y - bar.b.y;
    // The flush lip and tab come from the same layout edge, rounded through
    // different center/extent arithmetic. The tolerance covers that tie only.
    let tie = 4.7683716e-7 * max(1.0, abs(bar.a.y) + bar.b.y);
    if (abs(light.params.y - bottom) <= tie) {
        let lip = bar.a.z + shape.half_size.z - shape.edge;
        // A shallow bracket three tab heights above the lip keeps the
        // emitter near the roll. A deeper shoulder can lift that bracket
        // just enough to clear the highest glass beneath the source.
        let package_depth = 6.0 * light.shape.z;
        let clearance = min(0.125 * light.shape.w, 0.25 * light.shape.z);
        return min(UI_EMITTER_PLANE_Z, max(lip + package_depth, seat + clearance));
    }
    // Preserve the mount for non-flush trapezoid records. Rounded records
    // reuse the stand-off lane for their signed radius.
    let standoff = select(light.position.w, 64.0 * light.shape.w, ui_light_kind(light) == UI_LIGHT_ROUNDED_TRAPEZOID);
    let raised = min(seat + standoff, UI_EMITTER_PLANE_Z);
    let ray = reflect(-LENS_VIEW, top.normal);
    if (ray.y >= 0.0) { return raised; }
    let travel = 1.5 * light.shape.z;
    if ((raised - bar.a.z - top.height) * (-ray.y) <= travel * ray.z) { return raised; }
    let overlap_z = bar.a.z + top.height + travel * max(ray.z, 0.0) / (-ray.y);
    return min(raised, max(seat + light.shape.w, overlap_z));
}

// Place a flush underline on the inner lip of the measured lower bevel.
// Both optical and direct paths consume this same finite source geometry.
fn lens_topbar_source_raise() -> f32 {
    let index = ui_style.indices.y;
    if (index >= min(u.counts.x,arrayLength(&primitives))) { return 0.0; }
    let bar = primitives[index];
    if (!lens_registered(bar,3u)) { return 0.0; }
    return lens_shape(bar).edge;
}

// Resolve and flat Screen receivers share the measured lamp boxes. Include
// the underline's rise, footprint expansion and the original rounding slack.
fn lens_span_misses(bounds: vec4f, spot: vec2f, margin: f32, mount_reach: vec2f) -> bool {
    if (any(bounds.xy > bounds.zw)) { return true; }
    if (margin < 1.0e30) {
        let scale = max(max(abs(bounds.xy),abs(bounds.zw)),vec2f(margin));
        let reach = vec2f(margin) + mount_reach + (scale*9.536743e-7 + vec2f(1.0e-37));
        return any(spot < bounds.xy-reach) || any(spot > bounds.zw+reach);
    }
    return false;
}

fn lens_mounted_light(light: UiLight) -> LensMount {
    if (light.shape.x != 2.25) { return LensMount(light,false); }
    let index = ui_style.indices.y;
    if (index >= min(u.counts.x,arrayLength(&primitives))) { return LensMount(light,false); }
    let bar = primitives[index];
    if (!lens_registered(bar,3u)) { return LensMount(light,false); }
    let bottom = bar.a.y - bar.b.y;
    let tie = 4.7683716e-7 * max(1.0,abs(bar.a.y) + bar.b.y);
    if (abs(light.params.y - bottom) > tie) { return LensMount(light,false); }
    let rise = lens_shape(bar).edge;
    var mounted = light;
    mounted.position += vec4f(0.0,rise,0.0,rise);
    mounted.params += vec4f(0.0,rise,0.0,rise);
    return LensMount(mounted,ui_style.appearances[0].extra.z == 1.0);
}

// Shared by direct visibility and the lightweight reflected source lobe.
fn direct_light_plane(mount: LensMount) -> f32 {
    let light = mount.light;
    if (light.shape.x == 2.5 || light.shape.x == UI_LIGHT_MESSAGE_STRIP) { return -light.shape.y; }
    if (ui_light_kind(light) == 2.0 && light.shape.y < 0.0 && ui_style.appearances[0].extra.z == 1.0) {
        let index = lens_source.base.x;
        if (index < min(u.counts.x,arrayLength(&primitives))) {
            let p = primitives[index];
            if (lens_registered(p,0u)) { return lens_corner_mount_plane(light,p.a.z+p.b.z); }
        }
    }
    if (light.shape.x == 2.25) {
        let index = ui_style.indices.y;
        if (index < min(u.counts.x,arrayLength(&primitives))) {
            let indices = vec4u(lens_source.base.x,ui_material.indices.x,ui_style.indices.xy);
            joined = lens_join(indices,min(u.counts.x,arrayLength(&primitives)));
            let bar = lens_panel(index,3u);
            if (lens_registered(bar,3u)) {
                // Use the joined panel's real front and the same finite-source
                // stand-off as card/composer corners. shape.w is the reciprocal
                // logical viewport height; XY stays on the measured inner lip.
                let shape = lens_shape(bar);
                if (!mount.tab_surface) { return bar.a.z + shape.half_size.z + 0.25 * light.shape.w; }
                return lens_light_mount_plane(bar.a.z + shape.half_size.z,
                    UI_LIGHT_MAX_STANDOFF_PX * light.shape.w);
            }
        }
    }
    if (ui_is_trapezoid(light) && light.position.w > 0.0) {
        let indices = vec4u(lens_source.base.x,ui_material.indices.x,ui_style.indices.xy);
        joined = lens_join(indices,min(u.counts.x,arrayLength(&primitives)));
        return lens_topbar_plane(light);
    }
    return UI_EMITTER_PLANE_Z;
}
