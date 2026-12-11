# Headless compositors for the window frame checks (tests/frame/run):
# weston and mutter (GNOME's), which don't draw frames, and sway, which does.
# libdecor with GTK, so its GTK plugin (GNOME's look) is the one used.
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed weston mutter sway libdecor gtk3 mesa dbus \
      libxkbcommon ttf-dejavu python grim at-spi2-core python-gobject \
    && rm -rf /var/cache/pacman/pkg/*
