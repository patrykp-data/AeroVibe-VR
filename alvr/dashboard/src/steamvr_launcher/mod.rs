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
#[cfg(windows)]
use std::net::TcpListener;
#[cfg(windows)]
use std::ops::RangeInclusive;
use std::{
    ffi::OsStr,
    fs,
    marker::PhantomData,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use sysinfo::{ProcessesToUpdate, System};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);
const PROCESS_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(200);
// `vrstartup.exe` only spawns SteamVR, so a successful spawn says nothing about SteamVR being up.
// A launch is given this long to bring `vrserver.exe` up before the argument-free fallback is used.
#[cfg(windows)]
const STEAMVR_START_TIMEOUT: Duration = Duration::from_secs(15);
// SteamVR's default port (27062) is not used any more. On Windows it can stay taken by a socket
// that outlived its process - a zombie socket that neither a kill nor a wait frees - and that is
// what makes SteamVR pop up its "Unable to launch SteamVR. Port in use. Kill process?" dialog.
// Instead every launch gets a free port from the dynamic range below, handed to SteamVR's startup
// executable, so a blocked port is skipped instead of being fought over.
#[cfg(windows)]
const STEAMVR_PORT_RANGE: RangeInclusive<u16> = 30000..=40000;
// Last resort, only reached when the whole range above is unavailable (e.g. reserved for something
// else with `netsh int ipv4 add excludedportrange`): SteamVR's own default port.
#[cfg(windows)]
const STEAMVR_FALLBACK_PORT: u16 = 27062;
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

// Polls until SteamVR reports that it is up. Returns false if the timeout expired first.
//
// Needed because `vrstartup.exe` starts SteamVR asynchronously: a spawned process proves nothing
// about whether SteamVR really came up, and a silently ignored command line argument would look
// exactly like a successful launch.
#[cfg(windows)]
fn wait_until_started(timeout: Duration, mut is_started: impl FnMut() -> bool) -> bool {
    let start_time = Instant::now();

    loop {
        if is_started() {
            return true;
        }

        if start_time.elapsed() >= timeout {
            return false;
        }

        thread::sleep(PROCESS_EXIT_POLL_INTERVAL);
    }
}

// A real bind is the only reliable check: it fails exactly when another socket already holds the
// port, which is what SteamVR would run into. Only loopback is probed, so that Windows never shows
// its firewall prompt for a dashboard that binds a public interface.
#[cfg(windows)]
fn is_port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

// The first port of `range` that can be opened right now. Kept apart from `find_free_port` so the
// search order and the "range exhausted" path can be tested without touching real ports.
#[cfg(windows)]
fn first_free_port(range: RangeInclusive<u16>, is_free: impl Fn(u16) -> bool) -> Option<u16> {
    range.into_iter().find(|port| is_free(*port))
}

// A port for the coming SteamVR launch, taken from STEAMVR_PORT_RANGE instead of SteamVR's default
// 27062: a port that a previous session left blocked is skipped instead of being fought over.
//
// The probe socket is closed again before returning - `vrstartup.exe` has to bind the port itself,
// so holding on to it would defeat the whole point.
#[cfg(windows)]
pub fn find_free_port() -> u16 {
    if let Some(port) = first_free_port(STEAMVR_PORT_RANGE, is_port_free) {
        return port;
    }

    warn!(
        "No free port in {:?}, asking the OS for one",
        STEAMVR_PORT_RANGE
    );

    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .unwrap_or(STEAMVR_FALLBACK_PORT)
}

// The absolute part of a restart: Steam and SteamVR are force-killed by image name, with
// `taskkill /F /IM`, instead of being asked to shut down. A graceful request is not enough - Steam
// restarts vrserver.exe in the background, and every leftover instance keeps SteamVR's ports busy,
// which is what makes the new SteamVR pop up its "Kill process?" window.
//
// This also kills the Steam client itself, which is intended: only an explicit restart request
// reaches this code, and SteamVR's own startup executable is what starts Steam and SteamVR again.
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

        // Port 27062 is bypassed instead of being fought over: SteamVR's own startup executable gets
        // a free port of our choosing, so a socket that a previous session left blocked cannot stop
        // the launch - and SteamVR never gets to ask "Port in use. Kill process?".
        #[cfg(windows)]
        {
            let port = find_free_port();
            debug!("Launching SteamVR on port {port}");

            // Whether SteamVR really honours `-port` is not documented anywhere, so the launch is
            // verified instead of assumed: a second, argument-free launch is only used when
            // `vrserver.exe` demonstrably did not come up (e.g. `vrstartup.exe` rejected the
            // argument). SteamVR starting on 27062 is still better than no SteamVR at all.
            if windows_steamvr::launch_vrstartup(port) {
                if wait_until_started(STEAMVR_START_TIMEOUT, is_steamvr_running) {
                    return;
                }

                // A last look before launching again: a second instance while the first one is
                // still booting is exactly the race that has to be avoided.
                if is_steamvr_running() {
                    return;
                }

                warn!(
                    "SteamVR did not come up within {STEAMVR_START_TIMEOUT:?} after \
                     `vrstartup.exe -port {port}`, falling back to steam://run/250820"
                );
            } else {
                warn!(
                    "Failed to launch vrstartup.exe on port {port}, falling back to \
                     steam://run/250820"
                );
            }

            // `steam://run/250820` cannot carry the port - Steam always starts SteamVR on the
            // default one - so it stays the fallback, not the main path.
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

        // The service has to go first: it is what restarts vrserver.exe a moment after it was
        // killed, and it is the only way to get rid of the SYSTEM-owned steamservice.exe.
        stop_steam_service();

        // No graceful shutdown any more: Steam and SteamVR are force-killed by image name, so
        // nothing is left that could restart vrserver.exe behind the dashboard's back.
        kill_steam_and_vr_processes();

        // Waits for the killed SteamVR processes to disappear from the process list, so the launch
        // below cannot run into a half-dead instance.
        self.ensure_steamvr_shutdown();

        // No port handling here: `launch_steamvr` picks a free port for the launch and hands it to
        // `vrstartup.exe`, so the one thing the kills above cannot fix - a blocked 27062 - is
        // skipped instead of waited out.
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

    #[cfg(windows)]
    #[test]
    fn wait_until_started_succeeds_once_steamvr_is_up() {
        // A spawned `vrstartup.exe` proves nothing, so a launch only counts once vrserver.exe is
        // there - and the wait has to stop at the first poll that sees it.
        let mut polls = 0;

        let started = wait_until_started(Duration::from_secs(2), || {
            polls += 1;
            polls >= 3
        });

        assert!(started);
        assert_eq!(polls, 3, "the wait must stop as soon as SteamVR is up");
    }

    #[cfg(windows)]
    #[test]
    fn wait_until_started_times_out_when_steamvr_never_comes_up() {
        // This is the case that has to reach the `steam://` fallback instead of pretending success.
        let start_time = Instant::now();

        let started = wait_until_started(Duration::from_millis(50), || false);

        assert!(!started);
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

    #[cfg(windows)]
    #[test]
    fn a_bound_port_is_reported_as_busy() {
        // Port 0 lets the OS pick a free port, so the test never fights with a real service.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();

        assert!(!is_port_free(port), "a bound port must not be free");

        drop(listener);

        assert!(is_port_free(port), "a released port must be free again");
    }

    #[cfg(windows)]
    #[test]
    fn the_search_takes_the_first_free_port_of_the_range() {
        // Skipping the taken ports is the whole point: the first usable port has to win, so the port
        // SteamVR starts on is predictable instead of random.
        assert_eq!(
            first_free_port(STEAMVR_PORT_RANGE, |port| port >= 30003),
            Some(30003)
        );
    }

    #[cfg(windows)]
    #[test]
    fn an_exhausted_range_yields_no_port_instead_of_the_blocked_one() {
        // Falling back to the first port of the range - or to 27062 - would hand SteamVR exactly the
        // blocked socket this is avoiding, so an exhausted range has to be reported as such.
        assert_eq!(first_free_port(STEAMVR_PORT_RANGE, |_| false), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_port_picked_for_steamvr_is_free_and_inside_the_range() {
        let port = find_free_port();

        assert!(
            STEAMVR_PORT_RANGE.contains(&port),
            "{port} is outside {:?}",
            STEAMVR_PORT_RANGE
        );
        // The probe socket has to be closed again: vrstartup.exe must be able to bind the port it is
        // given, so the dashboard cannot keep holding it.
        assert!(
            is_port_free(port),
            "the dashboard still holds the port it picked"
        );
    }

    #[test]
    fn every_steam_and_steamvr_image_is_killed_before_a_restart() {
        // The images that can hold SteamVR's ports, plus the Steam processes that keep restarting
        // them.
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
