fn main() {
    // Blueprint templates are compiled by the gtk4 macros; recompile when they change.
    println!("cargo:rerun-if-changed=src/ui");
    glib_build_tools::compile_resources(
        &["data"],
        "data/contacts.gresource.xml",
        "contacts.gresource",
    );
}
