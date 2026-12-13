//! Icono del ejecutable.

fn main() {
    println!("cargo:rerun-if-changed=assets/blazon.ico");
    embed_resource::compile("blazon.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
