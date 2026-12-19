//! Self-update from the project's GitHub Releases (`:upgrade`, `--upgrade`).
//!
//! The work is done by `rsupd`: it asks the GitHub API for the latest
//! release, picks the asset built for this exact target
//! (`rsvi_<target-triple>.zst`), checks it against the SHA-256 digest GitHub
//! reports, and swaps it in place of the running executable. Nothing is
//! restarted: the new binary is used the next time rsvi starts.
//!
//! Compiled out without the `upgrade` cargo feature (for packaged builds that
//! are updated by their package manager).

/// The version this binary was built as.
#[cfg(feature = "upgrade")]
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Checks for a newer release and installs it. `force` installs the latest
/// release even when it is not newer than this build. Returns the message to
/// show the user.
#[cfg(feature = "upgrade")]
pub fn run(force: bool) -> Result<String, String> {
    // A release is "newer" by semver; claiming to be 0.0.0 makes any of them
    // qualify, which is all a forced reinstall needs.
    let current = if force { "0.0.0" } else { VERSION };
    let updater = rsupd::Updater::builder(env!("CARGO_PKG_NAME"), current)
        .github(env!("CARGO_PKG_REPOSITORY"))
        .auto_restart(false)
        .build()
        .map_err(|e| e.to_string())?;
    let found = updater
        .check()
        .map_err(|e| format!("cannot check for a new release: {e}"))?;
    let Some(release) = found else {
        return Ok(format!(
            "rsvi {VERSION}: no newer release for {}",
            rsupd::TARGET
        ));
    };
    let path = updater
        .install(&release)
        .map_err(|e| format!("cannot install rsvi {}: {e}", release.version()))?;
    Ok(format!(
        "rsvi {} installed as {} (was {VERSION}); it is used from the next start",
        release.version(),
        path.display()
    ))
}

#[cfg(not(feature = "upgrade"))]
pub fn run(_force: bool) -> Result<String, String> {
    Err("this build of rsvi has no updater (built without the \"upgrade\" feature)".into())
}
