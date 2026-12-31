fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../assets/pale_sovereign.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/pale_sovereign.ico");
        res.set("ProductName", "PalePOB");
        res.set("ProductVersion", "1.3.0.0");
        res.set("FileVersion", "1.3.0.0");
        res.set(
            "FileDescription",
            "PalePOB v1.3 - Pale Sovereign, Build Optimizer and Stash Regex",
        );
        res.compile()
            .expect("failed to compile Windows icon resource");
    }
}
