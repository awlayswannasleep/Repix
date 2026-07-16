// SPDX-License-Identifier: GPL-3.0-or-later
fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // The prebuilt onnxruntime static libs reference DirectML.dll even
        // though only the CPU EP is used. Delay-load it so the exe starts on
        // machines that don't ship DirectML.dll (it is never actually loaded).
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:DirectML.dll");
        println!("cargo:rustc-link-lib=delayimp");

        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Repix");
        res.set("FileDescription", "Repix — pixel downscaler with background removal");
        if let Err(e) = res.compile() {
            println!("cargo:warning=failed to embed icon: {e}");
        }
    }
}
