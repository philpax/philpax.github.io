+++
status = { kind = "done", year = 2026 }
[taxonomies]
tags = ["nixos", "hardware"]
+++

[nixos-note8](https://github.com/philpax/nixos-note8) is an entirely Claude (Opus 5.6)-driven port of NixOS to my old Galaxy Note 8 (SM-N950F). For many years now, I have wanted a portable Linux handheld computer, but the hardware (e.g. the PinePhone) and the software (e.g. most Linux mobile distros, through no fault of their own) have disappointed me.

<!-- more -->

I'd been on the lookout for hardware that could run mainline-enough Linux, but could not find anything that could meet my criteria of having a competent CPU while being relatively affordable. While looking at the Surface Duo on eBay, I remembered that I had a phone of a similar vintage[^time] in my drawers, and figured it was worth a look - and lo and behold, I found [postmarketos-note8-RIL](https://github.com/athulkrishnan97/postmarketos-note8-RIL).

[^time]: On a long-enough timescale, 2017 and 2019 are *basically* the same, anyway.

After validating that that repo (well, its sibling) worked on my phone with a bit of tinkering, and after having [reported my experience upstream](https://github.com/athulkrishnan97/postmarketos-note8/issues/2), I then tasked Claude with porting NixOS to it, including bringing my [real NixOS configuration](https://github.com/philpax/nixos-configuration/pull/35) along. About a day of autonomous work later (including Claude automatically piloting the bootloader and operating the OS for testing - my input was to reboot the phone when it locked up), it was done.

I'm not claiming any credit for my role in this. I didn't do any of it - this was almost entirely autonomously completed by Claude - but I care not, for I finally have the portable Linux handheld computer I have coveted for so long.

The next problem: reworking the UX into something suitable for handheld use. We've already started - I have a bottom bar for spawning and switching between applications, tiling and moving around windows, bringing up a virtual keyboard and touchpad - but there is more to be done. Noctalia/Umbriel make this much less tedious, thankfully: iterating with Luau makes this a cinch. Kind of my thesis with [makima](../AI/makima.md) and [lunette](../Graphics_and_XR/lunette.md), too!

## Media

<BlueskyPost post="https://bsky.app/profile/philpax.me/post/3n5ramrmmlc2p" />
