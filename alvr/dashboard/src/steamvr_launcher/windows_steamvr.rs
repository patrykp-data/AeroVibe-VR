use alvr_common::debug;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// SteamVR's app id on Steam, opened through the `steam://run/<id>` protocol (equivalent to
/// `rungameid`, but the shorter documented form).
const STEAMVR_STEAM_URL: &str = "steam://run/250820";

/// Asks Steam to launch SteamVR by opening the `steam://run/250820` URL.
///
/// The only launch path that works: SteamVR accepts no port on its command line (a
/// `vrstartup.exe -port` argument is ignored - SteamVR binds `27062` regardless), so the port is
/// waited out by the caller instead of being chosen here.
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

/// `steam.exe`, derived from SteamVR's install path.
///
/// `openvrpaths.vrpath` names SteamVR's runtime directory, which is always
/// `<Steam>/steamapps/common/SteamVR` - three levels up is the Steam client itself, no registry
/// lookup needed and custom library folders keep working.
fn steam_exe_path() -> Option<PathBuf> {
    let steamvr_root = alvr_server_io::steamvr_root_dir().ok()?;

    let steam_root = steamvr_root
        .parent()? // common
        .parent()? // steamapps
        .parent()?; // Steam

    Some(steam_root.join("steam.exe"))
}

/// Asks the Steam client to close itself and its SteamVR processes, with `steam.exe -shutdown`.
///
/// A graceful shutdown closes the sockets in their proper order, so the contested port is free at
/// once instead of waiting for the kernel to release it. Returns false when `steam.exe` cannot be
/// found or spawned, so the caller can escalate to a force-kill.
pub fn shutdown_steam() -> bool {
    let Some(steam_path) = steam_exe_path() else {
        debug!("Failed to find Steam's install directory, cannot ask it to shut down");
        return false;
    };

    if !steam_path.exists() {
        debug!("steam.exe is missing at {}", steam_path.display());
        return false;
    }

    debug!("Shutting down {} with -shutdown", steam_path.display());

    match steam_shutdown_command(&steam_path).spawn() {
        Ok(_) => true,
        Err(err) => {
            debug!("Failed to run {}: {err}", steam_path.display());
            false
        }
    }
}

/// The exact command line Steam is asked to quit with: the executable plus `-shutdown`.
///
/// Split out so the argument itself can be tested; `-shutdown` is the documented switch for closing
/// the client, and a misspelled one would silently do nothing.
fn steam_shutdown_command(steam_path: &Path) -> Command {
    let mut command = Command::new(steam_path);
    command.args(["-shutdown"]).creation_flags(CREATE_NO_WINDOW);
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
    fn steam_is_asked_to_shut_down_with_the_quit_switch() {
        // `-shutdown` is the switch that closes the Steam client. A missing or renamed one would be
        // silently ignored, the client would keep running, and the restart would fall back to a
        // force-kill - i.e. the sockets would not be closed in order and the port would linger.
        let command = steam_shutdown_command(Path::new("steam.exe"));

        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![OsStr::new("-shutdown")]
        );
    }
}
