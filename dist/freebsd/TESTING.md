# Hardware test round

Run it in a VM first (VMware Workstation, VirtualBox, bhyve or QEMU, UEFI,
2 GB RAM), then on a laptop. Each step says what to do, what should happen, and
where to look when it doesn't.

Where to look:

- **doctor**: `mojavectl doctor` in a terminal inside the session. Every FAIL/WARN
  line comes with a fix; SKIP lines are hardware the machine doesn't have.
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
4. `mojavectl doctor`. Expect: no FAIL and no WARN on a fresh install. Missing
   hardware shows as SKIP, not WARN: in a VM the lid switch, Wi-Fi, backlight
   and power profiles are SKIP, and no GPU driver is suggested.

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

Sections 15 to 21 check the X11 integration, which the GTK preview can't show.
Some steps use `xprop` and `xwininfo` (`pkg install xprop xwininfo`; Mojave
doesn't need them).

## 15. Window management

1. `bspc query -T -d | grep -o '"className":"[^"]*"'`. Expect: no
   `mojave-shell` (the bar isn't a bspwm node), and no empty class name for a
   Mojave window. If the bar is listed: doctor's "bar:" lines.
2. `xprop -name mojave-shell WM_CLASS _NET_WM_WINDOW_TYPE _NET_WM_STRUT_PARTIAL`.
   Expect: `"mojave-shell", "mojave-shell"`, `_NET_WM_WINDOW_TYPE_DOCK`, and a
   strut whose third value is the bar height (in device pixels).
3. `bspc query -T -m | grep -o '"padding":{[^}]*}'` and
   `bspc config ignore_ewmh_struts`. Expect: `top` equals the bar height, and
   `true`. Open three xterms: the first tile starts right under the bar, with
   no double gap. Change Settings › Bar height: the padding follows within a
   second.
4. The bar spans the whole primary monitor, also at sizes like 2358x1280:
   `xwininfo -name mojave-shell` shows the monitor's x, y and width.
5. `super + space` (launcher). Expect: floating, centred on the focused
   monitor, above tiled windows, not in the bar's window list; it doesn't move
   other windows. Escape closes it.
6. `mojave-control` from a terminal (the bar's own quick settings is a
   popover). Expect: a floating panel under the right end of the bar, above
   tiled windows; typing in its fields works.
7. `mojavectl notify test hello`. Expect: the popup appears under the bar's
   right end, the focused window keeps the keyboard (keep typing in an xterm).
   `mojave-notify` from a terminal: an unmanaged window under the bar that
   doesn't take focus.
8. `super + comma` (Settings), `super + e` (Files), `super + m` (Monitor).
   Expect: ordinary tiled windows with borders, listed in the bar.
9. Lock (`super + Escape`) with an xterm focused. Expect: the lock screen
   covers every monitor, including the bar; keys typed go to the password
   field; nothing reaches the windows below.
10. Log out. The greeter covers every monitor at its own position, with no
   window manager running (`pgrep bspwm` is empty).

## 16. Wallpaper

1. After login: `xprop -root _XROOTPMAP_ID` names a pixmap, and
   `file ~/.cache/mojave/wallpaper.png` reports the screen size
   (`xrandr --current | head -1`). No `mojaved: wallpaper` or `xwallpaper`
   errors in session.log. doctor's "wallpaper:" line is PASS.
2. `mojavectl phase set night`, then `dawn`, `daylight`, `dusk`. Expect: the
   wallpaper changes within a few seconds each time. `mojavectl phase set adaptive`.
3. Settings › Appearance: turn the adaptive wallpaper off and pick a PNG.
   Expect: it fills every monitor (cropped, not stretched). Pick a JPEG: it is
   shown through xwallpaper. Pick a GIF: session.log says it isn't PNG or
   JPEG, doctor FAILs with the same. Turn the adaptive wallpaper back on: it
   returns at once.
4. `pkill -x mojaved; bspc wm -r` three times quickly. Expect: no
   `.wallpaper.png.*.tmp` files left in ~/.cache/mojave.

## 17. Monitor geometry and hotplug

1. `xrandr --current`. Write down the output names; Mojave must not care what
   they are called (`default` on scfb/vesa, the driver's own names on
   xf86-video-vmware or drm-kmod). doctor's "monitors:" line lists the same rectangles.
2. VM: resize the VMware window with "Autofit guest" (xf86-video-vmware and
   open-vm-tools), or `xrandr -s 1600x900`. Expect: within 2 s the bar spans
   the new width, bspwm's padding is unchanged, and the wallpaper is redrawn
   at the new size (step 16.1).
3. Two monitors with the primary on the right or lower one
   (`xrandr --output B --primary --right-of A`, non-zero origin). Expect: the
   bar on B only, B's padding equal to the bar height, A's padding 0; the
   wallpaper drawn per monitor without stretching across both.
4. Unplug and replug the second monitor. Expect: as 6.1/6.4; doctor's
   "monitors:" line has no WARN afterwards.
5. HiDPI: `GDK_SCALE=2` in ~/.profile, log in again. Expect: the bar twice as
   tall in device pixels, padding and strut match it (15.2/15.3).

## 18. Rendering

1. In the VM: doctor's "GTK rendering:" line says cairo (software) and why
   (no render node or no DRI3). session.log has one "no accelerated rendering"
   line from mojave-shell, and no `Failed to save pipeline cache` warnings.
   Mesa's "DRI3 error" lines may still appear once per program (GTK probes
   EGL at start); they are harmless.
2. `mojavectl config set appearance.renderer gl`, then log out and in.
   Expect: everything still draws (on llvmpipe), and doctor WARNs that GL is
   forced without a GPU. Set it back to `auto`.
3. On a laptop with drm-kmod: doctor names the render node and GTK's default
   renderer is used.

## 19. Terminal

1. On a fresh account, `super + Return`. Expect: xterm in Iosevka with the
   phase palette, no scrollbar, padding that follows the style.
   `~/.config/mojave/app-defaults/XTerm` exists.
2. Put `XTerm*background: red` in ~/.Xresources and `xrdb -merge
   ~/.Xresources`. Expect: new xterms are red; Mojave's file doesn't override
   it. Remove the line again.
3. `mojavectl phase set night`, open a new xterm: dark palette; `daylight`: light.

## 20. Interface styles in the session

For each of modern, classic, soft and console
(`mojavectl config set appearance.style NAME`):

1. The bar keeps its height through the change and stays a dock (15.1);
   padding follows the new bar height (15.3).
2. Spacing, typography, borders and corner radius match the preview
   (`mojave-shell --preview` on another machine); soft's floating bar shows
   its rounded corners with picom running, and square ones without it.
3. Soft uses Inter when it is installed; FreeBSD has no Inter package, so it
   falls back to IBM Plex Sans. Note it, it isn't a failure.

## 21. doctor

1. In the VM: SKIP for lid switch, Wi-Fi, brightness and power profiles;
   PASS for bar, monitors, wallpaper and rendering.
2. `bspc rule -a mojave-shell manage=on; pkill -x mojave-shell`. Expect: doctor
   FAILs "bspwm manages (tiles) the bar window". `bspc wm -r` restores the
   rules.
3. Start a second bar: `mojave-shell & sleep 3; mojavectl doctor`. Expect: the
   second copy exits at once (single instance); doctor reports no duplicate.
