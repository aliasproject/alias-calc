# Headless compositors for ALI-2350's desktop checks (alias-calc repo).
FROM archlinux:latest
# Every step must succeed: an image without its compositors would be kept
# and reused (run builds it only when the tag is missing).
# at-spi2-core and python-gobject: for a11y/tests/atspi/window in the same
# image.
RUN pacman -Syu --noconfirm --needed sway kwin weston cosmic-comp mesa dbus \
      wtype wl-clipboard grim libxkbcommon ttf-dejavu at-spi2-core python-gobject \
    && rm -rf /var/cache/pacman/pkg/*
