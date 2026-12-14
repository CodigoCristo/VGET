//! Pone el icono y los datos del programa en el `.exe` de Windows. En Linux y
//! macOS no hace nada.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/vget.ico");
    // El sistema para el que se compila, no en el que se compila.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/vget.ico")
        .set("ProductName", "VGET")
        .set("FileDescription", "VGET");
    if let Err(error) = resource.compile() {
        panic!("No se pudo poner el icono en el .exe: {error}");
    }
}
