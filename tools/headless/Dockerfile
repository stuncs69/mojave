FROM --platform=linux/arm64 debian:trixie

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl unzip fontconfig build-essential pkg-config git \
        libgtk-4-dev libdbus-1-dev libpam0g-dev \
        xvfb xauth x11-utils x11-xserver-utils xdotool imagemagick \
        bspwm picom dbus dbus-x11 \
        fonts-inter fonts-dejavu-core adwaita-icon-theme hicolor-icon-theme \
    && rm -rf /var/lib/apt/lists/*

RUN set -e; base=https://github.com/IBM/plex/releases/download; mkdir -p /tmp/f /usr/local/share/fonts/plex; \
    for z in plex-sans%401.3.6/ibm-plex-sans.zip plex-sans-condensed%402.3.1/ibm-plex-sans-condensed.zip plex-mono%402.5.0/ibm-plex-mono.zip; do \
        curl -sSfL -o /tmp/f/p.zip "$base/%40ibm/$z"; unzip -qo /tmp/f/p.zip -d /tmp/f; done; \
    find /tmp/f -name "*.ttf" -path "*ttf*" -exec cp {} /usr/local/share/fonts/plex/ \;; rm -rf /tmp/f; fc-cache -f >/dev/null

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable --component clippy,rustfmt \
    && chmod -R a+rwX /opt/rustup /opt/cargo

COPY session.sh /usr/local/bin/mojave-headless
RUN chmod +x /usr/local/bin/mojave-headless
WORKDIR /src
ENTRYPOINT ["/usr/local/bin/mojave-headless"]
