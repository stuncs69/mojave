Mojave Hardware Test Round
==========================

Run it in a VM first (VMware, VirtualBox, bhyve or QEMU; UEFI, 2 GB RAM),
then on a laptop. Record the machine, the FreeBSD version and the result of
every step. Each step is: what to do, Expect: what should happen, Else: where
to look.

Where to Look
-------------

* doctor: `mojavectl doctor` inside the session; FAIL and WARN lines come
  with a fix, SKIP is hardware the machine doesn't have
* session.log: `~/.local/state/mojave/session.log` (mojaved, mojave-shell,
  mojave-supervise, bspwm, sxhkd)
* login.log: `/var/log/mojave-login.log` (greeter, Xorg start, PAM, unlock
  socket)
* Xorg.log: `/var/log/Xorg.0.log` (drivers, input devices)
* events: `mojavectl events` (live daemon events: actions, OSD, tray)

Basics
======

1 Install
---------

1. Install FreeBSD 15.1 or newer and create a user.
   * VMware: `pkg install xf86-video-vmware`; scfb/vesa need nothing
   * Laptop: `pkg install drm-kmod`, `sysrc kld_list+=i915kms` (Intel) or
     `amdgpu` (AMD), reboot
2. `cargo build --release`, then as root `sh dist/freebsd/install.sh -u USER`.
   Expect: packages install and every change is printed.
   Else: the last lines show the failing command; nothing after it ran.
3. Run the script again.
   Expect: no "added", "wrote" or "installed" lines except the binaries.
4. Log in again, then as USER `doas -C /usr/local/etc/doas.conf zzz`.
   Expect: `permit nopass`. Else: `id -Gn` must list wheel.

2 Greeter and Login
-------------------

1. `service mojave_login start`, or reboot.
   Expect: the greeter on vt 9. Else: login.log, Xorg.log.
2. Log in with a wrong password.
   Expect: an error and a short delay, then the greeter works again.
3. Log in with the right one.
   Expect: wallpaper, bar on top, no error popups within 10 s.
   Else: session.log.
4. doctor.
   Expect: no FAIL or WARN. In a VM, lid, Wi-Fi, backlight and power profiles
   are SKIP, and no GPU driver is suggested.

3 Lock and Suspend
------------------

Laptop only, except 3.4.

1. Close the lid.
   Expect: lock screen, then suspend; opening shows the lock screen, never
   the desktop.
   Else: `sysctl hw.acpi.lid_switch_state` must be S3; if it wakes unlocked,
   session.log (devd) and doctor's devd line.
2. Power button, with `hw.acpi.power_button_state=S3`. Expect: as 3.1.
3. `doas zzz`. Expect: as 3.1.
4. `super + x`.
   Expect: lock screen; a wrong password shakes or errors and stays locked,
   the right one unlocks.
   Else: login.log (unlock socket, PAM service mojave-unlock).
5. Start bspwm without mojave-session, then `super + x`.
   Expect: slock; doctor warns "manual session".
6. Suspend from the bar's power menu.
   Expect: lock, then suspend. Else: doctor's doas lines.

4 Idle
------

1. Settings › Power: idle lock 1 min, suspend 2 min. Leave the machine.
   Expect: locked after 1 min, suspended after 2. Else: session.log (idle).
2. Play a video in a browser for 3 min. Expect: no lock.
3. Restore 10 and 15 min.

5 Autostart and Tray
--------------------

1. Settings › Startup apps: add `alacritty`, log out and in.
   Expect: it starts once; `bspc wm -r` doesn't start a second copy.
2. Start an app with a tray icon (KeePassXC).
   Expect: icon in the bar; left click activates, right click opens its
   menu, quitting removes it. Else: doctor's D-Bus line, session.log (tray).

6 Displays
----------

1. Plug in an external monitor.
   Expect: on within 5 s with its own desktop; the bar stays on the primary.
   Else: session.log (hardware), `xrandr --query`.
2. Settings › Displays: side by side, then mirror.
   Expect: it applies and asks "Keep these display settings? Reverting in
   15 s."; waiting reverts; Keep survives a re-login.
3. Make the external monitor primary.
   Expect: the bar and workspaces move to it.
4. Unplug it. Expect: windows and the bar return to the laptop panel.

7 Touchpad and Mouse
--------------------

1. Settings › Mouse & touchpad: tap to click, natural scrolling, pointer
   speed, disable while typing.
   Expect: each applies at once and survives a re-login.
   Else: doctor's libinput line; Xorg.log must show libinput, not synaptics.
2. Plug in a USB mouse. Expect: the same settings apply.

8 Wi-Fi
-------

Needs a wlan in rc.conf: `wlans_iwlwifi0=wlan0`, `ifconfig_wlan0="WPA DHCP"`.

1. Quick settings (`super + space`) › Wi-Fi.
   Expect: nearby networks with signal and lock icons.
   Else: "Can't reach wpa_supplicant" means doctor's Wi-Fi line.
2. Join a WPA2 network.
   Expect: connected within 20 s, shown in the bar, rejoined after a reboot.
3. Join a WPA3 (SAE) network. Expect: as 8.2.
   Else: `wpa_cli get_capability key_mgmt`; the driver may lack SAE.
4. Join with a wrong password.
   Expect: "Couldn't join … Check the password" within seconds; the previous
   network still works.
5. Forget a network. Expect: gone from the list, no rejoin.
6. Turn Wi-Fi off and on. Expect: the interface goes down and comes back.
   Else: doctor's `service netif` lines.

9 Keys
------

1. Volume, mute and brightness keys.
   Expect: the change and an on-screen indicator.
   Else: doctor's backlight line (video group).
2. `Print`, then `shift + Print` and drag an area.
   Expect: PNGs in ~/Pictures or the configured folder.
   Else: doctor's screenshots line.
3. `super + slash`.
   Expect: the shortcut overview; it closes with Escape, a click outside, or
   `super + slash`.

10 Lock Screen
--------------

1. Lock with two monitors.
   Expect: every monitor covered, the password field on the primary.
2. While locked: `super + Return`, `alt + Tab`, `ctrl + alt + F1` and back.
   Expect: still locked; nothing reaches the desktop.
3. From another VT: `pkill mojave-lock`.
   Expect: the lock comes back or the session ends, never the desktop;
   record which. Else: login.log, session.log.

11 Audio
--------

1. Connect headphones or HDMI audio; pick it in quick settings.
   Expect: sound moves; `sysctl hw.snd.default_unit` matches.
   Else: doctor's `hw.snd.default_unit` line.
2. Volume keys. Expect: they change the selected output.

12 USB Media and Default Apps
-----------------------------

1. Plug in a FAT32 stick.
   Expect: it shows in Files (`super + e`) under /media and is writable.
   Else: read-only means doctor's operator and special_media_mojave lines;
   missing means doctor's autofs line and `mount -t autofs`.
2. Eject in Files, then unplug.
   Expect: unmounted first; "busy" while a terminal sits in it.
3. Repeat with exFAT and NTFS.
4. Settings › Default apps: set a browser and a text editor.
   Expect: `xdg-open https://freebsd.org`, `xdg-open file.txt` and double
   click in Files use them; folders open in Files.

13 Window Switcher and Tray
---------------------------

1. Three windows on two workspaces, then `super + w`.
   Expect: all three listed; Tab moves, releasing super focuses (switching
   workspace if needed), Escape cancels.
2. An app that closes to the tray.
   Expect: the icon stays; clicking it brings the window back.

14 Crash Recovery
-----------------

1. `pkill -SEGV mojave-shell`.
   Expect: the bar is back within 2 s; session.log has "mojave-supervise:
   mojave-shell: was killed by signal 11 … restarting".
2. `pkill -SEGV mojaved`. Expect: as 14.1; volume keys work afterwards.
3. `for i in 1 2 3 4 5; do pkill -SEGV mojave-shell; sleep 2; done`.
   Expect: it stays down, "mojave-shell keeps crashing" is in the
   notification history, session.log says it gave up; `bspc wm -r` restores.
4. `bspc wm -r` three times.
   Expect: one mojaved and one mojave-shell (`pgrep -lx mojaved mojave-shell`).
5. `pkill mojaved`. Expect: stays stopped; `bspc wm -r` starts it.
6. Power menu › Log out.
   Expect: the greeter; `pgrep -lu USER mojave` is empty.

X11 Integration
===============

What the GTK preview can't show. Needs `pkg install xprop xwininfo`.

15 Window Management
--------------------

1. `bspc query -T -d | grep -o '"className":"[^"]*"'`.
   Expect: no mojave-shell, no empty class for a Mojave window.
   Else: doctor's "bar:" lines.
2. `xprop -name mojave-shell WM_CLASS _NET_WM_WINDOW_TYPE _NET_WM_STRUT_PARTIAL`.
   Expect: `"mojave-shell", "mojave-shell"`, `_NET_WM_WINDOW_TYPE_DOCK`, and
   a third strut value equal to the bar height in device pixels.
3. `bspc query -T -m | grep -o '"padding":{[^}]*}'` and
   `bspc config ignore_ewmh_struts`.
   Expect: top equals the bar height, and `true`. Three terminals tile right
   under the bar with no double gap. Settings › Bar height updates the
   padding within a second.
4. `xwininfo -name mojave-shell`.
   Expect: the primary monitor's x, y and width, also at sizes like 2358x1280.
5. `super + d`.
   Expect: the launcher floats centred on the focused monitor, above tiled
   windows, not in the bar's window list, moving nothing; Escape closes it.
6. `mojave-control` from a terminal.
   Expect: a floating panel under the bar's right end; its fields take input.
7. `mojavectl notify test hello`, typing in a terminal.
   Expect: a popup under the bar's right end; the terminal keeps the
   keyboard. `mojave-notify`: unmanaged, under the bar, never focused.
8. `super + shift + comma`, `super + e`, `super + shift + Escape`.
   Expect: tiled windows with borders, listed in the bar.
9. `super + x` with a terminal focused.
   Expect: every monitor and the bar covered; keys go to the password field.
10. Log out.
    Expect: the greeter covers every monitor; `pgrep bspwm` is empty.

16 Wallpaper
------------

1. After login.
   Expect: `xprop -root _XROOTPMAP_ID` names a pixmap;
   `file ~/.cache/mojave/wallpaper.png` matches `xrandr --current | head -1`;
   no "mojaved: wallpaper" errors; doctor's wallpaper line is PASS and names
   the scene.
2. `mojavectl phase set` night, dawn, daylight, dusk, then adaptive.
   Expect: each change within seconds; the scene changes as a place, not a
   tint (section 23).
3. `mojavectl config set wallpaper.source harbour-neon-skyline`.
   Expect: the harbour within about a second.
4. `pkill -x mojaved; bspc wm -r` three times quickly.
   Expect: no `.wallpaper.png.*.tmp` in ~/.cache/mojave; one root pixmap;
   flat pixmap memory (`xrestop -b -m 1 | grep -i pixmap`).
5. Old config: under `[appearance]` set `adaptive_wallpaper = false` and
   `wallpaper = "/home/USER/Pictures/x.jpg"`, then `bspc wm -r`.
   Expect: the picture, copied to ~/.local/share/mojave/wallpapers;
   config.toml has `[wallpaper] source = "imported:<16 hex>"` and no
   adaptive_wallpaper.

17 Monitor Geometry and Hotplug
-------------------------------

1. `xrandr --current`; note the output names.
   Expect: doctor's "monitors:" line lists the same rectangles, whatever the
   names (`default` on scfb/vesa, the driver's own otherwise).
2. VM: resize with VMware's Autofit guest (xf86-video-vmware, open-vm-tools)
   or `xrandr -s 1600x900`.
   Expect: within 2 s the bar spans the new width, padding is unchanged, the
   wallpaper is redrawn at the new size.
3. Primary on the right or lower monitor
   (`xrandr --output B --primary --right-of A`).
   Expect: the bar on B only; B's padding is the bar height, A's is 0; the
   wallpaper is drawn per monitor, not stretched across both.
4. Unplug and replug the second monitor.
   Expect: as 6.1 and 6.4; no WARN on doctor's "monitors:" line.
5. `GDK_SCALE=2` in ~/.profile, log in again.
   Expect: the bar twice as tall in device pixels; padding and strut match.

18 Rendering
------------

1. VM: doctor's "GTK rendering:" line.
   Expect: cairo, with the reason (no render node or no DRI3); one "no
   accelerated rendering" line in session.log; no "Failed to save pipeline
   cache". Mesa's "DRI3 error", once per program, is harmless.
2. `mojavectl config set appearance.renderer gl`, log out and in.
   Expect: everything draws (llvmpipe); doctor WARNs that GL is forced
   without a GPU. Set it back to `auto`.
3. Laptop with drm-kmod.
   Expect: doctor names the render node; GTK's default renderer is used.

19 Terminal
-----------

1. Fresh account, `super + Return`.
   Expect: alacritty in Iosevka, phase palette, 94 % background, padding
   from the style; `~/.config/mojave/alacritty/alacritty.toml` and
   `phase.toml` exist.
2. `[colors.primary] background = "#ff0000"` in
   ~/.config/alacritty/alacritty.toml.
   Expect: the open terminal turns red; Mojave doesn't override it.
   Remove it again.
3. `mojavectl phase set night`, then `daylight`.
   Expect: the open terminal turns dark, then light, within seconds.
4. Settings › Appearance › Transparency at 60 %.
   Expect: the terminal, Files, Monitor and Settings show the wallpaper
   through; text stays solid; 100 % is opaque. With `pkill picom`, Files,
   Monitor and Settings turn opaque.

20 Interface Styles
-------------------

For each of modern, classic, soft and console
(`mojavectl config set appearance.style NAME`):

1. Expect: the bar keeps its height and stays a dock; padding follows it.
2. Expect: spacing, type, borders and corners match `mojave-shell --preview`;
   soft's floating bar is rounded with picom, square without.
3. Soft falls back from Inter to IBM Plex Sans (no FreeBSD package). Note
   it; not a failure.

21 doctor
---------

1. VM. Expect: SKIP for lid, Wi-Fi, brightness and power profiles; PASS for
   bar, monitors, wallpaper and rendering.
2. `bspc rule -a mojave-shell manage=on; pkill -x mojave-shell`.
   Expect: FAIL "bspwm manages (tiles) the bar window"; `bspc wm -r`
   restores the rules.
3. `mojave-shell & sleep 3; mojavectl doctor`.
   Expect: the second copy exits at once; no duplicate reported.

Appearance
==========

Greeter, desktop and lock screen share one look. Screenshot each step with
`import -window root` or Print and keep them with the results.

22 Login Appearance
-------------------

1. Settings › Appearance › Interface: Console, then log out.
   Expect a Console greeter: monospace, left-aligned `login:` and
   `password:`, a hint row (`F10 power`, `Enter log in`, `F1 session` and
   `F2 user` when there is a choice), no avatar, icons or spinner, square
   corners, the desktop's scene and palette. Repeat with Classic (title bar,
   raised buttons, sunken field, no animation), Soft (rounded, roomy) and
   Modern (compact).
2. `ls -ln /var/db/mojave/profiles`.
   Expect: the directory root:_mojave 0750; `<uid>.toml`, and `<uid>.png`
   only for an imported wallpaper, root:_mojave 0640. The toml has style,
   mode, fonts, whole-degree latitude and longitude, wallpaper and outputs;
   no paths.
3. Reboot.
   Expect: before anyone types, the last user's style, wallpaper and
   palette; with one stored profile, that one; with none, login.toml's style.
4. Pick a second user with another style (`F2` in Console, the user
   switcher otherwise).
   Expect: style, palette, fonts and wallpaper switch at once; the display
   mode doesn't.
5. `rm /var/db/mojave/profiles/*; service mojave_login restart`.
   Expect: login.toml's style and Fuji Dawn Lake.
6. Tampering:
   * `ui_font = "x\"; } * { color: red"` in config.toml, log out.
     Expect: the default font in the greeter and the profile; no CSS errors
     in login.log.
   * `ln -s /etc/master.passwd ~/.local/share/mojave/wallpapers/x.png`,
     pick it. Expect: nothing outside the session is read; the greeter shows
     a scene.
7. `super + x`.
   Expect: the greeter's style, wallpaper (animated when on), clock and
   fonts.
8. Log in, log out, lock, unlock.
   Expect: no frame of another style, palette or wallpaper in between.

23 Adaptive Wallpapers
----------------------

Reference: `cargo run -p mojave-theme --release --features png --example
contact_sheet` writes target/headless/wallpaper-contact-sheet.png (rows:
Fuji, Harbour, Redwood, Cliff; columns: dawn, daylight, dusk, night).

For each of fuji-dawn-lake, harbour-neon-skyline, redwood-forest-light and
cliff-village-sea, `mojavectl phase set` dawn, daylight, dusk, night:

1. Expect: the composition never moves; only light, sky, reflections and
   what is lit change.
2. Fuji: sun at dawn, blue sky by day, low sun and warm horizon at dusk;
   stars, moon and a moon path on the lake at night. Cranes, boat, ripples
   and reeds move.
3. Harbour: facades, unlit windows and a blue sky by day (not a brighter
   night); windows and neon on at dusk; the neon night at night. Ferry,
   bridge traffic and ripples move.
4. Redwood: warm shafts and mist at dawn, green day, amber dusk; dark trunks
   with a moonlit rim and a few fireflies at night.
5. Cliff: warm walls at dawn, bright village by day, golden dusk; lit
   windows, stars and a moon path at night. Boats, gulls (not at night),
   clouds and windmill sails move.
6. `mojavectl config set appearance.transition_minutes 40`, then cross a
   phase boundary (or the time-lapse in Settings).
   Expect: a blend; nothing jumps or flickers.
7. Every style at one phase, animation off, a root screenshot each.
   Expect: identical images.
8. No network, reboot. Expect: all four still work.

24 Imported Wallpapers
----------------------

1. Settings › Appearance › Wallpaper › Import image…: a PNG, a JPEG, a WebP.
   Expect: each listed with name and thumbnail, and the wallpaper on every
   monitor.
2. Delete the originals, log out and in. Expect: unchanged.
3. Scaling.
   Expect: Fill covers and crops, Fit shows all with dark bars, Stretch
   stretches, Center is 1:1, Tile repeats 1:1.
4. Change phase and style.
   Expect: the image never changes (no tint, dimming or ASCII effect); only
   the bar and windows follow the phase.
5. Import a text file renamed .png, a truncated JPEG, a 20000 px wide PNG.
   Expect: a clear error; nothing added.
6. `truncate -s 100 ~/.local/share/mojave/wallpapers/<id>.*` for the
   selected image, then `bspc wm -r`.
   Expect: the default scene, one "mojaved: wallpaper" line in session.log,
   a doctor FAIL naming the file.
7. Remove the selected image in Settings.
   Expect: Fuji Dawn Lake; the file is gone.
8. Log out.
   Expect: the greeter shows the image (/var/db/mojave/profiles/<uid>.png,
   at most 2560x1600). With "Show on login screen" off: a scene, and the png
   is gone.

25 Animation and Load
---------------------

1. `top -P`, a scene at the default 5 fps; then 1 and 15 fps.
   Expect: mojaved a few percent of one core (record it on old hardware or
   a VM); Xorg low.
2. Animation off.
   Expect: mojaved idles at 0 %; redraws only on phase, selection, setting
   or screen size changes.
3. Classic. Expect: interface animations stop; the wallpaper keeps moving.
4. Lock; on a laptop, unplug the charger with "Pause on battery" on.
   Expect: the animation pauses (mojaved near 0 %) and resumes after.
5. With picom and without (`pkill picom`), under VMware SVGA and scfb.
   Expect: smooth animation, no tearing or black frames.
6. An hour running.
   Expect: flat RSS (`ps -o rss -p $(pgrep -x mojaved)`); nothing written to
   ~/.cache/mojave while animating.

26 Display Modes Before Login
-----------------------------

1. Settings › Displays: a non-default resolution, Keep, log out.
   Expect: greeter and session in that resolution.
2. Two monitors with a saved layout.
   Expect: the greeter uses it, password field on the saved primary.
3. Unplug the second monitor, log out.
   Expect: the greeter on the remaining one at a supported mode.
4. VMware: switch between xf86-video-vmware and scfb or modesetting
   (`Virtual1` and `Virtual-1`).
   Expect: the saved mode still applies; one the driver lacks falls back to
   its preferred mode.
5. `scale = 2` in login.toml.
   Expect: greeter, desktop and lock screen scaled the same.

27 Display Names
----------------

1. `pw usermod USER -c "User &"`. Expect: the login name, not "User &".
2. `-c "Dr &"`. Expect: "Dr " and the login, first letter capitalised.
3. `-c "Ada Lovelace,Room 1,,"`. Expect: "Ada Lovelace".
