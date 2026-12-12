#!/bin/sh
set -eu

usage() {
    echo "usage: install.sh [-P] [-u USER] [BUILD_DIR]" >&2
    echo "  -P       skip 'pkg install' (packages already present, or offline)" >&2
    echo "  -u USER  the desktop user: added to the wheel, video and operator groups" >&2
    echo "  BUILD_DIR  where the release binaries are (default: target/release)" >&2
    exit 2
}

PACKAGES="doas dbus gtk4 bspwm sxhkd picom
    xorg-minimal xf86-video-scfb xrandr libXrandr xinput setxkbmap libXScrnSaver
    xdg-utils shared-mime-info alacritty maim xclip libXext slock
    fusefs-exfat fusefs-ntfs
    plex-ttf iosevka dejavu adwaita-icon-theme hicolor-icon-theme"

POWERD_FLAGS="-a adaptive -b min|-a hiadaptive -b adaptive|-a maximum -b hiadaptive"
DOAS_GROUP=wheel
DOAS_CONF=/usr/local/etc/doas.conf
WPA_CONF=/etc/wpa_supplicant.conf
WPA_DIR=/var/run/wpa_supplicant

skip_pkg=
user=
while getopts Pu: opt; do
    case $opt in
        P) skip_pkg=1 ;;
        u) user=$OPTARG ;;
        *) usage ;;
    esac
done
shift $((OPTIND - 1))
[ $# -le 1 ] || usage
build=${1:-target/release}
dist=$(cd "$(dirname "$0")/.." && pwd)

if [ "$(id -u)" -ne 0 ]; then
    echo "install.sh: run as root" >&2
    exit 1
fi
if [ -n "$user" ] && ! pw usershow "$user" >/dev/null 2>&1; then
    echo "install.sh: no such user: $user" >&2
    exit 1
fi

say() {
    echo "install.sh: $*"
}

replace() {
    _file=$1 _mode=$2
    _tmp=$(mktemp "$_file.XXXXXX")
    cat >"$_tmp"
    if [ -f "$_file" ] && cmp -s "$_tmp" "$_file"; then
        rm -f "$_tmp"
        return 1
    fi
    chown root:wheel "$_tmp"
    chmod "$_mode" "$_tmp"
    mv -f "$_tmp" "$_file"
}

rc_set() {
    if ! sysrc -c "$1=$2" 2>/dev/null; then
        sysrc "$1=$2"
    fi
}

if [ -z "$skip_pkg" ]; then
    pkg install -y $PACKAGES
fi
if ! command -v doas >/dev/null 2>&1; then
    echo "install.sh: doas is missing; install it with 'pkg install doas' or run without -P" >&2
    exit 1
fi

install -m 0755 "$build/mojave-login" /usr/local/sbin/mojave-login
for bin in mojave-greet mojave-lock mojave-shell mojaved mojavectl mojave-launcher mojave-settings \
    mojave-control mojave-notify mojave-files mojave-monitor; do
    install -m 0755 "$build/$bin" "/usr/local/bin/$bin"
done
install -m 0755 "$dist/mojave-session" /usr/local/bin/mojave-session
install -m 0755 "$dist/mojave-supervise" /usr/local/bin/mojave-supervise

install -d -m 0755 /usr/local/share/xsessions /usr/local/share/applications /usr/local/etc/pam.d \
    /usr/local/etc/rc.d /usr/local/etc/mojave
install -m 0644 "$dist/xsessions/mojave.desktop" /usr/local/share/xsessions/mojave.desktop
install -m 0644 "$dist/applications/org.mojave.Files.desktop" /usr/local/share/applications/org.mojave.Files.desktop
install -m 0644 "$dist/freebsd/pam.d/mojave" /usr/local/etc/pam.d/mojave
install -m 0644 "$dist/freebsd/pam.d/mojave-unlock" /usr/local/etc/pam.d/mojave-unlock
install -m 0555 "$dist/freebsd/rc.d/mojave_login" /usr/local/etc/rc.d/mojave_login
if [ ! -e /usr/local/etc/mojave/login.toml ]; then
    install -m 0644 "$dist/freebsd/login.toml" /usr/local/etc/mojave/login.toml
    say "installed /usr/local/etc/mojave/login.toml"
fi
say "installed binaries and session files"

pw usershow _mojave >/dev/null 2>&1 || pw useradd -n _mojave -c "Mojave greeter" -d /var/db/mojave-greeter -s /usr/sbin/nologin
install -d -o _mojave -g _mojave -m 0700 /var/db/mojave-greeter
install -d -o root -g wheel -m 0755 /var/db/mojave
install -d -o root -g _mojave -m 0750 /var/db/mojave/profiles

root=$(cd "$dist/.." && pwd)
install -d -m 0755 /usr/local/share/doc/mojave
for doc in LICENSE THIRD_PARTY_NOTICES; do
    [ ! -f "$root/$doc" ] || install -m 0644 "$root/$doc" "/usr/local/share/doc/mojave/$doc"
done

doas_rules() {
    rule="permit nopass :$DOAS_GROUP as root cmd"
    echo "$rule zzz"
    echo "$rule shutdown args -r now"
    echo "$rule shutdown args -p now"
    echo "$POWERD_FLAGS" | tr '|' '\n' | while read -r flags; do
        echo "$rule sysrc args \"powerd_flags=$flags\""
    done
    echo "$rule service args powerd restart"
    for n in 0 1 2 3; do
        echo "$rule service args netif start wlan$n"
        echo "$rule service args netif stop wlan$n"
    done
    n=0
    while [ $n -le 15 ]; do
        echo "$rule sysctl args hw.snd.default_unit=$n"
        n=$((n + 1))
    done
    echo "$rule automount args -u"
}

if [ -f "$DOAS_CONF" ]; then
    begins=$(grep -c '^# BEGIN mojave$' "$DOAS_CONF" || true)
    ends=$(grep -c '^# END mojave$' "$DOAS_CONF" || true)
    if [ "$begins" != "$ends" ] || [ "$begins" -gt 1 ]; then
        echo "install.sh: $DOAS_CONF has unbalanced '# BEGIN mojave'/'# END mojave' markers; fix them by hand" >&2
        exit 1
    fi
fi
doas_new=$(mktemp /tmp/mojave-doas.XXXXXX)
{
    [ -f "$DOAS_CONF" ] && sed '/^# BEGIN mojave$/,/^# END mojave$/d' "$DOAS_CONF"
    echo "# BEGIN mojave"
    echo "# Managed by Mojave's install.sh; changes between these markers are overwritten."
    doas_rules
    echo "# END mojave"
} >"$doas_new"
if ! doas -C "$doas_new"; then
    rm -f "$doas_new"
    echo "install.sh: the new doas.conf doesn't parse; $DOAS_CONF left unchanged" >&2
    exit 1
fi
if replace "$DOAS_CONF" 0644 <"$doas_new"; then
    say "$DOAS_CONF: wrote the Mojave rules for :$DOAS_GROUP"
else
    chmod 0644 "$DOAS_CONF"
fi
rm -f "$doas_new"

[ -e "$WPA_CONF" ] || install -m 0600 /dev/null "$WPA_CONF"
wpa_add=
if ! grep -q '^[[:space:]]*ctrl_interface=' "$WPA_CONF"; then
    wpa_add="ctrl_interface=DIR=$WPA_DIR GROUP=$DOAS_GROUP"
elif ! grep -q '^[[:space:]]*ctrl_interface=.*GROUP=' "$WPA_CONF" &&
    ! grep -q '^[[:space:]]*ctrl_interface_group=' "$WPA_CONF"; then
    wpa_add="ctrl_interface_group=$DOAS_GROUP"
fi
if ! grep -q '^[[:space:]]*update_config=' "$WPA_CONF"; then
    wpa_add="$wpa_add${wpa_add:+
}update_config=1"
fi
if [ -n "$wpa_add" ]; then
    { printf '%s\n' "$wpa_add"; cat "$WPA_CONF"; } | replace "$WPA_CONF" 0600
    say "$WPA_CONF: added $(echo "$wpa_add" | tr '\n' ' ')(takes effect after 'service netif restart')"
fi
grep -q "^[[:space:]]*ctrl_interface=.*$WPA_DIR" "$WPA_CONF" ||
    say "warning: $WPA_CONF's ctrl_interface isn't $WPA_DIR; Mojave's Wi-Fi settings won't reach it"
grep -q '^[[:space:]]*update_config=0' "$WPA_CONF" &&
    say "warning: $WPA_CONF has update_config=0; networks joined from Mojave won't be saved"

if sysctl -n hw.acpi.supported_sleep_state 2>/dev/null | grep -qw S3 &&
    ! grep -q '^[[:space:]]*hw\.acpi\.lid_switch_state=' /etc/sysctl.conf 2>/dev/null; then
    echo 'hw.acpi.lid_switch_state=S3' >>/etc/sysctl.conf
    sysctl hw.acpi.lid_switch_state=S3
    say "/etc/sysctl.conf: closing the lid now suspends"
fi

rc_set mojave_login_enable YES
rc_set dbus_enable YES
service dbus status >/dev/null 2>&1 || service dbus start
if [ "$(sysrc -n powerdxx_enable 2>/dev/null || true)" = YES ]; then
    say "powerdxx is enabled; Mojave's power profiles drive powerd and won't work with it"
else
    rc_set powerd_enable YES
    service powerd status >/dev/null 2>&1 || service powerd start ||
        say "warning: powerd didn't start (no cpufreq(4) support, as in most VMs); power profiles won't apply"
fi
case " $(sysrc -n kld_list 2>/dev/null || true) " in
    *" fusefs "*) ;;
    *) sysrc kld_list+=fusefs ;;
esac
kldload -n fusefs

autofs_changed=
if replace /etc/autofs/special_media_mojave 0755 <"$dist/freebsd/autofs/special_media_mojave"; then
    say "installed /etc/autofs/special_media_mojave"
    autofs_changed=1
fi
media_line=$(printf '/media\t\t-media_mojave\t-nosuid,noatime,autoro')
if grep -q '^/media[[:space:]]' /etc/auto_master; then
    grep -q '^/media[[:space:]][[:space:]]*-media_mojave[[:space:]]' /etc/auto_master ||
        say "warning: /etc/auto_master has its own /media entry; left as is (FAT sticks may mount read-only)"
else
    awk -v line="$media_line" '/^#\/media[ \t]/ && !done { print line; done = 1; next } { print }
        END { if (!done) print line }' /etc/auto_master | replace /etc/auto_master 0644
    say "/etc/auto_master: mounts removable media under /media"
    autofs_changed=1
fi
if ! sysrc -c autofs_enable=YES 2>/dev/null; then
    sysrc autofs_enable=YES
    autofs_changed=1
fi
for svc in automountd autounmountd; do
    service "$svc" status >/dev/null 2>&1 || service "$svc" start
done
[ -z "$autofs_changed" ] || service automount restart

if [ -n "$user" ]; then
    for group in wheel video operator; do
        if ! id -Gn "$user" | tr ' ' '\n' | grep -qx "$group"; then
            pw groupmod "$group" -m "$user"
            say "added $user to $group (takes effect at the next login)"
        fi
    done
else
    say "no -u USER given: add the desktop user to wheel, video and operator yourself"
fi

say "done. Start with: service mojave_login start; then run 'mojavectl doctor' inside the session"
