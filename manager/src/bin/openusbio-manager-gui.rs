#![windows_subsystem = "windows"]

fn main() {
    if let Err(error) = openusbio_manager::run_gui() {
        native_windows_gui::error_message(openusbio_manager::PRODUCT_NAME, &error.to_string());
        std::process::exit(1);
    }
}
