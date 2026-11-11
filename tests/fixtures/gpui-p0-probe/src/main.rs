// Compile-only API wiring: function pointers are never invoked, so no GUI starts.
#[cfg(target_os = "linux")]
fn wayland_application() -> gpui::Application {
    gpui_platform::linux(gpui::WindowingModes::WAYLAND)
}

fn api_wiring() {
    let _: fn() -> gpui::Application = gpui_platform::application;
    #[cfg(target_os = "linux")]
    let _: fn() -> gpui::Application = wayland_application;
    let _: fn(&mut gpui::App) = gpui_component::init;
    let _ = std::any::type_name::<gpui_base::Button>();
    let _ = std::any::type_name::<gpui_component::button::Button>();
}

fn main() {
    api_wiring();
}

#[cfg(test)]
mod asset_probe;

#[cfg(test)]
mod startup_state;

#[cfg(test)]
mod tests {
    #[test]
    fn compile_time_api_wiring() {
        super::api_wiring();
    }
}
