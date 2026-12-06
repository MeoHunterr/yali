#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

APP_ID="io.github.meohunterr.yali"
PACKAGING_DIR="${REPO_ROOT}/packaging/linux"
APPDIR="${REPO_ROOT}/target/appimage/AppDir"
DIST_DIR="${REPO_ROOT}/dist"
OUTPUT_APPIMAGE="${DIST_DIR}/Yali-x86_64.AppImage"
OUTPUT_SHA256="${OUTPUT_APPIMAGE}.sha256"

CACHE_DIR="${APPIMAGETOOL_CACHE_DIR:-${REPO_ROOT}/target/tools}"
APPIMAGETOOL_VERSION="1.9.1"
APPIMAGETOOL_BIN="${CACHE_DIR}/appimagetool-${APPIMAGETOOL_VERSION}-x86_64.AppImage"
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/${APPIMAGETOOL_VERSION}/appimagetool-x86_64.AppImage"
APPIMAGETOOL_SHA256="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"

SKIP_BUILD=0
for arg in "$@"; do
  case "${arg}" in
    --skip-build) SKIP_BUILD=1 ;;
    *)
      echo "Usage: $0 [--skip-build]" >&2
      exit 2
      ;;
  esac
done

cd "${REPO_ROOT}"
if [[ "${SKIP_BUILD}" -eq 0 ]]; then
  cargo build --profile dist -p yali
elif [[ ! -x "${REPO_ROOT}/target/dist/yali" ]]; then
  echo "error: --skip-build specified but ${REPO_ROOT}/target/dist/yali is missing" >&2
  exit 1
fi

rm -rf "${APPDIR}"
mkdir -p \
  "${APPDIR}/usr/bin" \
  "${APPDIR}/usr/share/applications" \
  "${APPDIR}/usr/share/icons/hicolor/scalable/apps" \
  "${APPDIR}/usr/share/metainfo" \
  "${DIST_DIR}"

# Do not bundle libvulkan, libwayland, libGL, libEGL, or Mesa/NVIDIA drivers into AppDir:
# iced/wgpu loads the host's native GPU and compositor stack via dlopen, which must stay
# host-provided to work across Bazzite, SteamOS, Fedora, Arch, and Ubuntu.
install -m 0755 "${REPO_ROOT}/target/dist/yali" "${APPDIR}/usr/bin/yali"
install -m 0755 "${PACKAGING_DIR}/AppRun" "${APPDIR}/AppRun"

install -m 0644 "${PACKAGING_DIR}/${APP_ID}.desktop" "${APPDIR}/${APP_ID}.desktop"
install -m 0644 "${PACKAGING_DIR}/${APP_ID}.desktop" "${APPDIR}/usr/share/applications/${APP_ID}.desktop"

install -m 0644 "${PACKAGING_DIR}/${APP_ID}.svg" "${APPDIR}/${APP_ID}.svg"
install -m 0644 "${PACKAGING_DIR}/${APP_ID}.svg" "${APPDIR}/usr/share/icons/hicolor/scalable/apps/${APP_ID}.svg"

render_png() {
  local size="$1"
  local output="$2"
  if command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert -w "${size}" -h "${size}" "${PACKAGING_DIR}/${APP_ID}.svg" -o "${output}"
  elif command -v magick >/dev/null 2>&1; then
    magick -background none "${PACKAGING_DIR}/${APP_ID}.svg" -resize "${size}x${size}" "PNG32:${output}"
  elif command -v convert >/dev/null 2>&1; then
    convert -background none "${PACKAGING_DIR}/${APP_ID}.svg" -resize "${size}x${size}" "PNG32:${output}"
  else
    return 1
  fi
}

if [[ -f "${PACKAGING_DIR}/icons/256x256/${APP_ID}.png" ]]; then
  install -m 0644 "${PACKAGING_DIR}/icons/256x256/${APP_ID}.png" "${APPDIR}/${APP_ID}.png"
  install -m 0644 "${PACKAGING_DIR}/icons/256x256/${APP_ID}.png" "${APPDIR}/.DirIcon"
  for size in 48 128 256; do
    mkdir -p "${APPDIR}/usr/share/icons/hicolor/${size}x${size}/apps"
    install -m 0644 "${PACKAGING_DIR}/icons/${size}x${size}/${APP_ID}.png" "${APPDIR}/usr/share/icons/hicolor/${size}x${size}/apps/${APP_ID}.png"
  done
elif render_png 256 "${APPDIR}/${APP_ID}.png"; then
  for size in 48 128 256; do
    mkdir -p "${APPDIR}/usr/share/icons/hicolor/${size}x${size}/apps"
    if [[ "${size}" -eq 256 ]]; then
      install -m 0644 "${APPDIR}/${APP_ID}.png" "${APPDIR}/usr/share/icons/hicolor/256x256/apps/${APP_ID}.png"
    else
      render_png "${size}" "${APPDIR}/usr/share/icons/hicolor/${size}x${size}/apps/${APP_ID}.png"
    fi
  done
  install -m 0644 "${APPDIR}/${APP_ID}.png" "${APPDIR}/.DirIcon"
else
  install -m 0644 "${PACKAGING_DIR}/${APP_ID}.svg" "${APPDIR}/.DirIcon"
fi

install -m 0644 "${PACKAGING_DIR}/${APP_ID}.metainfo.xml" "${APPDIR}/usr/share/metainfo/${APP_ID}.metainfo.xml"

if command -v appstreamcli >/dev/null 2>&1; then
  appstreamcli validate --no-net "${APPDIR}/usr/share/metainfo/${APP_ID}.metainfo.xml"
fi

verify_appimagetool() {
  local target_file="$1"
  printf '%s  %s\n' "${APPIMAGETOOL_SHA256}" "${target_file}" | sha256sum -c - >/dev/null
}

if [[ ! -f "${APPIMAGETOOL_BIN}" ]] || ! verify_appimagetool "${APPIMAGETOOL_BIN}"; then
  mkdir -p "${CACHE_DIR}"
  tmp_tool="$(mktemp "${CACHE_DIR}/appimagetool-${APPIMAGETOOL_VERSION}.XXXXXX")"
  trap 'rm -f "${tmp_tool}"' EXIT
  curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "${tmp_tool}" "${APPIMAGETOOL_URL}"
  verify_appimagetool "${tmp_tool}"
  chmod 0755 "${tmp_tool}"
  mv "${tmp_tool}" "${APPIMAGETOOL_BIN}"
  trap - EXIT
fi

verify_appimagetool "${APPIMAGETOOL_BIN}"
chmod 0755 "${APPIMAGETOOL_BIN}"

# Skip appimagetool's online appstreamcli check so offline/private-repo builds stay deterministic.
ARCH=x86_64 "${APPIMAGETOOL_BIN}" --appimage-extract-and-run --no-appstream "${APPDIR}" "${OUTPUT_APPIMAGE}"
chmod 0755 "${OUTPUT_APPIMAGE}"

(
  cd "${DIST_DIR}"
  sha256sum "$(basename "${OUTPUT_APPIMAGE}")" > "$(basename "${OUTPUT_SHA256}")"
)

echo "Built ${OUTPUT_APPIMAGE}"
cat "${OUTPUT_SHA256}"
