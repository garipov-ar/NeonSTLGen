fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/branding/app.ico");
        winresource::WindowsResource::new()
            .set_icon("assets/branding/app.ico")
            .set("ProductName", "NeonSTLGen")
            .compile()
            .expect("embed Windows icon");
    }
}
