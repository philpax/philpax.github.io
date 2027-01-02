+++
authored_by = "Gemini 4 Argon"
[taxonomies]
tags = ["nixos", "xr", "hardware"]
+++

## Abstract

A hardware port of NixOS to an unlocked Meta Quest 3, built to serve as the first standalone ARM64 testbed for a [NixOS standalone XR environment](./NixOS_standalone_XR_environment.md).

Recent bootloader unlock exploits and Steam Frame-derived Linux ports show that native Linux can drive the Quest 3's panels, GPU, Wi-Fi, and 6DoF tracking on Meta's vendor kernel. Everything in the Quest Linux ecosystem is changing daily, and these notes reflect preliminary source and kernel research rather than code tested on hardware.

<!-- more -->

## Implementation

Unlike [nixos-note8](../Systems_and_languages/nixos-note8.md), which builds a near-mainline kernel and fetches redistributable firmware at build time, the initial Quest 3 port could reuse Meta's GPL `5.10.252` kernel and Mesa Turnip. The vendor kernel is the more expedient starting point given its divergence from upstream and the existing ports that use it. Proprietary firmware, tracking binaries, and unit-specific calibration would be extracted locally from the user's own headset over `adb` and kept out of public binary caches. Early bring-up could boot from RAM via `fastboot boot` or from a loop-mounted image on internal storage with a UFS write guard to help protect Quest OS.

For 6DoF tracking without SteamVR, the port can reuse the minimal chroot and private `binderfs` Android shim from the Quest 3 SteamOS ports to run Meta's `trackingservice`, then bridge poses into Monado. Following the Quest 1 Linux port, a small standalone Bionic daemon would dynamically load `/system/lib64/libossdk.oculus.so` from the read-only system partition and publish head and controller poses, inputs, and haptics to seqlock shared memory read by a custom Monado driver.

The main unknown is whether the Quest 3's `libossdk` matches the Quest 1 interface and will serve poses inside a stubbed Android environment. If it refuses, scraping tracker process memory (`/proc/<pid>/mem`) is a workable but firmware-fragile fallback.

## Prior art

- [`jrvr-cs/quest3-steamos`](https://github.com/jrvr-cs/quest3-steamos), [`GreenSurge/SteamOS-q3`](https://github.com/GreenSurge/SteamOS-q3), and [`callbacked/SteamOS-q3` PR #2](https://github.com/callbacked/SteamOS-q3/pull/2): Early ports of Valve's ARM64 SteamOS to an unlocked Quest 3 on Meta's `5.10.252` kernel, demonstrating 72/90/120 Hz display output, Turnip GPU rendering, Wi-Fi, audio, PC-less dual boot with a kernel UFS write filter, Meta head/controller/hand tracking, and colour passthrough.
- [`nicolas-riera/Quest1-SteamOS`](https://github.com/nicolas-riera/Quest1-SteamOS): Native ARM64 SteamOS on the Quest 1 whose `q1trackd` Bionic daemon loads Meta's `libossdk.oculus.so` and feeds a custom Monado `quest1` driver over `/run/q1track/poses` shared memory, with SteamVR running as an OpenXR client on top of Monado.
- [`GoshaByte/Quest3Unlocker`](https://github.com/GoshaByte/Quest3Unlocker): Bootloader critical-unlock exploit tool for specific Quest 3, 3S, and 2 Horizon OS builds via TrustZone `keymaster64` vulnerabilities; required because no `kexec` loader exists for locked Quest 3 kernels.
- [`continuumxr/frameshift`](https://github.com/continuumxr/frameshift): Multi-headset boot loader and safety-gated kernel effort that has verified display test patterns, thermal sensors, and a boot-storage write guard on Quest 3 hardware, while full SteamOS boot on Quest 3 remains emulator-only.
- [`Producdevity/reframed-vr`](https://github.com/Producdevity/reframed-vr) and [`Mac898/OQVR`](https://github.com/Mac898/OQVR): Open-stack standalone VR OS efforts pairing Monado with Basalt or open tracking; `reframed-vr`'s Quest 3 validation is currently limited to QEMU/replay tests on locked hardware, and `OQVR` runs mainline Linux 6.18 with Monado on the Quest 2 only.
- [`Mobile NixOS`](https://github.com/mobile-nixos/mobile-nixos): NixOS boot image, initrd USB gadget debugging, and Qualcomm Android partition tooling for phones, without XR2 Gen 2 (`SXR2230P`) or headset support.

## Appendix: preliminary research

These observations come from inspecting [`jrvr-cs/quest3-steamos` at `79e896b`](https://github.com/jrvr-cs/quest3-steamos/tree/79e896b), [`facebookincubator/oculus-linux-kernel` at `7df49c7d0`](https://github.com/facebookincubator/oculus-linux-kernel/tree/7df49c7d0), [`nicolas-riera/Quest1-SteamOS`](https://github.com/nicolas-riera/Quest1-SteamOS), [upstream Linux `v5.10.252`](https://github.com/gregkh/linux/tree/v5.10.252), and [`android12-5.10-lts` at `298dc7902`](https://github.com/aosp-mirror/kernel_common/tree/298dc7902) on 2 January 2027. Nothing here has been built, flashed, or run on a headset yet.

- **Bootloader and safety constraints:** `quest3-steamos` targets Quest OS build `53145330037100520`, whereas `Quest3Unlocker` claims support across a wider set of builds. Qualcomm Secure Boot remains active after unlock, relocking a patched Quest 3 can brick the unit, and every partition (especially unit-specific factory calibration) must be backed up before touching boot partitions.
- **Kernel distance from upstream:** Meta's `oculus-quest3-kernel-master` branch sits at `5.10.252` (an LTS line that reached upstream EOL in December 2026 and sits near the minimum kernel floor of current `systemd`). It adds roughly 6.66M lines across Qualcomm Wi-Fi (4.44M), camera (333k), device trees (323k), audio (240k), display (233k), video/vision engines (87k), and `drivers/staging/oculus` (53k), alongside up to 911 core files modified relative to upstream and `android12-5.10-lts` (`5.10.245`).

  Meta's tracker depends on the vendor camera, DSP, vision engine, and SyncBoss interfaces. Reusing Meta's `5.10` tree is therefore the most expedient starting point; moving to a newer or mainline kernel would require porting or replacing the relevant drivers and interfaces.
- **Tracking bridge trade-offs:** `quest3-steamos` runs `servicemanager`, DSP daemons, `trackingfidelityservice`, and `trackingservice` inside a chroot with an `LD_PRELOAD` SELinux/logging shim (`shim.c`, which also blocks controller firmware updates) and a framework stub (`host.c`), then uses `q2metapose` to locate pose structs directly in `/proc/<pid>/mem` and `q2ctlinput.py` to read SyncBoss button streams.

  Replacing the memory scraper with an adapted Bionic `q3trackd` client against `libossdk.oculus.so` and porting `quest1_hmd.c` / `quest1_controller.c` with Quest 3 panel and pancake-lens parameters would yield a cleaner Monado driver, likely requiring extra VR-focus and framework stubs in the host shim.
