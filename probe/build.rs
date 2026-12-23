fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../proto");
    tonic_build::configure().build_server(false).compile_protos(
        &[
            "../proto/qrouton/v1/workbench.proto",
            "../proto/qrouton/v1/events.proto",
            "../proto/qrouton/v1/sessions.proto",
            "../proto/qrouton/v1/settings.proto",
        ],
        &["../proto"],
    )
}
