//! Assemble the single screen-space glass shader from shared source helpers.
use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let screen = ["light_support", "ui_material", "media_sample", "lens_geometry", "lens_mount",
        "chat_geometry", "chat_hit", "lens_background", "lens_screen"]
        .map(|name| {
            let path = format!("src/shaders/{name}.wgsl");
            println!("cargo:rerun-if-changed={path}");
            fs::read_to_string(path).unwrap()
        }).join("\n");
    fs::write(out.join("lens_screen.wgsl"), screen).unwrap();
}
