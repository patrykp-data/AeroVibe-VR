#[cfg(windows)]
fn main() {
    // Every input is listed by hand: a build script that prints any `rerun-if-changed` stops
    // Cargo's default "rerun on any change in the package" tracking.
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=resources/dashboard.ico");
    println!("cargo:rerun-if-env-changed=AEROVIBE_NO_ADMIN_MANIFEST");

    let mut resource = winres::WindowsResource::new();
    resource.set_icon("resources/dashboard.ico");

    // The manifest is what makes Windows ask for administrator rights (see app.manifest): the
    // restart path kills Steam and SteamVR, stops the Steam service and takes port 27062 back from
    // whatever still owns it, and none of that is allowed for a non-elevated process.
    //
    // The resource is linked into *every* target of this package, including the test harness of
    // the binary, so a plain `cargo test` would need a UAC prompt and fails with "os error 740" on
    // a non-elevated terminal. Setting this variable builds the same code without the manifest,
    // which is all the unit tests need:
    //
    //     $env:AEROVIBE_NO_ADMIN_MANIFEST=1; cargo test -p alvr_dashboard
    //
    // Builds that are meant to be shipped (and `cargo xtask build-streamer`) must not set it.
    if std::env::var_os("AEROVIBE_NO_ADMIN_MANIFEST").is_none() {
        resource.set_manifest_file("app.manifest");
    }

    resource.compile().unwrap();
}

#[cfg(not(windows))]
fn main() {}
