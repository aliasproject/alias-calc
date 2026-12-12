# Headless compositors for the title bar checks (tests/frame/run): weston
# and mutter (GNOME's), which draw no frames, so the app draws its own
# title bar, and sway, which draws the frame itself. Orca for the screen
# reader checks on mutter (tests/frame/input.py).
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed weston mutter sway mesa dbus \
      libxkbcommon ttf-dejavu python grim at-spi2-core python-gobject orca \
    && rm -rf /var/cache/pacman/pkg/*
