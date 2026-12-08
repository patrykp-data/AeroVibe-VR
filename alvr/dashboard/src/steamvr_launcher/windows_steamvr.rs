use alvr_common::debug;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// SteamVR's app id on Steam, opened through the `steam://run/<id>` protocol (equivalent to
/// `rungameid`, but the shorter documented form).
const STEAMVR_STEAM_URL: &str = "steam://run/250820";

/// Asks Steam to launch SteamVR by opening the `steam://run/250820` URL.
///
/// Only the fallback for a missing `vrstartup.exe`: a `steam://` launch cannot carry a port, so it
/// always starts SteamVR on the default `27062` - the very port [`launch_vrstartup`] avoids.
/// Returns false only when the shell could not be started at all; a URL that Steam itself refuses
/// just shows up in Steam's own log.
pub fn launch_steamvr_with_steam() -> bool {
    // The empty argument is `start`'s window title; without it a quoted URL would be taken as one.
    Command::new("cmd")
        .args(["/C", "start", "", STEAMVR_STEAM_URL])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

/// Launches SteamVR's own startup executable with an explicit port: `vrstartup.exe -port <port>`.
///
/// This is the main launch path because it is the only one that can carry a port. The
/// `steam://run/250820` URL below always starts SteamVR on its default `27062`, and on Windows that
/// port can stay taken by a socket that outlived its process - a kill frees no socket and no wait
/// expires one. Starting SteamVR on a port of our choosing skips the blocked one entirely, so
/// SteamVR never gets to ask "Port in use. Kill process?".
///
/// Returns false when SteamVR's install directory or `vrstartup.exe` cannot be found, so the caller
/// can fall back to the `steam://` URL.
pub fn launch_vrstartup(port: u16) -> bool {
    let vrstartup_path = match alvr_server_io::steamvr_root_dir() {
        Ok(root) => root.join("bin").join("win64").join("vrstartup.exe"),
        Err(err) => {
            debug!("Failed to find the SteamVR install directory: {err:?}");
            return false;
        }
    };

    if !vrstartup_path.exists() {
        debug!(
            "SteamVR's vrstartup.exe is missing at {}",
            vrstartup_path.display()
        );
        return false;
    }

    debug!("Launching {} -port {port}", vrstartup_path.display());

    match vrstartup_command(&vrstartup_path, port).spawn() {
        Ok(_) => true,
        Err(err) => {
            debug!("Failed to launch {}: {err}", vrstartup_path.display());
            false
        }
    }
}

/// The exact command line SteamVR is started with: the executable plus `-port <port>`.
///
/// Split out so the argument itself can be tested; the port flag is the whole point of launching
/// the executable instead of the `steam://` URL.
fn vrstartup_command(vrstartup_path: &Path, port: u16) -> Command {
    let mut command = Command::new(vrstartup_path);
    command
        .args(["-port", &port.to_string()])
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// Force-terminates a process with PowerShell's `Stop-Process -Id <pid> -Force`.
///
/// Returns whether PowerShell reported success. This is tried before `taskkill` because the two
/// reach different leftovers: a process that `taskkill /F /PID` refuses with "access denied" is
/// often gone after `Stop-Process`, and the other way round. `-ErrorAction Stop` makes a failure a
/// non-zero exit code instead of a warning on stderr, so the caller can fall back.
pub fn stop_process(pid: u32) -> bool {
    let script = format!("Stop-Process -Id {pid} -Force -ErrorAction Stop");

    match Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(output) => {
            if !output.status.success() {
                debug!(
                    "Stop-Process {pid} failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                );
            }

            output.status.success()
        }
        Err(err) => {
            debug!("Failed to run powershell.exe: {err}");
            false
        }
    }
}

/// Force-terminates a process with `taskkill /F /PID`.
///
/// Kept as the fallback for [`stop_process`]: it is a tiny native tool, so it still runs when
/// PowerShell is slow to start or blocked by policy. Failures are ignored on purpose, the same way
/// [`kill_process_by_image_name`] ignores them.
pub fn kill_process(pid: u32) {
    Command::new("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok();
}

/// Force-terminates every process with the given image name (e.g. `adb.exe`), using
/// `taskkill /F /IM`.
///
/// Failures are ignored on purpose: an image that is not running fails with "not found", and a
/// process owned by another account fails with "access denied". Neither is required for the restart
/// to succeed, so the exit code is not inspected. (The dashboard runs elevated, which is what makes
/// this work against the SYSTEM-owned `steamservice.exe` as well.)
pub fn kill_process_by_image_name(image_name: &str) {
    Command::new("taskkill.exe")
        .args(["/F", "/IM", image_name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok();
}

/// Stops the Steam service, with `sc stop steamservice`.
///
/// The service is what starts `vrserver.exe` again shortly after it was killed, and it owns
/// `steamservice.exe`, which runs as SYSTEM. Stopping it needs administrator rights - the reason
/// the dashboard carries a `requireAdministrator` manifest. Failures are only logged: Steam starts
/// the service again when it needs it, so a refusing service must not block the restart.
pub fn stop_steam_service() {
    match Command::new("sc.exe")
        .args(["stop", "steamservice"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        // `sc` reports "The service has not been started" (1062) with a non-zero exit code, which is
        // not a problem: the service is already in the state the restart wants it to be in.
        Ok(output) if !output.status.success() => {
            debug!(
                "sc stop steamservice: {}",
                String::from_utf8_lossy(&output.stdout).trim()
            );
        }
        Err(err) => debug!("Failed to run sc.exe: {err}"),
        Ok(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn vrstartup_is_given_the_port_to_start_on() {
        // `-port <port>` is what keeps SteamVR off the blocked default port. A missing or renamed
        // flag would be silently ignored and SteamVR would be back on 27062, so the exact argument
        // list is the part worth pinning down.
        let command = vrstartup_command(Path::new("vrstartup.exe"), 30001);

        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![OsStr::new("-port"), OsStr::new("30001")]
        );
    }
}
