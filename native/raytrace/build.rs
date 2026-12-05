//! Generate cached full, uncached full and transmission from one authored lens.
//! Only the cache binding and its accessors differ between the full recipes.
use std::{env, fs, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section { Common, Reflect, Cache }

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut full = Vec::new();
    let mut uncached = Vec::new();
    let mut transmission = Vec::new();
    for (name, reflection_library) in [
        ("light_support", false), ("ui_material", false), ("media_sample", false),
        ("lens_area", true), ("lens_lights", true), ("lens_bevel_lamp", true),
        ("lens_geometry", false), ("lens_mount", true), ("chat_geometry", false),
        ("chat_glass", false), ("lens_optics", false),
    ] {
        let path = format!("src/shaders/{name}.wgsl");
        println!("cargo:rerun-if-changed={path}");
        let source = fs::read_to_string(&path).unwrap();
        let mut all = String::new();
        let mut plain = String::new();
        let mut through = String::new();
        let mut section = Section::Common;
        for line in source.split_inclusive('\n') {
            match line.trim() {
                marker @ ("// @lens:reflect" | "// @lens:cache") => {
                    assert!(section == Section::Common, "nested section in {path}");
                    section = if marker == "// @lens:cache" { Section::Cache } else { Section::Reflect };
                }
                "// @lens:end" => {
                    assert!(section != Section::Common, "unmatched end in {path}");
                    section = Section::Common;
                }
                _ if line.starts_with("// @lens:uncached ") => {
                    assert!(section == Section::Cache, "uncached alternative outside cache section in {path}");
                    plain.push_str(line.strip_prefix("// @lens:uncached ").unwrap());
                }
                _ if line.starts_with("// @lens:off ") => {
                    assert!(section == Section::Common, "overlapping recipes in {path}");
                    through.push_str(line.strip_prefix("// @lens:off ").unwrap());
                }
                _ => {
                    assert!(!line.trim_start().starts_with("// @lens:"), "unknown section in {path}");
                    all.push_str(line);
                    if section != Section::Cache { plain.push_str(line); }
                    if section == Section::Common && !reflection_library { through.push_str(line); }
                }
            }
        }
        assert!(section == Section::Common, "unclosed section in {path}");
        full.push(all);
        uncached.push(plain);
        if !reflection_library { transmission.push(through); }
    }
    fs::write(out.join("lens_full.wgsl"), full.join("\n")).unwrap();
    fs::write(out.join("lens_full_uncached.wgsl"), uncached.join("\n")).unwrap();
    fs::write(out.join("lens_transmission.wgsl"), transmission.join("\n")).unwrap();
}
