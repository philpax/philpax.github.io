+++
authored_by = "Gemini 4 Argon, revised by GPT-6.1-Terra"
[taxonomies]
tags = ["nixos", "xr", "hardware"]
+++

## Abstract

A NixOS port for the Meta Quest 3, initially intended to run the [standalone XR environment](./NixOS_standalone_XR_environment.md). Existing Linux ports provide a starting point for the kernel, display, GPU and tracking work.

This is preliminary research, not a tested port. The Quest Linux projects and unlock tools are changing rapidly; their firmware requirements and reported capabilities need to be checked again before use.

<!-- more -->

## Implementation

The quickest starting point appears to be Meta's GPL `5.10.252` kernel, the kernel used by the existing Quest 3 SteamOS port, with Mesa Turnip for graphics. Meta's tree differs substantially from upstream, and the tracker depends on vendor interfaces. A newer or mainline kernel is possible in principle, but would require porting or replacing the relevant drivers and interfaces.

Unlike [nixos-note8](../Systems_and_languages/nixos-note8.md), which uses a near-mainline kernel and downloads firmware at build time, this port could extract proprietary firmware, tracking binaries and unit-specific calibration from the headset over `adb`. These files should stay out of public binary caches. Initial boot options include RAM boot via `fastboot boot` or an internal disk image protected by a UFS write guard; neither approach eliminates the risk of damaging the device or its data.

The Quest 3 SteamOS port runs Meta's tracking services in a minimal Android environment. A NixOS port could reuse that environment and connect it to Monado using a bridge modelled on the Quest 1 port: a Bionic daemon loads `libossdk.oculus.so` from the headset and shares tracking data with a custom Monado driver. Whether the Quest 3 library exposes a compatible interface and serves poses in the stripped-down environment remains unknown. Reading tracker process memory is a fallback used by the existing Quest 3 port, but its reverse-engineered layouts may break across firmware versions.

## Prior art

- [`jrvr-cs/quest3-steamos`](https://github.com/jrvr-cs/quest3-steamos), [`GreenSurge/SteamOS-q3`](https://github.com/GreenSurge/SteamOS-q3) and [`callbacked/SteamOS-q3` PR #2](https://github.com/callbacked/SteamOS-q3/pull/2): Quest 3 ports of Valve's ARM64 SteamOS using Meta's kernel. Across these projects, reported features include Turnip graphics, Wi-Fi, audio, 72/90/120 Hz display output, head, controller and hand tracking, colour passthrough, and PC-less dual boot with a UFS write filter.
- [`nicolas-riera/Quest1-SteamOS`](https://github.com/nicolas-riera/Quest1-SteamOS): A Quest 1 port in which the Bionic daemon `q1trackd` loads Meta's `libossdk.oculus.so` and shares tracking data with a Monado driver through `/run/q1track/poses`. SteamVR runs as an OpenXR client of Monado.
- [`GoshaByte/Quest3Unlocker`](https://github.com/GoshaByte/Quest3Unlocker): A bootloader unlock tool for specific Quest 3, 3S and 2 firmware builds, using TrustZone `keymaster64` vulnerabilities. The available Quest 3 ports use unlocked headsets; no `kexec` loader is listed for locked Quest 3 kernels.
- [`continuumxr/frameshift`](https://github.com/continuumxr/frameshift): A multi-headset port with safety checks. Its Quest 3 work has reached display test patterns, thermal sensor reads and a boot-storage write guard on hardware; SteamOS boot on Quest 3 has only been demonstrated in an emulator.
- [`Producdevity/reframed-vr`](https://github.com/Producdevity/reframed-vr) and [`Mac898/OQVR`](https://github.com/Mac898/OQVR): Standalone Linux XR projects using Monado and open tracking approaches. The former's Quest 3 validation is limited to QEMU and replay tests on locked hardware; the latter runs mainline Linux 6.18 and Monado on Quest 2.
- [`Mobile NixOS`](https://github.com/mobile-nixos/mobile-nixos): NixOS boot image, initrd USB debugging and Qualcomm Android partition tooling for phones. It does not provide Quest 3 headset support.

## Appendix: preliminary research

The following observations are based on source inspection on 2 January 2027: [`jrvr-cs/quest3-steamos` at `79e896b`](https://github.com/jrvr-cs/quest3-steamos/tree/79e896b), [`facebookincubator/oculus-linux-kernel` at `7df49c7d0`](https://github.com/facebookincubator/oculus-linux-kernel/tree/7df49c7d0), [`nicolas-riera/Quest1-SteamOS`](https://github.com/nicolas-riera/Quest1-SteamOS), [upstream Linux `v5.10.252`](https://github.com/gregkh/linux/tree/v5.10.252), and [`android12-5.10-lts` at `298dc7902`](https://github.com/aosp-mirror/kernel_common/tree/298dc7902). Nothing was built, flashed or run on a headset for this research.

### Boot and safety

`quest3-steamos` targets Quest OS build `53145330037100520`; Quest3Unlocker claims to support a wider set of builds. Qualcomm Secure Boot remains enabled after unlocking. Relocking a patched Quest 3 can brick it. Back up every partition, including unit-specific factory calibration, before modifying the device.

### Kernel divergence

Meta's `oculus-quest3-kernel-master` branch is based on Linux `5.10.252`. The 5.10 LTS line reached upstream end of life in December 2026; its compatibility with a chosen nixpkgs and systemd version needs checking.

The source comparison found approximately 6.66 million lines added to Meta's tree: 4.44 million in Qualcomm Wi-Fi, 333,000 in camera code, 323,000 in device trees, 240,000 in audio, 233,000 in display, 87,000 in video and vision engines, and 53,000 in `drivers/staging/oculus`, plus additions elsewhere. It also found up to 911 existing files modified relative to both upstream and the Android common kernel snapshot, which was at `5.10.245`. The version mismatch makes this an upper bound on the vendor changes rather than an exact patch count.

Meta's tracker uses vendor camera, DSP, vision engine and SyncBoss interfaces. Reusing the vendor kernel preserves those interfaces for initial bring-up, while a later kernel would need ports or replacements for them.

### Tracking bridge

The Quest 3 port starts `servicemanager`, DSP daemons, `trackingfidelityservice` and `trackingservice` in a chroot. Its preload shim `shim.c` handles logging and SELinux and blocks controller firmware updates; `host.c` supplies framework stubs. `q2metapose` reads pose records from `/proc/<pid>/mem`, while `q2ctlinput.py` reads controller buttons and sticks from SyncBoss.

The Quest 1 port offers an alternative to memory scraping. Its Bionic `q1trackd` client loads `libossdk.oculus.so` and exchanges head and controller poses, inputs and haptic requests with Monado through shared memory. A Quest 3 adaptation would need to verify the client interface and may require additional framework stubs, including VR focus. The Monado `quest1_hmd.c` and `quest1_controller.c` drivers would also need adaptation for Quest 3 display and lens parameters.
