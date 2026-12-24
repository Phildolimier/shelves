// Embeds the tray icons (shelves.rc) into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=shelves.rc");
    println!("cargo:rerun-if-changed=assets");

    match embed_resource::compile("shelves.rc", embed_resource::NONE) {
        embed_resource::CompilationResult::NotAttempted(why) => {
            // No resource compiler. The app still works, with a generic tray icon.
            println!("cargo:warning=Building without the Shelves icons: {why}");
        }
        result => result.manifest_optional().unwrap(),
    }
}
