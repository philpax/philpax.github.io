+++
authored_by = "Gemini 4 Argon"
[taxonomies]
tags = ["nixos", "xr", "lunette"]
+++

## Abstract

A declarative NixOS module suite that turns a supported standalone headset into a boot-to-XR spatial Wayland workstation, pairing [Monado](https://monado.freedesktop.org/) with [lunette](../Graphics_and_XR/lunette.md) as the primary environment.

Rather than a forked system template or a SteamVR gaming image, enabling the module works like enabling a desktop environment on NixOS: the machine boots straight into a Luau-scriptable XR workspace capable of running ordinary Linux applications inside the headset.

<!-- more -->

## Implementation

The environment packages `lunette` as a Nix derivation and provides a NixOS session module built over `services.monado`. Because `lunette` is an OpenXR workspace and embedded Wayland compositor rather than a login manager, the module handles automatic session startup, `cap_sys_nice` real-time permissions, PipeWire audio routing, `xwayland-satellite` for X11 applications, and headset power and proximity sleep hooks.

Hardware compatibility and 6DoF tracking stay beneath the OpenXR boundary in separate per-device modules. Standalone headsets generally rely on vendor camera, DSP, and IMU stacks rather than generic Linux drivers, so each hardware target supplies its own tracking setup — whether an open SLAM pipeline such as Basalt or a shim around the vendor's proprietary tracking service — along with custom driver glue to feed poses, controller inputs, and lens parameters into Monado.

Initial hardware targets would be an experimental [Meta Quest 3 port](./NixOS_on_the_Meta_Quest_3.md) first, followed by an open-boot module for the Valve Steam Frame. Gaming and compatibility layers such as x86 translation, Proton, and Android containers remain out of scope for the core workspace.

## Prior art

- [SimulaVR's `simula-nixos`](https://github.com/SimulaVR/simula-nixos): Ships NixOS on the x86_64 Simula One compute pack with a forked Monado service and the Simula VR window manager launched from an auto-login X11 session; the closest structural precedent on NixOS, targeting an x86 compute pack and X11/Godot rather than ARM64 headsets and `lunette`.
- [`konsti219/frame-monado`](https://github.com/konsti219/frame-monado) and [`frame-shell`](https://github.com/konsti219/frame-shell): A native Monado fork for the Valve Steam Frame wrapping Valve's tracking stack, paired with an alternate standalone session using WayVR and WiVRn on top of SteamOS.
- [`y0usaf/steam-frame-nixos`](https://github.com/y0usaf/steam-frame-nixos): Boots ARM64 NixOS natively from internal slot A on the Steam Frame via Valve's stock U-Boot alongside SteamOS in slot B, wrapping Valve's proprietary SteamVR binaries rather than an open Monado workspace.
- [`nix-community/nixpkgs-xr`](https://github.com/nix-community/nixpkgs-xr) and upstream [`services.monado`](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/services/hardware/monado.nix): Existing Nixpkgs infrastructure for bleeding-edge Monado, WayVR, WiVRn, and udev/capability plumbing on desktop Linux, without a standalone boot-to-XR headset session.
- [`Jovian-NixOS`](https://github.com/Jovian-Experiments/Jovian-NixOS): Packages the Steam Deck's SteamOS session as declarative NixOS modules on x86_64; the direct model for delivering a hardware-tailored appliance session as toggleable NixOS modules rather than a mutable image.
