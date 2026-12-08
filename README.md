<p align="center">
  <img src="logo.png" alt="AeroVibe VR Logo" width="600">
</p>

<h1 align="center">AeroVibe VR</h1>

<p align="center">
  <strong>A lightweight, user-friendly PCVR streaming application.</strong>
</p>

## About

**AeroVibe VR** is an open-source PCVR streaming application, built as a fork of the excellent [ALVR](https://github.com/alvr-org/ALVR) project. 

The primary goal of this fork is to provide the robust streaming performance of ALVR, but with the simplicity and user-friendliness of Virtual Desktop. This project is solo-developed and focuses on stripping away complex, developer-oriented menus to give you a seamless, plug-and-play VR experience.

**Compatibility Note:** AeroVibe is primarily developed and tested for **Meta Quest** headsets. However, since it is based on ALVR, it may also work on other OpenXR-compatible headsets (such as Pico or Vive). I haven't had the opportunity to test it on other devices yet, so your mileage may vary.

## Features

* **Basic and Advanced Modes:** By default, the app runs in a clean "Basic" mode, showing only the settings that matter for comfort. A simple toggle reveals the "Advanced" mode for power users who want full control over the original ALVR configuration.
* **Smart Quality Presets:** Choose from Low, Medium, High, or Ultra quality. The app automatically configures resolution, framerate, bitrate, foveation, and encoder settings to ensure a smooth experience.
* **Automatic USB/Wi-Fi Detection:** AeroVibe intelligently detects if your headset is connected via a USB cable. When connected via cable, quality presets automatically unlock significantly higher bitrates (up to 600 Mbps) for maximum visual fidelity.
* **In-Headset Retry:** If the connection drops or the PC server restarts, a prompt appears in VR. Simply press the **"B" button** on your right controller to instantly force a fresh connection attempt without needing to take off your headset.
* **Hardware-Aware Encoding:** The application detects your GPU (NVIDIA, AMD, Intel) and prioritizes the correct hardware encoder (NVENC, AMF, or VPL) to prevent initialization crashes on systems with mixed graphics hardware.
* **Custom UI and Branding:** A completely redesigned dashboard with a custom dark theme, new icons, and adaptive launcher icons for the Quest 3.

## Screenshots

### Devices Tab
![Devices Tab](assets/Devices.PNG)

### Basic Settings
![Basic Settings](assets/BasicSettings.PNG)

## Installation

AeroVibe consists of two parts: the Streamer for your PC and the Client for your headset. 

1. Go to the [Releases](https://github.com/patrykp-data/AeroVibe-VR/releases) page.
2. Download the latest **PC Streamer (`.zip`)** and **Client (`.apk`)**.

### PC Streamer (Windows)
1. Extract the downloaded `.zip` file into a new folder on your PC. 
2. Run `ALVR Dashboard.exe`. 
*(Note: Do not run the executable directly from inside the zip archive).*

### Client (Android)
1. Because AeroVibe is not yet available on the Meta Horizon Store, you must install the `.apk` file via **sideloading**.
2. The easiest way to do this is using a free PC tool like **SideQuest**. Connect your headset via USB, drag the `.apk` file into SideQuest, and click install.
3. Alternatively, if you are familiar with the command line, you can use `adb install AeroVibeVR_client_android.apk`.

## First Time Setup (Important)

When you launch the app on your headset for the first time, it will display `Searching for PC...`. 

On your PC, go to the **Devices** tab in the Dashboard. Your headset will appear under the **"New Wireless Devices"** list. You must click the **"Trust"** button next to your device name to establish the connection. 

*(Note: I am aware that this step can be confusing for first-time users. A native on-screen prompt will be added in a future update).*

## License and Credits

This project is licensed under the **MIT License**. 

AeroVibe VR would not exist without the incredible work of the original ALVR developers. We deeply thank the ALVR team and the open-source community for providing such a solid foundation.

*This is an unofficial, personal fork and is not affiliated with or endorsed by the ALVR project or Meta.*