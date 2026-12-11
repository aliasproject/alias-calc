# Headless compositors for the title bar checks (tests/frame/run): weston
# and mutter (GNOME's), which draw no frames, so the app draws its own
# title bar, and sway, which draws the frame itself.
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed weston mutter sway mesa dbus \
      libxkbcommon ttf-dejavu python grim at-spi2-core python-gobject \
    && rm -rf /var/cache/pacman/pkg/*
