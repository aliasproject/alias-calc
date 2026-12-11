# Headless compositors for ALI-2350's desktop checks (alias-calc repo).
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed sway kwin weston cosmic-comp mesa dbus at-spi2-core python-gobject \
      wtype wl-clipboard grim libxkbcommon ttf-dejavu >/dev/null 2>&1 && pacman -Scc --noconfirm >/dev/null 2>&1; \
    useradd -m t
