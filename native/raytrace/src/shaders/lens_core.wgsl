// SPDX-License-Identifier: MIT
// Resolve only. Orthographic projection draws the finite source silhouette;
// the BRDF and receiver visibility live in compute.
// Area in a unit square via Green's theorem: integrate clamp(x+1/2,0,1)
// dy while y lies in the pixel. The integral along each clipped edge is
// piecewise linear, split only where it crosses the two vertical pixel walls.
fn tab_square_edge(a: vec2f, b: vec2f) -> f32 {
    let ay = clamp(a.y,-0.5,0.5);
    let by = clamp(b.y,-0.5,0.5);
    if (ay == by) { return 0.0; }
    let x0 = mix(a.x,b.x,(ay-a.y)/(b.y-a.y))+0.5;
    let x1 = mix(a.x,b.x,(by-a.y)/(b.y-a.y))+0.5;
    let lo = min(x0,x1);
    let hi = max(x0,x1);
    if (hi <= 0.0) { return 0.0; }
    if (lo >= 1.0) { return by-ay; }
    if (lo >= 0.0 && hi <= 1.0) { return (by-ay)*(lo+hi)*0.5; }
    let u = clamp(lo,0.0,1.0);
    let v = clamp(hi,0.0,1.0);
    return (by-ay)*((v-u)*(u+v)*0.5+max(hi-1.0,0.0))/(hi-lo);
}

fn tab_square_coverage(light: UiLight, shape: UiTrapezoid, d: vec2f, dist: f32, pixel_width: f32) -> f32 {
    let diagonal = 0.70710678*pixel_width;
    if (dist >= diagonal) { return 0.0; }
    if (dist <= -diagonal) { return 1.0; }
    let p = ui_trapezoid_vertices(light);
    let p0 = (p[0]-d)/pixel_width;
    let p1 = (p[1]-d)/pixel_width;
    let p2 = (p[2]-d)/pixel_width;
    let p3 = (p[3]-d)/pixel_width;
    var area = tab_square_edge(p0,p1)+tab_square_edge(p1,p2)+tab_square_edge(p2,p3)+tab_square_edge(p3,p0);
    let r = shape.radius/pixel_width;
    for (var i = 0u; i < 4u; i++) {
        let fillet = ui_trapezoid_fillet(light,shape,i);
        let vertex = (fillet.vertex-d)/pixel_width;
        let center = (fillet.center-d)/pixel_width;
        let a = center+r*fillet.normal_in;
        let b = center+r*fillet.normal_out;
        if (any(ui_trapezoid_fillet_box_distance(vertex,a,b) >= vec2f(0.5))) { continue; }
        // Replace the intersecting sharp tip with inscribed arc chords.
        // Double the shared geometry's angular resolution for display DPI.
        let angle = ui_trapezoid_fillet_step(fillet);
        let c = sqrt(0.5*(1.0+angle.x));
        let s = angle.y/(2.0*c);
        var n = fillet.normal_in;
        var prev = a;
        area += tab_square_edge(b,vertex)+tab_square_edge(vertex,a);
        for (var j = 1u; j <= 2u*fillet.chords; j++) {
            n = c*n+s*lens_light_perp(n);
            let next = select(center+r*n,b,j == 2u*fillet.chords);
            area += tab_square_edge(prev,next);
            prev = next;
        }
    }
    return clamp(area,0.0,1.0);
}

// Intersect the existing equal-area disk with both the finite capsule and
// its source clip. A center test gives both neighbors the entire aperture
// when a shared clip plane lands at the center, and drops partial pixels
// when the center falls just outside. This is direct-only; R keeps its own
// source integration and receiver footprint.
fn graded_direct_coverage(shape: LensRegularArea, aperture: f32) -> f32 {
    if (all(shape.clip >= vec4f(aperture))) {
        return lens_light_capsule(shape.d,shape.edge,shape.radial,shape.outer,aperture);
    }
    if (any(shape.clip <= vec4f(-aperture)) || length(shape.radial) >= shape.outer+aperture) { return 0.0; }
    let x = clamp(vec2f(-shape.clip.x,shape.clip.z)/aperture,vec2f(-1.0),vec2f(1.0));
    let y = clamp(vec2f(-shape.clip.y,shape.clip.w)/aperture,vec2f(-1.0),vec2f(1.0));
    let full_capsule = length(shape.radial)+aperture <= shape.outer;
    if (full_capsule && y.x == -1.0 && y.y == 1.0) {
        return lens_light_cap(1.0+x.y,1.0,1.0)-lens_light_cap(1.0+x.x,1.0,1.0);
    }
    if (full_capsule && x.x == -1.0 && x.y == 1.0) {
        return lens_light_cap(1.0+y.y,1.0,1.0)-lens_light_cap(1.0+y.x,1.0,1.0);
    }
    // Vertical chords of the disk/capsule intersection, clipped before
    // accumulation. Integrate in angle to avoid the disk rim singularity.
    let theta = asin(x);
    var area = 0.0;
    var strip = 0.0;
    for (var i = 0u; i < 16u; i++) {
        let t = mix(theta.x,theta.y,(f32(i)+0.5)/16.0);
        let dx = sin(t);
        let dy = cos(t);
        let capsule = (lens_clip_capsule_chord(shape.edge.yx,shape.outer,shape.d.x+dx*aperture)-shape.d.y)/aperture;
        let lo = max(-dy,max(y.x,capsule.x));
        let hi = min(dy,min(y.y,capsule.y));
        area += max(0.0,hi-lo)*dy;
        strip += 2.0*dy*dy;
    }
    if (strip <= 0.0) { return 0.0; }
    let disk_strip = lens_light_cap(1.0+x.y,1.0,1.0)-lens_light_cap(1.0+x.x,1.0,1.0);
    return disk_strip*clamp(area/strip,0.0,1.0);
}

struct LensCore {
    solid: vec3f,
    tab: vec3f,
    coverage: f32,
    surface: vec3f,
    surface_coverage: f32,
}
fn direct_lamp_coverage(mount: LensMount, spot: vec2f, extent: f32, square: bool,
        candidates: ChatMask, coverage: f32) -> f32 {
    if (lens_source.base.y == 6u) { return coverage; }
    if (coverage <= 0.0 || !chat_mask_any(candidates)) { return coverage; }
    return direct_visible_coverage(direct_source(mount.light,spot),spot,extent,square,
        direct_light_plane(mount),candidates,coverage);
}

fn lens_core(spot: vec2f, pixel_width: f32, aperture: f32) -> LensCore {
    var sum = vec3f(0.0);
    var candidates = chat_mask_empty();
    var check_panes = chat_foreground_start() < min(u.viewport.z,CHAT_CAPACITY);
    let pane_reach = max(aperture,0.5*pixel_width);
    var tab = vec3f(0.0);
    var tab_coverage = 0.0;
    var surface = vec3f(0.0);
    var surface_coverage = 0.0;
    var partial_tabs = 0u;
    let count = lens_light_count();
    let mount_reach = vec2f(0.0,lens_topbar_source_raise());
    let span = ui_style.indices.z;
    let stride = select(span,count,span == 0u);
    var end = 0u;
    for (var batch = 0u; end < count; batch++) {
        let begin = end;
        end = begin + min(stride,count-begin);
        if (span != 0u && batch < 4u) {
            let bounds = ui_style.light_span_bounds[batch];
            if (any(bounds.xy > bounds.zw)) { continue; } // Empty before footprint expansion.
            let margin = max(aperture,0.5*pixel_width);
            // Match lens_light_aabb's outward arithmetic, with slack for rounding
            // and denorm flushing. Bounds are < 1e20; huge footprints bypass culling.
            if (margin < 1.0e30) {
                let scale = max(max(abs(bounds.xy),abs(bounds.zw)),vec2f(margin));
                let reach = vec2f(margin) + mount_reach + (scale*9.536743e-7 + vec2f(1.0e-37));
                if (any(spot < bounds.xy-reach) || any(spot > bounds.zw+reach)) { continue; }
            }
        }
        for (var i = begin; i < end; i++) {
            let mount = lens_mounted_light(ui_lights[i]);
            let light = mount.light;
            if (!lens_light_enabled(light)) { continue; }
            if (lens_source.base.y == 6u) {
                let plane = direct_light_plane(mount);
                if (plane < bitcast<f32>(lens_source.crop.x) || plane >= bitcast<f32>(lens_source.base.z)) { continue; }
            }
            let film = ui_light_kind(light) == UI_LIGHT_FILM_BAND;
            let rounded = ui_light_kind(light) == UI_LIGHT_ROUNDED_TRAPEZOID;
            if (!lens_light_aabb(light,spot,select(aperture,0.5*pixel_width,rounded || film))) { continue; }
            if (check_panes) {
                candidates = direct_candidates(spot-pane_reach,spot+pane_reach);
                check_panes = false;
            }
            if (film) {
                let coverage = lens_film_square_coverage(light,spot,pixel_width);
                sum += lens_light_rgb(light)*direct_lamp_coverage(mount,spot,0.5*pixel_width,true,candidates,coverage);
                continue;
            }
            if (ui_is_trapezoid(light)) {
                let d = spot-light.position.xy;
                let shape = ui_trapezoid(light);
                let contact = ui_trapezoid_contact(shape,d);
                let rgb = lens_light_rgb(light);
                if (rounded) {
                    let coverage = direct_lamp_coverage(mount,spot,0.5*pixel_width,true,candidates,
                        tab_square_coverage(light,shape,d,contact.distance,pixel_width));
                    if (coverage >= 1.0) { sum += rgb; }
                    else if (coverage > 0.0) {
                        partial_tabs += 1u;
                        if (partial_tabs == 1u) {
                            tab = rgb;
                            tab_coverage = coverage;
                        } else {
                            sum += rgb*coverage;
                        }
                    }
                } else {
                    let coverage = lens_trapezoid_coverage(light,shape,d,contact.distance,aperture);
                    sum += rgb*direct_lamp_coverage(mount,spot,aperture,false,candidates,coverage);
                }
                continue;
            }
            let shape = lens_regular_area(light,spot);
            if (!(shape.outer > 0.0)) { continue; }
            var coverage = 0.0;
            if (ui_is_graded_segment(light)) {
                coverage = graded_direct_coverage(shape,aperture);
            } else {
                coverage = lens_regular_coverage(ui_light_kind(light),shape,aperture);
            }
            coverage = direct_lamp_coverage(mount,spot,aperture,false,candidates,coverage);
            let rgb = lens_light_rgb(light)*lens_profile(light,spot);
            if (mount.tab_surface) {
                surface = rgb;
                surface_coverage = coverage;
            } else {
                sum += rgb*coverage;
            }
        }
    }
    let material = ui_material;
    let power = lens_cross_rgb(material);
    let cross_interval = lens_source.base.y != 6u ||
        (UI_EMITTER_PLANE_Z >= bitcast<f32>(lens_source.crop.x) && UI_EMITTER_PLANE_Z < bitcast<f32>(lens_source.base.z));
    if (any(power > vec3f(0.0)) && cross_interval) {
        let shape = lens_cross_area(material);
        let d = spot-material.position.xy;
        if (all(shape.ext < vec2f(1.0e20)) && all(abs(d) < shape.ext+aperture)) {
            let q = abs(ui_cross_local(d,shape.rot,shape.scale));
            var coverage = lens_cross_coverage(shape,d,q,aperture);
            if (coverage > 0.0) {
                if (check_panes) { candidates = direct_candidates(spot-aperture,spot+aperture); }
                if (chat_mask_any(candidates) && lens_source.base.y != 6u) {
                    coverage = direct_visible_coverage(direct_cross_source(material.position.xy,shape),spot,aperture,false,
                        UI_EMITTER_PLANE_Z,candidates,coverage);
                }
            }
            sum += power*coverage;
        }
    }
    // The UI has one active tab. If arbitrary rounded fixtures overlap,
    // their joint coverage is unknown; retain radiance averaging there.
    if (partial_tabs > 1u) {
        sum += tab*tab_coverage;
        tab_coverage = 0.0;
    }
    return LensCore(sum,tab,tab_coverage,surface,surface_coverage);
}
