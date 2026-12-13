fn main() {
    println!("cargo:rerun-if-changed=data");
    glib_build_tools::compile_resources(&["data"], "data/resources.gresource.xml", "lijnctrl.gresource");
}
