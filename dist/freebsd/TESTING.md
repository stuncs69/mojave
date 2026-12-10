# Hardware test round

Run it in a VM first (VirtualBox, bhyve or QEMU, UEFI, 2 GB RAM), then on a
laptop. Each step says what to do, what should happen, and where to look when it
doesn't.

Where to look:

- **doctor**: `mojavectl doctor` in a terminal inside the session. Every FAIL/WARN
  line comes with a fix.
- **session.log**: `~/.local/state/mojave/session.log`, the output of mojaved,
  mojave-shell, mojave-supervise, bspwm and sxhkd.
- **login.log**: `/var/log/mojave-login.log`, the greeter, Xorg start, PAM and the
  unlock socket.
- **Xorg.log**: `/var/log/Xorg.0.log`, drivers and input devices.
- **events**: `mojavectl events`, the live daemon events (actions, OSD, tray).

Write down the machine, the FreeBSD version, and the result of every step.

## 1. Install

1. Install FreeBSD 14.2 or newer and create a user. VM: add `xf86-video-vmware`
   (VMware) or nothing (scfb/vesa). Laptop: `pkg install drm-kmod`, then
   `sysrc kld_list+=i915kms` (Intel) or `amdgpu` (AMD), and reboot.
2. `cargo build --release`, then
   `sh dist/freebsd/install.sh -u USER` as root.
   Expect: packages install, and the script prints each change (doas rules,
   wpa_supplicant.conf, sysctl, rc.conf, autofs, groups). If it stops, the
   last lines show the failing command; nothing after it ran.
3. Run the script again. Expect: no "added", "wrote" or "installed …" lines
   apart from the binaries.
4. `doas -C /usr/local/etc/doas.conf zzz` as USER after logging in again.
   Expect: `permit nopass`. On failure: `id -Gn` must list wheel.

## 2. Greeter and login

1. `service mojave_login start` (or reboot). Expect: the Mojave greeter on
   vt 9. If not: login.log, Xorg.log.
2. Log in with a wrong password. Expect: an error and a short delay, then the
   greeter is usable again.
3. Log in with the right one. Expect: wallpaper, bar on top, no error popups
   within 10 s. If not: session.log.
4. `mojavectl doctor`. Expect: no FAIL. WARNs only for things the machine
   lacks (no backlight in a VM, no Wi-Fi).

## 3. Lock and suspend

Laptop only, except 3.4.

1. Close the lid. Expect: the Mojave lock screen comes up first, then the
   machine suspends. Opening the lid shows the lock screen, never the desktop.
   If it doesn't suspend: `sysctl hw.acpi.lid_switch_state` must be S3. If
   it wakes unlocked: session.log (`devd`), and doctor's devd line.
2. Press the power button with `hw.acpi.power_button_state=S3`. Expect: as 3.1.
3. Run `zzz` from a terminal (`doas zzz`). Expect: as 3.1.
4. `super + Escape`. Expect: the lock screen. Enter a wrong password: it shakes
   or shows an error and stays locked. The right one unlocks. If the password
   is never accepted: login.log (unlock socket, PAM service `mojave-unlock`).
5. Log in through `startx`-style manual start (README). `super + Escape`.
   Expect: the fallback locker (slock). doctor warns "manual session".
6. Suspend from the power menu in the bar. Expect: locks, then suspends. If the
   menu says permission denied: doctor's doas lines.

## 4. Idle lock and suspend

1. Settings > Power: idle lock 1 min, suspend 2 min. Leave the machine alone.
   Expect: locked after 1 min, suspended after 2. If not: session.log (`idle`).
2. Play a video in a browser for 3 min. Expect: no lock (the player inhibits
   idle).
3. Restore the defaults (10 and 15 min).

## 5. Autostart and tray

1. Settings > Startup apps: add an app (e.g. `xterm`). Log out and back in.
   Expect: it starts once. `bspc wm -r` must not start a second copy.
2. Start an app with a StatusNotifier tray icon (e.g. KeePassXC). Expect: the
   icon appears in the bar, left click activates, right
   click opens its menu. Quit the app: the icon goes away. If not: doctor's
   D-Bus line, session.log (`tray`).

## 6. Displays

1. Plug in an external monitor. Expect: it lights up within 5 s, gets a
   desktop, the bar stays on the primary monitor. If not: session.log
   (`hardware`), `xrandr --query`.
2. Settings > Displays: change layout (side by side, then mirror). Expect: the
   change applies, and "Keep these display settings? Reverting in 15 s." Wait:
   it reverts. Do it again and press Keep: it stays after a re-login.
3. Make the external monitor primary. Expect: the bar moves to it, workspaces
   1-5 move with it.
4. Unplug it. Expect: windows move to the laptop panel, the bar is back there.

## 7. Touchpad and mouse

1. Settings > Mouse & touchpad: tap to click, natural scrolling, pointer speed,
   disable while typing. Each takes effect at once and survives a re-login.
   If a switch is missing: doctor's libinput line, Xorg.log (the touchpad must
   use the libinput driver, not synaptics).
2. Plug in a USB mouse. Expect: the same settings apply to it.

## 8. Wi-Fi

Laptop with a wlan device configured in rc.conf (`wlans_iwlwifi0=wlan0`,
`ifconfig_wlan0="WPA DHCP"`).

1. Quick settings (`super + c`) > Wi-Fi. Expect: nearby networks with signal
   and lock icons. If "Can't reach wpa_supplicant": doctor's Wi-Fi line.
2. Join a WPA2 network. Expect: connected within 20 s, the bar shows it, and it
   rejoins after a reboot (saved in /etc/wpa_supplicant.conf).
3. Join a WPA3 (SAE) network. Expect: as 8.2. If it fails on WPA3 only: the
   driver may lack SAE; `wpa_cli get_capability key_mgmt`.
4. Join with a wrong password. Expect: "Couldn't join … Check the password"
   within seconds, and the previous network still works.
5. Forget a network. Expect: gone from the saved list; no automatic rejoin.
6. Turn Wi-Fi off and on from quick settings. Expect: the interface goes down
   and comes back. If permission denied: doctor's `service netif` lines.

## 9. Keys and shortcut overview

1. Volume, mute and brightness keys. Expect: the change plus an on-screen
   indicator. Brightness: doctor's backlight line (video group).
2. `Print`, then `shift + Print` and drag an area. Expect: PNGs in ~/Pictures
   (or the configured folder). If nothing: doctor's screenshots line.
3. `super + slash`. Expect: the shortcut overview. It closes with Escape, with
   a click outside it, and with `super + slash` again.

## 10. Lock screen (Mojave)

1. Lock with two monitors connected. Expect: every monitor covered, the
   password field on the primary one.
2. While locked: `super + Return`, `alt + Tab`, switching VTs with
   `ctrl + alt + F1` then back. Expect: nothing reaches the desktop; it stays
   locked.
3. Kill the lock screen from another VT (`pkill mojave-lock`). Expect: the
   session stays locked (it comes back) or ends; it never shows the desktop.
   Record which. If it shows the desktop: login.log and session.log.

## 11. Audio output

1. Connect headphones or HDMI audio. Quick settings: the output list shows both
   devices; pick one. Expect: sound moves to it; `sysctl hw.snd.default_unit`
   matches. If "permission denied": doctor's `sysctl hw.snd.default_unit` line.
2. Volume keys change the selected output.

## 12. USB media and default apps

1. Plug in a FAT32 stick. Expect: it shows up in Files (`super + e`) under
   /media, and you can create a file on it. If read-only: doctor's operator and
   special_media_mojave lines. If it doesn't appear: doctor's autofs line,
   `mount -t autofs`.
2. Eject it in Files, then unplug. Expect: unmounted first; "busy" if a
   terminal still sits in it.
3. Repeat with exFAT and NTFS sticks (fusefs-exfat, fusefs-ntfs).
4. Settings > Default apps: set a browser and a text editor. Expect:
   `xdg-open https://freebsd.org` and `xdg-open file.txt` open them; double
   click in Files does too. Folders open in Mojave Files.

## 13. Window switcher and tray

1. Open three windows on two workspaces. `super + Tab`. Expect: a switcher with
   all of them; Tab moves, releasing super focuses the window, switching
   workspace when needed. Escape cancels.
2. Tray: an app that closes to the tray (e.g. a chat client) keeps its icon
   after its window closes; clicking it brings the window back.

## 14. Crash recovery

1. `pkill -SEGV mojave-shell`. Expect: the bar is back within 2 s; session.log
   has "mojave-supervise: mojave-shell: was killed by signal 11 … restarting".
2. `pkill -SEGV mojaved`. Expect: as 14.1, for mojaved; volume keys work
   again afterwards.
3. Kill mojave-shell 5 times within 10 s each
   (`for i in 1 2 3 4 5; do pkill -SEGV mojave-shell; sleep 2; done`).
   Expect: it stays down, a "mojave-shell keeps crashing" notification is in
   the history, and session.log says it gave up. `bspc wm -r` brings it back.
4. `bspc wm -r` three times in a row. Expect: still exactly one mojaved and one
   mojave-shell (`pgrep -lx mojaved mojave-shell`).
5. `pkill mojaved` (SIGTERM). Expect: it stays stopped (a clean exit isn't a
   crash); `bspc wm -r` starts it again.
6. Log out (power menu > Log out). Expect: the greeter returns, and no Mojave
   process of USER is left (`pgrep -lu USER mojave`).
