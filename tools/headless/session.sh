#!/bin/bash
set -euo pipefail

export DISPLAY=:99 GDK_BACKEND=x11 NO_AT_BRIDGE=1 GTK_A11Y=none
export XDG_RUNTIME_DIR=/tmp/xdg-runtime HOME=/tmp/home USER="$(id -un)" LOGNAME="$(id -un)"
export XDG_CONFIG_HOME=$HOME/.config XDG_STATE_HOME=$HOME/.local/state
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" /out
chmod 700 "$XDG_RUNTIME_DIR"

Xvfb :99 -screen 0 "${SIZE:-1440x900}x24" -nolisten tcp >/tmp/xvfb.log 2>&1 &
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
eval "$(dbus-launch --sh-syntax)"
if [ "${WM:-}" = bspwm ]; then
    mkdir -p "$XDG_CONFIG_HOME/bspwm"
    printf '#!/bin/sh\nbspc monitor -d 1 2 3 4 5\n' >"$XDG_CONFIG_HOME/bspwm/bspwmrc"
    chmod +x "$XDG_CONFIG_HOME/bspwm/bspwmrc"
    bspwm >/tmp/bspwm.log 2>&1 &
    for _ in $(seq 50); do bspc query -M >/dev/null 2>&1 && break; sleep 0.1; done
fi
if [ "${COMPOSITOR:-}" = picom ]; then
    picom --backend xrender >/tmp/picom.log 2>&1 &
fi

shot() { import -window root "/out/$1.png"; echo "shot: $1.png"; }
wait_window() {
    local deadline=$((SECONDS + ${2:-60}))
    until xdotool search --onlyvisible --name "$1" >/dev/null 2>&1; do
        [ $SECONDS -lt $deadline ] || { echo "wait_window: no window '$1'" >&2; return 1; }
        sleep 0.2
    done
}
key() { xdotool key --delay 60 "$@"; }
export -f shot wait_window key

exec bash -c "$1"
