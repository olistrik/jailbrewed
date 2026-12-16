fn main() {
    embuild::espidf::sysenv::output();

    // Build time (Unix seconds), part of BUILD_ID, so PING shows which build runs.
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    println!("cargo:rustc-env=BUILD_TIME={t}");
    println!("cargo:rerun-if-changed=src");
}
