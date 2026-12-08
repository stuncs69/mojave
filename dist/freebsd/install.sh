#!/bin/sh
set -eu

build=${1:-target/release}

if [ "$(id -u)" -ne 0 ]; then
    echo "install.sh: run as root" >&2
    exit 1
fi

install -m 0755 "$build/mojave-login" /usr/local/sbin/mojave-login
for bin in mojave-greet mojave-shell mojaved mojavectl mojave-launcher mojave-settings \
    mojave-control mojave-notify mojave-files mojave-monitor; do
    install -m 0755 "$build/$bin" "/usr/local/bin/$bin"
done
install -m 0755 dist/mojave-session /usr/local/bin/mojave-session

install -d -m 0755 /usr/local/share/xsessions /usr/local/etc/pam.d /usr/local/etc/rc.d /usr/local/etc/mojave
install -m 0644 dist/xsessions/mojave.desktop /usr/local/share/xsessions/mojave.desktop
install -m 0644 dist/freebsd/pam.d/mojave /usr/local/etc/pam.d/mojave
install -m 0555 dist/freebsd/rc.d/mojave_login /usr/local/etc/rc.d/mojave_login
if [ ! -e /usr/local/etc/mojave/login.toml ]; then
    install -m 0644 dist/freebsd/login.toml /usr/local/etc/mojave/login.toml
fi

pw usershow _mojave >/dev/null 2>&1 || pw useradd -n _mojave -c "Mojave greeter" -d /var/db/mojave-greeter -s /usr/sbin/nologin
install -d -o _mojave -g _mojave -m 0700 /var/db/mojave-greeter

sysrc mojave_login_enable=YES

echo "Installed. Start with: service mojave_login start"
