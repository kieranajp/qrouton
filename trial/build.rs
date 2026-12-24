use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=QROUTON_BUILD");
    let build = env::var("QROUTON_BUILD").unwrap_or_else(|_| {
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .unwrap_or_else(|| "dev".into())
    });
    println!("cargo:rustc-env=QROUTON_BUILD={build}");
}
