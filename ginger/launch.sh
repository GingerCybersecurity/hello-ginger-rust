#!/bin/sh

IMAGE_DISK=../target/disk_image.raw
DEPLOYMENT_DISK=../target/disk_deployment.raw
DATA_DISK=../target/disk_data.raw
# The '.secboot' build, not the plain one: plain OVMF reports Secure Boot as enabled and then loads
# anything, so a store that enrolled nothing would still look like it worked.
OVMF_CODE=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd
# The variable store holding this image version's certificate in 'db', built with:
#   gingervm image version nvram --id <image-version-oid> --format ovmf --output UEFI_VARS.fd
# Firmware writes to it, so it is opened read-write and keeps its state between runs.
OVMF_VARS=UEFI_VARS.fd

if [ ! -f "${OVMF_VARS}" ]; then
  echo "no variable store at ${OVMF_VARS}; build one with:" >&2
  echo "  gingervm image version nvram --id <image-version-oid> --format ovmf --output ${OVMF_VARS}" >&2
  exit 1
fi

# The store has to be the size the firmware build expects (528 KiB for the 4MB OVMF builds, which is
# what nvram writes by default). A mismatched store is not read at all, and the VM then boots with
# Secure Boot doing nothing rather than failing outright.
VARS_SIZE=$(wc -c < "${OVMF_VARS}")
if [ "${VARS_SIZE}" -ne 540672 ]; then
  echo "warning: ${OVMF_VARS} is ${VARS_SIZE} bytes, not the 540672 (528 KiB) ${OVMF_CODE} expects;" >&2
  echo "         firmware will ignore it and Secure Boot will not be enforced" >&2
fi

swtpm socket --tpm2 \
  --tpmstate dir=../target/tpm \
  --ctrl type=unixio,path=../target/tpm/swtpm-sock \
  --log file=../target/tpm/swtpm.log,level=20 &

# q35 with SMM, plus the secure pflash property: without them the guest can rewrite the variable
# store, and a store anything can edit enforces nothing.
qemu-system-x86_64 \
  -cpu max \
  -m 256 \
  -machine q35,smm=on \
  -global driver=cfi.pflash01,property=secure,value=on \
  -nographic \
  -netdev tap,id=ginger,ifname=tap2,script=no,downscript=no \
  -device virtio-net-pci,netdev=ginger,mac=50:54:00:00:00:66 \
  -chardev socket,id=chrtpm,path=../target/tpm/swtpm-sock \
  -tpmdev emulator,id=tpm0,chardev=chrtpm \
  -device tpm-tis,tpmdev=tpm0 \
  -drive if=virtio,format=raw,file="${DEPLOYMENT_DISK}" \
  -drive if=virtio,format=raw,file="${DATA_DISK}" \
  -drive if=pflash,format=raw,unit=0,file="${OVMF_CODE}",readonly=on \
  -drive if=pflash,format=raw,unit=1,file="${OVMF_VARS}"

# Options for the TPM
#  -chardev socket,id=chrtpm,path=../target/tpm/swtpm-sock \
#  -tpmdev emulator,id=tpm0,chardev=chrtpm \
#  -device tpm-tis,tpmdev=tpm0 \
