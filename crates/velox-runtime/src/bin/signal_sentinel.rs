#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
fn main() -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    args.insert(0, "sentinel".into());
    velox_runtime::cli::run(&args)
}
#[cfg(not(all(target_os = "linux", target_has_atomic = "64")))]
fn main() {
    eprintln!("Linux 64-bit atomic shared memory required");
    std::process::exit(2);
}
