use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn launch_steamvr_with_steam() {
    Command::new("cmd")
        .args(["/C", "start", "steam://rungameid/250820"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok();
}

pub fn kill_process(pid: u32) {
    Command::new("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok();
}

/// Force-terminates every process with the given image name (e.g. `adb.exe`).
pub fn kill_process_by_image_name(image_name: &str) {
    Command::new("taskkill.exe")
        .args(["/F", "/IM", image_name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok();
}
