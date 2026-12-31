//! Packages a computer or its desktop doesn't work without. The package
//! managers know the most basic ones; these are the rest, by name.

/// The system itself, how people log in, and the desktops: their shells,
/// window managers, settings and file managers.
const NAMES: &str = "
base linux linux-lts linux-zen linux-hardened bash coreutils util-linux filesystem setup dpkg apt rpm dnf dnf5 yum zypper pacman packagekit flatpak snapd glibc libc6 init sudo
polkit polkitd policykit-1 pkexec dbus dbus-broker openssh-server networkmanager network-manager network-manager-gnome
network-manager-applet nm-connection-editor bluez pipewire wireplumber pulseaudio plymouth shim mokutil
xorg xorg-server xserver-xorg xwayland wayland gdm gdm3 sddm lightdm lxdm greetd slick-greeter lightdm-gtk-greeter
gnome gnome-core gnome-shell gnome-session gnome-session-bin gnome-control-center gnome-settings-daemon mutter nautilus
gnome-initial-setup gnome-keyring xdg-desktop-portal xdg-desktop-portal-gnome xdg-desktop-portal-gtk xdg-desktop-portal-kde
kwin kwin-x11 kwin-wayland plasma plasma-desktop plasma-workspace plasma-meta systemsettings plasma-systemsettings dolphin
kde-standard kde-full kde-plasma-desktop kde-cli-tools kwalletmanager plasma-nm
xfce4 xfce4-session xfce4-panel xfce4-settings xfwm4 xfdesktop xfdesktop4 thunar
cinnamon cinnamon-session cinnamon-control-center cinnamon-desktop-environment muffin nemo
mate-desktop mate-desktop-environment mate-desktop-environment-core mate-session-manager mate-panel mate-control-center marco caja
lxqt lxqt-core lxqt-session lxqt-panel lxqt-config lxde lxde-core lxsession lxpanel pcmanfm pcmanfm-qt
budgie-desktop budgie-core budgie-control-center gala wingpanel pantheon-files io.elementary.files io.elementary.settings
cosmic-session cosmic-comp cosmic-panel cosmic-settings cosmic-files
sway swayfx hyprland niri river i3 i3-wm openbox awesome bspwm labwc
ubuntu-desktop xubuntu-core pop-desktop pop-shell update-manager software-properties-gtk language-selector-gnome gnome-software
";

const STARTS: [&str; 14] = [
    "systemd",
    "linux-image",
    "linux-generic",
    "linux-base",
    "kernel-core",
    "kernel-modules",
    "grub",
    "shim-",
    "task-",
    "mint-meta-",
    "ubuntu-desktop",
    "pantheon-session",
    "elementary-desktop",
    "deepin-desktop",
];

/// Whether the system or the desktop needs this package.
pub(super) fn is_needed(package: &str) -> bool {
    let name = package.split(':').next().unwrap_or(package).to_lowercase();
    NAMES.split_whitespace().any(|n| n == name) || STARTS.iter().any(|s| name.starts_with(s))
}

/// What other programs on Windows use, or Windows itself does.
const SHARED: [&str; 19] = [
    "microsoft visual c++",
    "microsoft .net",
    "microsoft windows desktop runtime",
    "microsoft asp.net core",
    "microsoft system clr",
    "microsoft edge",
    "microsoft gameinput",
    "microsoft update health",
    "windows software development kit",
    "windows subsystem for linux",
    "windows driver",
    "update for",
    "security update",
    "vulkan run time",
    "openal",
    "nvidia graphics",
    "amd chipset",
    "amd software",
    "intel(r) graphics",
];

pub(super) fn is_shared(name: &str) -> bool {
    let name = name.to_lowercase();
    SHARED.iter().any(|s| name.starts_with(s))
        || ["webview2", "driver", "redistributable", "chipset"].iter().any(|w| name.contains(w))
}
