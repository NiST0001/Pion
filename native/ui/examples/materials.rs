use pion_ui::{color::relative_luminance, material::derive_glass_style};

fn main() {
    for base in [0x101d25, 0x808080, 0xf5f5f5] {
        let glass = derive_glass_style(base, 1.);
        println!(
            "#{base:06x}: luminance={:.4}, base={:.3}, reflection={:.3}, edge={:.3}",
            relative_luminance(base),
            glass.base_opacity,
            glass.reflection_opacity,
            glass.edge_opacity,
        );
    }
}
