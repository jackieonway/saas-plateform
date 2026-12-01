fn main() {
    // Production embeds only the canonical fresh-install baseline. Legacy
    // working SQL files in this directory are deliberately not discovered.
    println!("cargo:rerun-if-changed=migrations/0001_init.sql");
    println!("cargo:rerun-if-changed=ops/identity");
}
