#!/bin/sh
# Builds the phone release tarball: LijnCtrl-Linux-<version>-aarch64-alpine.tar.gz
# (lijnctrl, icon, desktop entry, install.sh).
set -eu
cd "$(dirname "$0")/.."
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sh scripts/build-phone.sh --release
R=target/release-pkg/LijnCtrl-Linux-$V-aarch64-alpine
rm -rf "$R"; mkdir -p "$R"
cp target/aarch64-unknown-linux-musl/release/lijnctrl "$R/"
cp data/com.vknxworks.LijnCtrl.desktop data/com.vknxworks.LijnCtrl.metainfo.xml data/icons/com.vknxworks.LijnCtrl.png LICENSE "$R/"
cat > "$R/install.sh" <<'INST'
#!/bin/sh
# Installs LijnCtrl for the current user (no root). Run on the phone:  sh install.sh
# Needs: gtk4.0 libadwaita libshumate gnome-keyring geoclue
#   sudo apk add gtk4.0 libadwaita libshumate gnome-keyring geoclue
set -eu
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
install -m 755 lijnctrl ~/.local/bin/
sed "s#^Exec=lijnctrl#Exec=$HOME/.local/bin/lijnctrl#" com.vknxworks.LijnCtrl.desktop > ~/.local/share/applications/com.vknxworks.LijnCtrl.desktop
install -m 644 com.vknxworks.LijnCtrl.png ~/.local/share/icons/hicolor/256x256/apps/
pkill -x lijnctrl 2>/dev/null || true
echo "LijnCtrl installed. Open it from the app grid."
INST
chmod +x "$R/install.sh"
tar -czf "$R.tar.gz" -C target/release-pkg "$(basename "$R")"
sha256sum "$R.tar.gz" | sed 's# .*/#  #' > "$R.tar.gz.sha256"
echo "$R.tar.gz"
