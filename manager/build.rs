use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/manager.ico");
    println!("cargo:rerun-if-changed=assets/manager.rc");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output")).join("manager.res");
    let rc = env::var_os("WindowsSdkVerBinPath")
        .map(|path| PathBuf::from(path).join("x64/rc.exe"))
        .filter(|path| path.is_file())
        .or_else(|| {
            let directory =
                PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            fs::read_dir(directory)
                .ok()?
                .flatten()
                .map(|version| version.path().join("x64/rc.exe"))
                .filter(|path| path.is_file())
                .max()
        })
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let major = env::var("CARGO_PKG_VERSION_MAJOR").expect("Cargo major version");
    let minor = env::var("CARGO_PKG_VERSION_MINOR").expect("Cargo minor version");
    let patch = env::var("CARGO_PKG_VERSION_PATCH").expect("Cargo patch version");
    let display = format!("{major}.{minor}.{patch}");
    let resource = output.with_extension("rc");
    let template = fs::read_to_string("assets/manager.rc").expect("Read resource template");
    let icon = env::current_dir()
        .expect("Manager directory")
        .join("assets/manager.ico");
    let contents = template
        .replace("OPENUSBIO_VERSION", &format!("{major},{minor},{patch},0"))
        .replace("OPENUSBIO_DISPLAY_VERSION", &format!("\"{display}\""))
        .replace(
            "assets/manager.ico",
            &icon.to_string_lossy().replace('\\', "/"),
        );
    fs::write(&resource, contents).expect("Write Windows resource script");
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&output)
        .arg(&resource)
        .status()
        .expect("Windows SDK resource compiler");
    assert!(
        status.success(),
        "Cannot compile the manager Windows resources"
    );
    println!(
        "cargo:rustc-link-arg-bin=openusbio-manager-gui={}",
        output.display()
    );
}
