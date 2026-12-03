#!/bin/sh
# Get a Linux machine ready to use an FX2 logic analyser with webla in Chrome.
#
#   curl -fsSLO https://raw.githubusercontent.com/Akkshar/webla/main/tools/linux-setup.sh
#   sh linux-setup.sh
#
# 1. A udev rule that lets the logged-in user open the analyser (by default
#    only root may). TAG+="uaccess" grants it to whoever sits at the machine.
# 2. sigrok's fx2lafw firmware, copied to ~/webla-firmware/ so the browser's
#    file picker can reach it (the hosted site does not serve the firmware).
# 3. Chromium from the Snap Store: connects its raw-usb interface.
set -eu

die() { printf 'linux-setup.sh: %s\n' "$*" >&2; exit 1; }
[ "$(uname -s)" = Linux ] || die "this is for Linux"

rules=/etc/udev/rules.d/60-webla.rules
echo "Writing $rules"
sudo tee $rules >/dev/null <<'EOF'
# webla: FX2 logic analysers (Saleae Logic clones, sigrok FX2 8ch) for the logged-in user
SUBSYSTEM=="usb", ATTRS{idVendor}=="0925", ATTRS{idProduct}=="3881", TAG+="uaccess"
SUBSYSTEM=="usb", ATTRS{idVendor}=="1d50", ATTRS{idProduct}=="608c", TAG+="uaccess"
EOF
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=usb

fwdir=/usr/share/sigrok-firmware
if [ ! -f $fwdir/fx2lafw-saleae-logic.fw ]; then
  if command -v apt-get >/dev/null; then
    sudo apt-get install -y sigrok-firmware-fx2lafw
  elif command -v dnf >/dev/null; then
    sudo dnf install -y sigrok-firmware-fx2lafw
  elif command -v pacman >/dev/null; then
    sudo pacman -S --needed --noconfirm sigrok-firmware-fx2lafw
  else
    die "install your distribution's sigrok-firmware-fx2lafw package, then run this again"
  fi
fi
mkdir -p "$HOME/webla-firmware"
cp $fwdir/fx2lafw-saleae-logic.fw $fwdir/fx2lafw-sigrok-fx2-8ch.fw "$HOME/webla-firmware/"
echo "Firmware copied to $HOME/webla-firmware/"

if command -v snap >/dev/null && snap list chromium >/dev/null 2>&1; then
  echo "Chromium is a snap: connecting its raw-usb interface"
  sudo snap connect chromium:raw-usb
fi

browser=""
for b in google-chrome-stable google-chrome chromium chromium-browser microsoft-edge brave-browser; do
  command -v $b >/dev/null && { browser=$b; break; }
done
[ -n "$browser" ] || echo "No Chromium-based browser found. WebUSB needs Chrome, Chromium, Edge or Brave (Firefox has no WebUSB)."

cat <<EOF

Done. Now:
  1. Unplug the analyser and plug it back in, so the new rule applies.
  2. Open https://akkshar.github.io/webla/ in ${browser:-Chrome} and press Connect analyser.
  3. When it asks for firmware, choose $HOME/webla-firmware/fx2lafw-saleae-logic.fw.
EOF
