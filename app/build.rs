fn main() {
    slint_build::compile("ui/main.slint").expect("window description");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // The icon Windows shows for the program file.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon.ico")
            .compile()
            .expect("program icon");
    }
}
