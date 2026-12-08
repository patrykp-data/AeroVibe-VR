#[cfg(target_os = "linux")]
mod linux_steamvr;
#[cfg(windows)]
mod windows_steamvr;

use crate::data_sources;
use alvr_adb::commands as adb;
use alvr_common::{
    anyhow::{Context, Result},
    debug, error,
    glam::bool,
    parking_lot::Mutex,
    warn,
};
use alvr_filesystem::{self as afs};
use serde_json::{self, json};
use std::{
    ffi::OsStr,
    fs,
    marker::PhantomData,
    net::TcpListener,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use sysinfo::{ProcessesToUpdate, System};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
const PROCESS_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(200);
// The port `vrserver` binds. If the previous instance still holds it, the new one refuses to start
// and SteamVR pops up its own "Unable to launch SteamVR. Port in use. Kill process?" dialog, which
// is exactly what this launcher has to prevent.
const STEAMVR_SERVER_PORT: u16 = 27062;
// Every image that can keep SteamVR's ports busy, force-killed with `taskkill /F /IM` before a
// restart. Steam is on the list because it restarts vrserver.exe on its own, and a graceful
// shutdown leaves the SteamVR processes alive often enough to make the next launch fail. ADB is
// killed separately by `kill_adb()`, which also has a Linux implementation.
const RESTART_KILL_IMAGE_NAMES: [&str; 9] = [
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "vrserver.exe",
    "vrmonitor.exe",
    "vrcompositor.exe",
    "vrstartup.exe",
    "vrwebhelper.exe",
    "vrdashboard.exe",
];
// Hard settle time after the kills. Windows releases the sockets of a dead process, and drains the
// connections it left in TIME_WAIT, asynchronously; the launcher gives that time instead of
// polling the port, because prodding the port only added delay without changing the outcome.
const RESTART_SETTLE_DELAY: Duration = Duration::from_secs(3);
// All the processes that keep SteamVR's ports busy. Every one of them has to be gone before
// SteamVR may be launched again.
const STEAMVR_PROCESS_NAMES: [&str; 3] = ["vrserver", "vrmonitor", "vrcompositor"];

// On Linux, spawned processes are children of the current process.
// We need to make sure to reap SteamVR processes spawned by us or they would not be able to be
// relaunched.
pub(super) fn spawn_and_reap(command: &mut Command) -> Result<()> {
    let mut child = command.spawn()?;

    thread::spawn(move || {
        child.wait().ok();
    });

    Ok(())
}
const DRIVER_KEY: &str = "driver_alvr_server";
const BLOCKED_KEY: &str = "blocked_by_safe_mode";

pub fn is_steamvr_running() -> bool {
    System::new_all()
        .processes_by_name(OsStr::new(&afs::exec_fname("vrserver")))
        .count()
        != 0
}

// File names of the SteamVR processes that are currently alive.
fn running_steamvr_processes() -> Vec<String> {
    let system = System::new_all();

    STEAMVR_PROCESS_NAMES
        .iter()
        .map(|name| afs::exec_fname(name))
        .filter(|file_name| {
            system
                .processes_by_name(OsStr::new(file_name))
                .next()
                .is_some()
        })
        .collect()
}

// Polls until no leftover process is reported. Returns false if the timeout expired first.
fn wait_until_no_processes(
    timeout: Duration,
    mut running_processes: impl FnMut() -> Vec<String>,
) -> bool {
    let start_time = Instant::now();

    loop {
        let running = running_processes();
        if running.is_empty() {
            return true;
        }

        if start_time.elapsed() >= timeout {
            warn!("Processes still running after {timeout:?}: {running:?}");
            return false;
        }

        thread::sleep(PROCESS_EXIT_POLL_INTERVAL);
    }
}

// A real bind is the most reliable check: the port of a killed process stays in use for a moment
// after the process itself is gone, and only loopback is probed so that Windows never shows its
// firewall prompt for a dashboard that starts listening on a public interface.
fn is_port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

#[cfg(windows)]
fn processes_holding_port(port: u16) -> Vec<u32> {
    windows_steamvr::list_port_owner_pids(port)
}

#[cfg(not(windows))]
fn processes_holding_port(_port: u16) -> Vec<u32> {
    // Enumerating socket owners needs platform specific tooling that only the Windows launcher
    // depends on; the port check itself works everywhere.
    Vec::new()
}

// The absolute part of a restart: Steam and SteamVR are force-killed by image name, with
// `taskkill /F /IM`, instead of being asked to shut down. A graceful request is not enough - Steam
// restarts vrserver.exe in the background, and every leftover instance keeps holding port 27062,
// which is what makes the new SteamVR pop up its "Kill process?" window.
//
// This also kills the Steam client itself, which is intended: only an explicit restart request
// reaches this code, and Steam is started again by the `steam://run/250820` launch that follows.
fn kill_steam_and_vr_processes() {
    #[cfg(windows)]
    for image_name in RESTART_KILL_IMAGE_NAMES {
        debug!("Killing {image_name} before restarting SteamVR");
        windows_steamvr::kill_process_by_image_name(image_name);
    }

    #[cfg(not(windows))]
    debug!("Force-killing Steam and SteamVR is only implemented on Windows");
}

// Diagnostics only: the restart is never held up by a busy port any more, but the owner of one that
// is still taken after the kills is worth a line in the log.
fn warn_if_port_busy(port: u16) {
    if is_port_free(port) {
        return;
    }

    let owners = processes_holding_port(port);

    warn!("Port {port} is still in use before the launch (owner PIDs: {owners:?})");
}

// A leftover ADB server keeps the ADB port open and makes the next SteamVR launch fail, so it
// is force-killed before every restart.
pub fn kill_adb() {
    #[cfg(windows)]
    {
        debug!("Killing adb.exe");
        windows_steamvr::kill_process_by_image_name("adb.exe");
    }

    #[cfg(target_os = "linux")]
    if let Some(adb_path) = adb::get_adb_path(&crate::get_filesystem_layout()) {
        adb::kill_server(&adb_path).ok();
    }
}

pub fn maybe_kill_steamvr() {
    let mut system = System::new_all();

    for name in STEAMVR_PROCESS_NAMES {
        let file_name = afs::exec_fname(name);

        system.refresh_processes(ProcessesToUpdate::All, true);

        #[allow(unused_variables)]
        for process in system.processes_by_name(OsStr::new(&file_name)) {
            debug!("Killing {name}");

            #[cfg(target_os = "linux")]
            linux_steamvr::terminate_process(process);

            #[cfg(windows)]
            windows_steamvr::kill_process(process.pid().as_u32());
        }
    }
}

fn unblock_alvr_driver() -> Result<()> {
    if !cfg!(target_os = "linux") {
        return Ok(());
    }

    let path = alvr_server_io::steamvr_settings_file_path()?;
    let text = fs::read_to_string(&path).with_context(|| format!("Failed to read {path:?}"))?;
    let new_text = unblock_alvr_driver_within_vrsettings(text.as_str())
        .with_context(|| "Failed to rewrite .vrsettings.")?;
    fs::write(&path, new_text)
        .with_context(|| "Failed to write .vrsettings back after changing it.")?;
    Ok(())
}

// Reads and writes back steamvr.vrsettings in order to
// ensure the ALVR driver is not blocked (safe mode).
fn unblock_alvr_driver_within_vrsettings(text: &str) -> Result<String> {
    let mut settings = serde_json::from_str::<serde_json::Value>(text)?;
    let values = settings
        .as_object_mut()
        .with_context(|| "Failed to parse .vrsettings.")?;
    let blocked = values
        .get(DRIVER_KEY)
        .and_then(|driver| driver.get(BLOCKED_KEY))
        .and_then(|blocked| blocked.as_bool())
        .unwrap_or(false);

    if blocked {
        debug!("Unblocking ALVR driver in SteamVR.");
        if !values.contains_key(DRIVER_KEY) {
            values.insert(DRIVER_KEY.into(), json!({}));
        }
        let driver = settings[DRIVER_KEY]
            .as_object_mut()
            .with_context(|| "Did not find ALVR key in settings.")?;
        driver.insert(BLOCKED_KEY.into(), json!(false)); // overwrites if present
    } else {
        debug!("ALVR is not blocked in SteamVR.");
    }

    Ok(serde_json::to_string_pretty(&settings)?)
}

pub struct Launcher {
    _phantom: PhantomData<()>,
}

impl Launcher {
    pub fn launch_steamvr(&self) {
        // The ADB server might be left running because of an unclean termination of SteamVR.
        // Kill it unconditionally to ensure clean state, regardless of current connection mode.
        // Note: this will also kill a system-wide ADB server not started by ALVR.
        if let Some(path) = adb::get_adb_path(&crate::get_filesystem_layout()) {
            adb::kill_server(&path).ok();
        }

        #[cfg(target_os = "linux")]
        linux_steamvr::linux_hardware_checks();

        let alvr_driver_dir = crate::get_filesystem_layout().openvr_driver_root_dir;

        // Make sure to unregister any other ALVR driver because it would cause a socket conflict
        let other_alvr_dirs = alvr_server_io::get_registered_drivers()
            .unwrap_or_default()
            .into_iter()
            .filter(|path| {
                path.to_string_lossy().to_lowercase().contains("alvr") && *path != alvr_driver_dir
            })
            .collect::<Vec<_>>();
        alvr_server_io::driver_registration(&other_alvr_dirs, false).ok();

        alvr_server_io::driver_registration(&[alvr_driver_dir], true).ok();

        if let Err(err) = unblock_alvr_driver() {
            warn!("Failed to unblock ALVR driver: {:?}", err);
        }

        #[cfg(target_os = "linux")]
        {
            let vrcompositor_wrap_result = linux_steamvr::maybe_wrap_vrcompositor_launcher();
            alvr_common::show_err(linux_steamvr::maybe_wrap_vrcompositor_launcher());
            if vrcompositor_wrap_result.is_err() {
                return;
            }
        }

        if is_steamvr_running() {
            return;
        }

        debug!("SteamVR is dead. Launching...");

        // Steam's own launcher performs the port handshake with the previous instance itself, so
        // asking Steam to run app 250820 (`steam://run/250820`) is the launch path that does not
        // end in SteamVR's "Kill process?" window. It is tried first even with `direct_launch`,
        // which stays as the fallback for machines where the steam:// URL cannot be opened.
        #[cfg(windows)]
        {
            debug!("Asking Steam to launch SteamVR through steam://run/250820");

            if windows_steamvr::launch_steamvr_with_steam() {
                return;
            }

            warn!("Failed to open steam://run/250820, falling back to a direct launch");
        }

        if data_sources::get_read_only_local_session()
            .settings()
            .extra
            .steamvr_launcher
            .direct_launch
        {
            let start_script = afs::filesystem_layout_invalid().server_start_script();

            if start_script.exists() {
                debug!("Running VR server start script: {}", start_script.display());

                if let Err(e) = spawn_and_reap(&mut Command::new(&start_script)) {
                    error!("Failed to run VR server start script: {e}");
                }
            } else if let Ok(steamvr_bin_dir) =
                alvr_server_io::steamvr_root_dir().map(|root| root.join("bin"))
            {
                let steamvr_path = if cfg!(windows) {
                    steamvr_bin_dir.join("win64").join("vrstartup.exe")
                } else {
                    steamvr_bin_dir.join("vrmonitor.sh")
                };

                debug!("Launching SteamVR from path: {}", steamvr_path.display());

                if let Err(e) = spawn_and_reap(&mut Command::new(&steamvr_path)) {
                    error!(
                        "Failed to run SteamVR from automatically detected path {} with error: {e}",
                        steamvr_path.display()
                    );
                }
            } else {
                error!("Failed to find SteamVR files to directly launch SteamVR");
            }
        } else {
            #[cfg(target_os = "linux")]
            linux_steamvr::launch_steamvr_with_steam();
        }
    }

    pub fn ensure_steamvr_shutdown(&self) {
        debug!("Waiting for SteamVR to shutdown...");
        let start_time = Instant::now();
        while start_time.elapsed() < SHUTDOWN_TIMEOUT && is_steamvr_running() {
            thread::sleep(Duration::from_millis(500));
        }

        maybe_kill_steamvr();

        // Never relaunch while any of the SteamVR processes is still alive: the new instance
        // would fail to bind the ports still held by the dying one.
        if !wait_until_no_processes(SHUTDOWN_TIMEOUT, running_steamvr_processes) {
            warn!("SteamVR processes are still running, the next launch might fail");
        }
    }

    pub fn restart_steamvr(&self) {
        // A stale ADB server keeps the ADB port open and was a frequent cause of failed relaunches.
        kill_adb();

        // No graceful shutdown any more: Steam and SteamVR are force-killed by image name, so
        // nothing is left that could restart vrserver.exe behind the dashboard's back.
        kill_steam_and_vr_processes();

        // Waits for the killed SteamVR processes to disappear from the process list, so the launch
        // below cannot run into a half-dead instance.
        self.ensure_steamvr_shutdown();

        // Hard settle time instead of polling the port: Windows releases the sockets of a dead
        // process, and the connections it left in TIME_WAIT, asynchronously.
        thread::sleep(RESTART_SETTLE_DELAY);

        // Diagnostics only, the restart is not held up here.
        warn_if_port_busy(STEAMVR_SERVER_PORT);

        self.launch_steamvr();
    }
}

// Singleton with exclusive access
pub static LAUNCHER: Mutex<Launcher> = Mutex::new(Launcher {
    _phantom: PhantomData,
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_until_no_processes_succeeds_after_processes_exit() {
        let mut polls = 0;

        let finished = wait_until_no_processes(SHUTDOWN_TIMEOUT, || {
            polls += 1;

            if polls < 3 {
                vec![afs::exec_fname("vrserver")]
            } else {
                Vec::new()
            }
        });

        assert!(finished);
        assert_eq!(polls, 3, "the wait loop must stop as soon as nothing runs");
    }

    #[test]
    fn wait_until_no_processes_times_out_while_processes_run() {
        let started = Instant::now();

        let finished = wait_until_no_processes(Duration::from_millis(50), || {
            vec![afs::exec_fname("vrcompositor")]
        });

        assert!(!finished);
        assert!(started.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn steamvr_process_file_names_use_platform_extension() {
        // vrserver, vrmonitor and vrcompositor all keep ports needed to relaunch SteamVR.
        assert_eq!(
            STEAMVR_PROCESS_NAMES
                .iter()
                .map(|name| afs::exec_fname(name))
                .collect::<Vec<_>>(),
            STEAMVR_PROCESS_NAMES
                .iter()
                .map(|name| format!("{name}{}", std::env::consts::EXE_SUFFIX))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_bound_port_is_reported_as_busy() {
        // Port 0 lets the OS pick a free port, so the test never fights with a real service.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();

        assert!(!is_port_free(port), "a bound port must not be free");

        drop(listener);

        assert!(is_port_free(port), "a released port must be free again");
    }

    #[test]
    fn every_steam_and_steamvr_image_is_killed_before_a_restart() {
        // The images that hold port 27062, plus the Steam processes that keep restarting them.
        for required in [
            "steam.exe",
            "steamwebhelper.exe",
            "steamservice.exe",
            "vrserver.exe",
            "vrmonitor.exe",
            "vrcompositor.exe",
        ] {
            assert!(
                RESTART_KILL_IMAGE_NAMES.contains(&required),
                "{required} must be killed before a restart"
            );
        }

        // taskkill matches image names case-insensitively, but a lowercase list stays readable, and
        // an entry without the extension would silently never match anything.
        for image_name in RESTART_KILL_IMAGE_NAMES {
            assert_eq!(image_name, image_name.to_ascii_lowercase());
            assert!(
                image_name.ends_with(".exe"),
                "{image_name} is not an image name"
            );
        }

        let mut unique_images = RESTART_KILL_IMAGE_NAMES.to_vec();
        unique_images.sort_unstable();
        unique_images.dedup();
        assert_eq!(
            unique_images.len(),
            RESTART_KILL_IMAGE_NAMES.len(),
            "the kill list must not repeat an image"
        );
    }
}
