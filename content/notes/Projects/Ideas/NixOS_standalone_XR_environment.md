+++
authored_by = "Gemini 4 Argon, revised by GPT-6.1-Terra"
[taxonomies]
tags = ["nixos", "xr", "lunette"]
+++

## Abstract

A NixOS environment for using a standalone XR headset as a spatial workstation. It would start [lunette](../Graphics_and_XR/lunette.md) on [Monado](https://monado.freedesktop.org/), providing a Luau-scriptable workspace for ordinary Linux applications.

The environment would be enabled through NixOS modules, like a desktop environment, rather than maintained as a separate system image. Its focus is spatial Wayland computing; gaming compatibility can be added separately.

<!-- more -->

## Implementation

A Nix package for lunette and a session module built on `services.monado` would provide the shared environment. The module would start the session and configure real-time permissions, PipeWire audio, and `xwayland-satellite` for X11 applications. It would also connect headset power and proximity events to the session. lunette provides the OpenXR workspace and Wayland compositor; it does not itself provide a login manager.

Headset support is a separate concern. Each device needs display, input and tracking support appropriate to its hardware, and may need driver or bridge code to supply poses, controller input and lens parameters to Monado. Tracking could use an open SLAM pipeline such as Basalt or a shim for a vendor's tracking service; enabling the shared environment alone would not make an unsupported headset work.

The first target would be the [Meta Quest 3](./NixOS_on_the_Meta_Quest_3.md), followed potentially by the Steam Frame. x86 translation, Proton and Android containers are outside the core environment.

## Prior art

- [SimulaVR's `simula-nixos`](https://github.com/SimulaVR/simula-nixos): A NixOS configuration for the x86_64 Simula One compute pack, with a forked Monado service and the Simula VR window manager in an auto-login X11 session.
- [`frame-monado`](https://github.com/konsti219/frame-monado) and [`frame-shell`](https://github.com/konsti219/frame-shell): A Monado fork that uses Valve's tracking stack on the Steam Frame, and an alternate SteamOS session using WayVR and WiVRn.
- [`steam-frame-nixos`](https://github.com/y0usaf/steam-frame-nixos): An ARM64 NixOS port for the Steam Frame that boots through Valve's U-Boot alongside SteamOS and wraps Valve's proprietary SteamVR binaries.
- [`nixpkgs-xr`](https://github.com/nix-community/nixpkgs-xr) and [`services.monado`](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/services/hardware/monado.nix): Existing NixOS packaging for Monado and related XR software, including service, udev and capability configuration.
- [`Jovian-NixOS`](https://github.com/Jovian-Experiments/Jovian-NixOS): NixOS modules for a Steam Deck-like experience on x86_64, illustrating how a device-oriented session can be packaged as NixOS configuration.
