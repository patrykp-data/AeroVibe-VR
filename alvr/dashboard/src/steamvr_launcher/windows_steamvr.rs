use alvr_common::debug;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// SteamVR's app id on Steam, opened through the `steam://run/<id>` protocol (equivalent to
/// `rungameid`, but the shorter documented form).
const STEAMVR_STEAM_URL: &str = "steam://run/250820";

/// Asks Steam to launch SteamVR by opening the `steam://run/250820` URL.
///
/// Returns false only when the shell could not be started at all; a URL that Steam itself refuses
/// just shows up in Steam's own log. Going through Steam's launcher is what avoids the "Kill
/// process?" window: Steam dials the previous SteamVR instance and handles the port handshake
/// itself, while a direct `vrstartup.exe` start only finds the port busy.
pub fn launch_steamvr_with_steam() -> bool {
    // The empty argument is `start`'s window title; without it a quoted URL would be taken as one.
    Command::new("cmd")
        .args(["/C", "start", "", STEAMVR_STEAM_URL])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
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

/// PIDs of the processes that own the given *local* port, read from `netstat -ano`.
///
/// Used to find the leftover SteamVR process that still holds port 27062: without killing it,
/// the next launch fails and SteamVR shows its own "Kill process?" dialog.
pub fn list_port_owner_pids(port: u16) -> Vec<u32> {
    let output = Command::new("netstat.exe")
        .arg("-ano")
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    match output {
        Ok(output) => parse_netstat_pids(&String::from_utf8_lossy(&output.stdout), port),
        Err(_) => Vec::new(),
    }
}

/// Extracts the owning PIDs of `port` from the text printed by `netstat -ano`.
///
/// A row looks like `TCP  0.0.0.0:27062  0.0.0.0:0  LISTENING  1234`. UDP rows have no state
/// column, so the PID is taken from the end of the row instead of from a fixed position. Only the
/// local address is inspected: a *foreign* endpoint that happens to use the same port number says
/// nothing about which process holds it locally.
pub fn parse_netstat_pids(netstat_output: &str, port: u16) -> Vec<u32> {
    let port_suffix = format!(":{port}");
    let mut pids = Vec::new();

    for line in netstat_output.lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();

        // Proto, local address, foreign address, state, PID (state is missing for UDP, but then the
        // PID moves one field to the left, never into the first two).
        let Some(local_address) = fields.get(1) else {
            continue;
        };
        if fields.len() < 4 || !local_address.ends_with(&port_suffix) {
            continue;
        }

        let Ok(pid) = fields[fields.len() - 1].parse::<u32>() else {
            continue;
        };

        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }

    pids
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shape of the real output, including the header and the empty lines netstat starts with.
    const NETSTAT: &str = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n  TCP    0.0.0.0:27062          0.0.0.0:0              LISTENING       1234\r\n  TCP    127.0.0.1:27062        127.0.0.1:50123        ESTABLISHED     1234\r\n  TCP    127.0.0.1:50123        127.0.0.1:27062        ESTABLISHED     4321\r\n  UDP    0.0.0.0:27062          *:*                                    5678\r\n  TCP    [::]:27062             [::]:0                 LISTENING       9012\r\n  TCP    0.0.0.0:27063          0.0.0.0:0              LISTENING       9999\r\n";

    #[test]
    fn netstat_rows_name_only_the_local_port_owners() {
        // 4321 only appears as the remote end of an established connection and 9999 listens on a
        // neighbouring port, so neither of them owns 27062. 1234 is listed twice but returned once.
        assert_eq!(parse_netstat_pids(NETSTAT, 27062), vec![1234, 5678, 9012]);
    }

    #[test]
    fn netstat_without_the_port_names_nobody() {
        assert!(parse_netstat_pids(NETSTAT, 27061).is_empty());
        // Reading garbage must never panic or invent a PID.
        assert!(parse_netstat_pids("", 27062).is_empty());
        assert!(parse_netstat_pids("Active Connections\r\n", 27062).is_empty());
    }

    #[test]
    fn the_real_netstat_names_this_process_as_the_port_owner() {
        // End-to-end check against the actual output format of this machine: it is what makes the
        // port wait work, and the fixture above can drift from the real thing.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();

        assert!(list_port_owner_pids(port).contains(&std::process::id()));
    }
}
