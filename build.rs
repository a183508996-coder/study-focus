fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/app.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/app.ico")
            .set("ProductName", "Study Focus")
            .set("FileDescription", "Study Focus")
            .compile()
            .expect("could not embed Windows application resources");
    }
}
