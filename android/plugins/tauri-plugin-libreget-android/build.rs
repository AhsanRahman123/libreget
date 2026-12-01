const COMMANDS: &[&str] = &["get_runtime_capabilities"];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
