// The release binary embeds web/dist (rust-embed). Vite renames assets on
// every change, so tell cargo to rebuild when anything in that folder
// changes; otherwise `cargo build --release` can embed a stale UI.
fn main() {
    println!("cargo:rerun-if-changed=web/dist");
}
