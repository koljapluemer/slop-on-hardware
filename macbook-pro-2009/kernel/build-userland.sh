#!/usr/bin/env bash
# Static busybox, wpa_supplicant and curl for the Mac, built against musl in an Alpine container
# (the host's busybox has no ntpd; glibc can't do DNS in a static binary without NSS files).
#
#   kernel/build-userland.sh     writes out/userland/{busybox,wpa_supplicant,curl}
# curl is there for Syncthing's API over HTTPS: Alpine's busybox wget hands TLS to an ssl_client
# program that isn't static.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$here/out/userland
alpine=alpine:3.25
wpa=wpa_supplicant-2.11
wpa_sha256=912ea06f74e30a8e36fbb68064d6cdff218d8d591db0fc5d75dee6c81ac7fc0a
curl=curl-8.23.0   # signature checked against Daniel Stenberg's key when pinned
curl_sha256=8dadd7d2536a314f982ad05a651b713f426bf7d02cc2c76cffb9796f2218e6c5
mkdir -p "$out"

[ -f "$here/out/$wpa.tar.gz" ] || curl -fL --connect-timeout 15 -o "$here/out/$wpa.tar.gz" "https://w1.fi/releases/$wpa.tar.gz"
echo "$wpa_sha256  $here/out/$wpa.tar.gz" | sha256sum -c --quiet
[ -f "$here/out/$curl.tar.xz" ] || curl -fL --connect-timeout 15 -o "$here/out/$curl.tar.xz" "https://curl.se/download/$curl.tar.xz"
echo "$curl_sha256  $here/out/$curl.tar.xz" | sha256sum -c --quiet

# WPA2-personal over nl80211 (WPA3/SAE needs EC crypto the internal library lacks), internal crypto, no D-Bus;
# the control socket and SAVE_CONFIG are how notes' settings page adds networks
docker run --rm -i -v "$here/out:/out" -e wpa="$wpa" -e curl="$curl" -e uid="$(id -u):$(id -g)" "$alpine" sh -euc '
apk add -q busybox-static build-base linux-headers libnl3-dev libnl3-static openssl-dev openssl-libs-static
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
CONFIG_NO_RANDOM_POOL=y
CONFIG_GETRANDOM=y
EOF
make -s -j"$(nproc)" LDFLAGS=-static wpa_supplicant >/dev/null
strip wpa_supplicant
cp wpa_supplicant /out/userland/wpa_supplicant
# curl: HTTP(S) only
tar -xJf /out/$curl.tar.xz -C /tmp
cd /tmp/$curl
./configure -q --disable-shared --enable-static --with-openssl --without-libpsl --without-zlib \
    --without-brotli --without-zstd --without-nghttp2 --without-libidn2 --disable-ldap \
    --disable-docs --disable-manual --disable-dict --disable-file --disable-ftp --disable-gopher \
    --disable-imap --disable-mqtt --disable-pop3 --disable-rtsp --disable-smtp \
    --disable-telnet --disable-tftp --disable-ipfs --disable-websockets >/dev/null
make -s -j"$(nproc)" LDFLAGS="-static -all-static" >/dev/null
strip src/curl
cp src/curl /out/userland/curl
chown -R "$uid" /out/userland
'
file "$out"/* | sed "s|$out/||"
