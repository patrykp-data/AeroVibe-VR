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
// The port `vrserver.exe` binds. SteamVR cannot be moved to another one: a `-port` argument is
// ignored (verified), so SteamVR always binds this port. If a previous session still holds it,
// SteamVR refuses to start and pops up its "Port in use. Kill process?" dialog instead - which is
// exactly what this launcher has to prevent.
const STEAMVR_SERVER_PORT: u16 = 27062;
// A graceful Steam shutdown closes its sockets in order, which frees the port at once. Only a
// socket left behind by a *killed* process lingers, until Windows releases it - so the port is
// re-probed every PORT_POLL_INTERVAL and this timeout is just the upper bound of that wait.
const PORT_RELEASE_TIMEOUT: Duration = Duration::from_secs(60);
const PORT_POLL_INTERVAL: Duration = Duration::from_secs(1);
// Every image that can keep SteamVR's ports busy, force-killed with `taskkill /F /IM` as the
// *escalation* of a restart, i.e. only when the graceful shutdown requested by `restart_steamvr`
// did not finish in time. ADB is killed separately by `kill_adb()`, which also has a Linux
// implementation.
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
// All the processes that keep SteamVR's ports busy. Every one of them has to be gone before
// SteamVR may be launched again.
const STEAMVR_PROCESS_NAMES: [&str; 3] = ["vrserver", "vrmonitor", "vrcompositor"];
// The processes a graceful shutdown has to close, waited for before anything is force-killed. The
// whole SteamVR set is in here, not just `vrserver.exe`: a surviving `vrmonitor.exe` blocks the
// next launch just as well as a surviving `vrserver.exe`. Base names, mapped to file names with
// `afs::exec_fname`.
const GRACEFUL_SHUTDOWN_IMAGE_NAMES: [&str; 5] = [
    "steam",
    "vrserver",
    "vrmonitor",
    "vrcompositor",
    "vrstartup",
];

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

// File names of the given processes that are currently alive. Base names go in, file names with the
// platform extension come out.
fn running_processes(base_names: &[&str]) -> Vec<String> {
    let system = System::new_all();

    base_names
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

// File names of the SteamVR processes that are currently alive.
fn running_steamvr_processes() -> Vec<String> {
    running_processes(&STEAMVR_PROCESS_NAMES)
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

// A real bind is the only reliable check: it fails exactly when another socket still holds the
// port, which is what SteamVR would run into. Only loopback is probed, so that Windows never shows
// its firewall prompt for a dashboard that starts listening on a public interface.
fn is_port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

// Re-probes the port until the check reports it free. Returns false if the timeout expired first.
//
// The check is injected so the polling can be tested without a real port: no socket is released
// synchronously, so waiting is the only way to observe the moment it is gone.
fn wait_until_port_free(
    timeout: Duration,
    poll_interval: Duration,
    mut is_free: impl FnMut(u16) -> bool,
) -> bool {
    let start_time = Instant::now();

    loop {
        if is_free(STEAMVR_SERVER_PORT) {
            return true;
        }

        if start_time.elapsed() >= timeout {
            return false;
        }

        thread::sleep(poll_interval);
    }
}

// Waits until port 27062 can physically be bound again, i.e. until the socket a previous session may
// have left behind is gone. Returns whether it was released in time; the launch goes ahead either
// way, because a leftover socket must not leave the user without SteamVR - SteamVR's own "Kill
// process?" dialog is the worst case here, not a reason to abort.
fn ensure_port_released() -> bool {
    debug!("Waiting for port {STEAMVR_SERVER_PORT} to be released");

    let released = wait_until_port_free(PORT_RELEASE_TIMEOUT, PORT_POLL_INTERVAL, is_port_free);

    if released {
        debug!("Port {STEAMVR_SERVER_PORT} is free");
    } else {
        warn!(
            "Port {STEAMVR_SERVER_PORT} is still in use after {PORT_RELEASE_TIMEOUT:?}, launching \
             SteamVR anyway"
        );
    }

    released
}

// The absolute part of a restart, reached only when the graceful shutdown did not finish in time:
// Steam and SteamVR are force-killed by image name, with `taskkill /F /IM`. A kill frees no socket,
// which is why the port is waited out separately in `ensure_port_released`.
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

// The Steam service is what brings `vrserver.exe` back a moment after it was killed, and it owns
// `steamservice.exe`, which runs as SYSTEM. Stopping it is only possible for an elevated process,
// which is exactly why the dashboard runs elevated.
fn stop_steam_service() {
    #[cfg(windows)]
    {
        debug!("Stopping the Steam service (sc stop steamservice)");
        windows_steamvr::stop_steam_service();
    }

    #[cfg(not(windows))]
    debug!("Stopping the Steam service is only implemented on Windows");
}

// Asks Steam to close itself and its SteamVR processes the polite way, with `steam.exe -shutdown`.
// A graceful shutdown closes the sockets in their proper order, so port 27062 is free again at once
// instead of being left to the kernel - which is the whole point of asking before killing.
fn request_steam_shutdown() {
    #[cfg(windows)]
    {
        // Only when Steam is actually running: `steam.exe` with `-shutdown` and no running client is
        // not a guaranteed no-op, and starting Steam just to close it would be absurd.
        if running_processes(&["steam"]).is_empty() {
            debug!("Steam is not running, nothing to shut down");
            return;
        }

        debug!("Asking Steam to shut down (steam.exe -shutdown)");

        if !windows_steamvr::shutdown_steam() {
            warn!("Failed to ask Steam to shut down, the restart will have to force it");
        }
    }

    #[cfg(not(windows))]
    debug!("Asking Steam to shut down is only implemented on Windows");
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
            {
                let pid = process.pid().as_u32();

                // `Stop-Process` first, `taskkill` second: each of them reaches leftovers the other
                // one refuses ("access denied" from one, gone after the other), so a PID is only
                // given up on once both were tried.
                if !windows_steamvr::stop_process(pid) {
                    windows_steamvr::kill_process(pid);
                }
            }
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

        // `steam://run/250820` is the launch method: a port cannot be passed to SteamVR at all (a
        // `vrstartup.exe -port` argument was proven to be ignored - SteamVR binds 27062 regardless),
        // so the port is waited out by `restart_steamvr` instead of being bypassed here.
        #[cfg(windows)]
        {
            if windows_steamvr::launch_steamvr_with_steam() {
                return;
            }

            warn!("Failed to open steam://run/250820, trying the configured launch method");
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

        // Polite first: a graceful shutdown closes Steam's sockets in order, which frees port 27062
        // immediately. Only the forced path below can leave a socket the kernel has to time out.
        request_steam_shutdown();

        // Waits for Steam and SteamVR to actually disappear, so the launch cannot run into a
        // half-dead instance that still holds the port. Only Windows has a graceful shutdown, so
        // elsewhere this is skipped and the forced path runs straight away, as it always did.
        let shut_down_gracefully = cfg!(windows)
            && wait_until_no_processes(SHUTDOWN_TIMEOUT, || {
                running_processes(&GRACEFUL_SHUTDOWN_IMAGE_NAMES)
            });

        if shut_down_gracefully {
            debug!("Steam and SteamVR shut down gracefully");
        } else {
            // Escalation: the service restarts vrserver.exe on its own, so it has to go before the
            // force-kill, and the SYSTEM-owned steamservice.exe needs the elevated dashboard for it.
            debug!("Escalating to a forced shutdown");
            stop_steam_service();
            kill_steam_and_vr_processes();
            self.ensure_steamvr_shutdown();
        }

        // Whatever happened above, the port is only really available once it can be bound again.
        ensure_port_released();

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
    fn wait_until_port_free_succeeds_once_the_port_is_released() {
        // A socket is never freed synchronously, so the wait is the only way to see it go - and it
        // has to stop at the first poll that finds the port free.
        let mut polls = 0;

        let released = wait_until_port_free(
            Duration::from_secs(2),
            PROCESS_EXIT_POLL_INTERVAL,
            |_port| {
                polls += 1;
                polls >= 3
            },
        );

        assert!(released);
        assert_eq!(polls, 3, "the wait must stop as soon as the port is free");
    }

    #[test]
    fn wait_until_port_free_times_out_while_the_port_stays_busy() {
        // This is the case that ends in SteamVR's own "Kill process?" dialog: the wait cannot free a
        // socket, it can only give up and let the launch proceed.
        let start_time = Instant::now();

        let released = wait_until_port_free(
            Duration::from_millis(50),
            PROCESS_EXIT_POLL_INTERVAL,
            |_port| false,
        );

        assert!(!released);
        assert!(start_time.elapsed() >= Duration::from_millis(50));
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
    fn the_graceful_shutdown_waits_for_steam_and_vrserver() {
        // The wait has to cover the Steam client (it is what keeps restarting vrserver.exe) and
        // vrserver.exe itself, which owns the contested port. Base names, so the check works with
        // the platform extension of the running platform.
        assert!(GRACEFUL_SHUTDOWN_IMAGE_NAMES.contains(&"steam"));
        assert!(GRACEFUL_SHUTDOWN_IMAGE_NAMES.contains(&"vrserver"));
        assert_eq!(
            GRACEFUL_SHUTDOWN_IMAGE_NAMES
                .iter()
                .map(|name| afs::exec_fname(name))
                .collect::<Vec<_>>(),
            GRACEFUL_SHUTDOWN_IMAGE_NAMES
                .iter()
                .map(|name| format!("{name}{}", std::env::consts::EXE_SUFFIX))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_escalation_can_kill_every_steam_and_steamvr_image() {
        // The images that can hold SteamVR's ports, plus the Steam processes that keep restarting
        // them - what the forced path has to be able to reach.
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
