#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_VERSION="${1:-0.2.1}"
EMBED_VBCABLE="${EMBED_VBCABLE:-1}"
DACLOCK_BIN="${ROOT_DIR}/target/x86_64-pc-windows-msvc/release/daclock.exe"
VBCABLE_ZIP="${VBCABLE_ZIP_PATH:-${ROOT_DIR}/../bitaria/dist/vendor-cache/VBCABLE_Driver_Pack45.zip}"
STAGE_DIR="${ROOT_DIR}/dist/installer-stage"
RELEASE_DIR="${ROOT_DIR}/dist/release"
if [[ "${EMBED_VBCABLE}" == "1" ]]; then
  OUT_EXE="${RELEASE_DIR}/DacLock-${APP_VERSION}-windows-x64-setup.exe"
else
  OUT_EXE="${RELEASE_DIR}/DacLock-${APP_VERSION}-windows-x64-setup-lite.exe"
fi

if [[ ! -f "${DACLOCK_BIN}" ]]; then
  "${ROOT_DIR}/scripts/build-windows.sh"
fi

rm -rf "${STAGE_DIR}"
mkdir -p "${STAGE_DIR}" "${RELEASE_DIR}"
cp -f "${DACLOCK_BIN}" "${STAGE_DIR}/daclock.exe"
cp -f "${ROOT_DIR}/LICENSE" "${STAGE_DIR}/LICENSE"

if [[ "${EMBED_VBCABLE}" == "1" ]]; then
  if [[ ! -f "${VBCABLE_ZIP}" ]]; then
    VBCABLE_ZIP="${ROOT_DIR}/dist/vendor-cache/VBCABLE_Driver_Pack45.zip"
    mkdir -p "$(dirname "${VBCABLE_ZIP}")"
    curl -fSL -C - --max-time 120 -o "${VBCABLE_ZIP}" \
      "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip"
  fi
  mkdir -p "${STAGE_DIR}/drivers/vbcable"
  unzip -oq "${VBCABLE_ZIP}" -d "${STAGE_DIR}/drivers/vbcable"
fi

makensis \
  -DAPP_VERSION="${APP_VERSION}" \
  -DEMBED_VBCABLE="${EMBED_VBCABLE}" \
  -DSTAGE_DIR="${STAGE_DIR}" \
  -DOUT_FILE="${OUT_EXE}" \
  -DICON_PATH="${ROOT_DIR}/assets/daclock.ico" \
  "${ROOT_DIR}/installer/windows/daclock.nsi"

ls -lh "${OUT_EXE}"
