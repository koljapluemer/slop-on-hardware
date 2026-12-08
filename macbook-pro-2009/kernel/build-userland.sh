#!/usr/bin/env bash
# Static busybox and wpa_supplicant for the Mac, built against musl in an Alpine container
# (the host's busybox has no ntpd; glibc can't do DNS in a static binary without NSS files).
#
#   kernel/build-userland.sh     writes out/userland/{busybox,wpa_supplicant}
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$here/out/userland
alpine=alpine:3.25
wpa=wpa_supplicant-2.11
wpa_sha256=912ea06f74e30a8e36fbb68064d6cdff218d8d591db0fc5d75dee6c81ac7fc0a
mkdir -p "$out"

[ -f "$here/out/$wpa.tar.gz" ] || curl -fL --connect-timeout 15 -o "$here/out/$wpa.tar.gz" "https://w1.fi/releases/$wpa.tar.gz"
echo "$wpa_sha256  $here/out/$wpa.tar.gz" | sha256sum -c --quiet

# WPA2-personal over nl80211 (WPA3/SAE needs EC crypto the internal library lacks), internal crypto, no D-Bus, a control socket for wpa_cli later
docker run --rm -i -v "$here/out:/out" -e wpa="$wpa" -e uid="$(id -u):$(id -g)" "$alpine" sh -euc '
apk add -q busybox-static build-base linux-headers libnl3-dev libnl3-static
cp /bin/busybox.static /out/userland/busybox
tar -xzf /out/$wpa.tar.gz -C /tmp
cd /tmp/$wpa/wpa_supplicant
cat >.config <<EOF
CONFIG_DRIVER_NL80211=y
CONFIG_LIBNL32=y
CONFIG_TLS=internal
CONFIG_INTERNAL_LIBTOMMATH=y
CONFIG_CRYPTO=internal
CONFIG_CTRL_IFACE=y
CONFIG_BACKEND=file
CONFIG_NO_CONFIG_WRITE=y
CONFIG_NO_RANDOM_POOL=y
CONFIG_GETRANDOM=y
EOF
make -s -j"$(nproc)" LDFLAGS=-static wpa_supplicant >/dev/null
strip wpa_supplicant
cp wpa_supplicant /out/userland/wpa_supplicant
chown -R "$uid" /out/userland
'
file "$out"/* | sed "s|$out/||"
