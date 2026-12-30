fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../proto");
    tonic_build::configure().build_server(false).compile_protos(
        &[
            "../proto/qrouton/v1/workbench.proto",
            "../proto/qrouton/v1/assets.proto",
            "../proto/qrouton/v1/events.proto",
            "../proto/qrouton/v1/sessions.proto",
            "../proto/qrouton/v1/settings.proto",
            "../proto/qrouton/v1/first_run.proto",
            "../proto/qrouton/v1/placement.proto",
            "../proto/qrouton/v1/picker.proto",
            "../proto/qrouton/v1/profiles.proto",
            "../proto/qrouton/v1/updates.proto",
        ],
        &["../proto"],
    )
}
