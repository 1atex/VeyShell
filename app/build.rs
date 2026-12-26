fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=veyra.ico");
    winresource::WindowsResource::new()
        .set_icon("veyra.ico")
        .set("ProductName", "VeyShell")
        .set("FileDescription", "VeyShell SSH")
        .compile()
}
