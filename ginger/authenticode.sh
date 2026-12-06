#!/bin/bash
#
# Print the Authenticode digest of the unified kernel image on a Ginger disk's ESP.
#
# That digest is what firmware extends into PCR 4 (after the "Calling EFI Application from Boot
# Option" string and the 00000000 separator), and what gingervm stores on a deployment as
# ImaTpmData::boot_image_digest. So it is the number to compare when a TPM appraisal rejects PCR 4.
#
# Usage, from hello-ginger-rust/ginger:
#   sudo ./authenticode.sh                            # the deployment disk's ESP (the default)
#   sudo ./authenticode.sh ../target/disk_image.raw   # some other disk
#   ./authenticode.sh /path/to/BOOTX64.efi            # a PE file straight off disk, no root needed
#   sudo ./authenticode.sh --pcr4                     # also print the PCR 4 value it implies
#
# The script also prints the digest stored inside the image's own Authenticode signature and
# compares the two. They agree only if the computation is right AND the image has not been touched
# since it was signed, so a MISMATCH is worth reading twice: it means this disk will not boot under
# Secure Boot either.

set -euo pipefail

PCR4=0
TARGET=""
for arg in "$@"; do
    case "$arg" in
        --pcr4) PCR4=1 ;;
        -*)     echo "unknown option: $arg" >&2; exit 2 ;;
        *)      TARGET="$arg" ;;
    esac
done
: "${TARGET:=../target/disk_deployment.raw}"
EFI_PATH="EFI/BOOT/BOOTX64.efi"

cleanup() { :; }
trap 'cleanup' EXIT

if [ ! -e "$TARGET" ]; then
    echo "no such file: $TARGET" >&2
    exit 1
fi

# A PE image is used as-is; anything else is treated as a disk whose first partition is the ESP.
if [ "$(head -c2 "$TARGET" | od -An -tx1 | tr -d ' \n')" = "4d5a" ]; then
    IMAGE="$TARGET"
else
    [ "$(id -u)" -eq 0 ] || { echo "reading a disk needs root: re-run with sudo" >&2; exit 1; }
    command -v qemu-nbd >/dev/null || { echo "qemu-nbd not installed" >&2; exit 1; }
    modprobe nbd max_part=16 2>/dev/null || true

    # A free nbd device reports size 0. Picking one rather than hard-coding nbd4 keeps this usable
    # while mount.sh has the same disk attached.
    NBD=""
    for d in /dev/nbd*; do
        [ -b "$d" ] || continue
        [ "$(cat "/sys/class/block/$(basename "$d")/size" 2>/dev/null || echo 1)" = "0" ] && { NBD="$d"; break; }
    done
    [ -n "$NBD" ] || { echo "no free nbd device" >&2; exit 1; }

    MNT="$(mktemp -d)"
    IMAGE="$(mktemp)"
    cleanup() {
        mountpoint -q "$MNT" && umount "$MNT" || true
        qemu-nbd --disconnect "$NBD" >/dev/null 2>&1 || true
        rmdir "$MNT" 2>/dev/null || true
        rm -f "$IMAGE"
    }

    qemu-nbd --read-only -f raw --connect "$NBD" "$TARGET"
    udevadm settle 2>/dev/null || sleep 1
    mount -o ro "${NBD}p1" "$MNT"
    [ -f "$MNT/$EFI_PATH" ] || { echo "no $EFI_PATH on the ESP of $TARGET" >&2; exit 1; }
    cat "$MNT/$EFI_PATH" > "$IMAGE"          # copy it out so the disk is detached before hashing
    umount "$MNT"
    qemu-nbd --disconnect "$NBD" >/dev/null
    echo "image:   $TARGET :: /$EFI_PATH"
fi

python3 -I - "$IMAGE" "$PCR4" <<'PY'
import hashlib, struct, sys

data = open(sys.argv[1], "rb").read()
if data[:2] != b"MZ":
    sys.exit("not a PE image: no MZ magic")
pe = struct.unpack_from("<I", data, 0x3C)[0]
if data[pe:pe + 4] != b"PE\0\0":
    sys.exit("not a PE image: no PE signature")

coff = pe + 4
nsections, = struct.unpack_from("<H", data, coff + 2)
size_opt, = struct.unpack_from("<H", data, coff + 16)
opt = coff + 20
magic, = struct.unpack_from("<H", data, opt)
data_dir = opt + {0x20B: 112, 0x10B: 96}.get(magic) if magic in (0x20B, 0x10B) else sys.exit(
    f"unknown optional header magic {magic:#x}")

checksum = opt + 64                       # CheckSum: changes when the file does, so it is excluded
cert_entry = data_dir + 4 * 8             # data directory entry 4: the Certificate Table
cert_off, cert_size = struct.unpack_from("<II", data, cert_entry)
headers_end, = struct.unpack_from("<I", data, opt + 60)   # SizeOfHeaders

# The Authenticode digest covers the whole file except three things: the CheckSum field, the
# Certificate Table directory entry, and the attribute certificate table itself -- i.e. everything
# that the act of signing changes.
h = {"sha256": hashlib.sha256(), "sha384": hashlib.sha384()}
def feed(start, end):
    if end > start:
        for d in h.values():
            d.update(data[start:end])

feed(0, checksum)
feed(checksum + 4, cert_entry)
feed(cert_entry + 8, headers_end)

sections = sorted(
    (lambda s, p: (p, s))(*struct.unpack_from("<II", data, coff + 20 + size_opt + 40 * i + 16))
    for i in range(nsections))
hashed = headers_end
for ptr, size in sections:
    if size:
        feed(ptr, ptr + size)
        hashed += size
if len(data) > hashed:                    # trailing data, less the signature at the end of the file
    feed(hashed, len(data) - cert_size)

print(f"size:    {len(data)} bytes, {nsections} sections, headers {headers_end} bytes")
for alg in ("sha256", "sha384"):
    print(f"{alg}:  {h[alg].hexdigest()}")

# PCR 4 for a direct UKI boot, mirroring ginger_core::ma::ima::tpm::digest::calculate_direct_boot_pcr4:
# firmware extends the boot option action, then the separator that closes the pre-OS measurements of
# PCRs 0-7, then the application's Authenticode digest. It holds only because Ginger boots exactly
# one EFI application straight off the ESP -- no GRUB, no second-stage loader, no boot option that
# returns and is retried. Any of those extends more and the value moves.
if len(sys.argv) > 2 and sys.argv[2] == "1":
    print()
    for alg, width in (("sha256", 32), ("sha384", 48)):
        def hashed(data, alg=alg):
            return hashlib.new(alg, data).digest()
        pcr = b"\0" * width
        for measurement in (hashed(b"Calling EFI Application from Boot Option"),
                            hashed(bytes(4)),
                            h[alg].digest()):
            pcr = hashed(pcr + measurement)        # extend: H(current || measurement)
        print(f"pcr4 {alg}: {pcr.hex()}")

# Cross-check against the digest the signer put inside the PKCS#7, which is a DigestInfo: an
# AlgorithmIdentifier for the hash, then an OCTET STRING holding it.
if not cert_size:
    print("\nunsigned: no attribute certificate table to check against")
    sys.exit(0)
pkcs7 = data[cert_off + 8:cert_off + cert_size]        # past the WIN_CERTIFICATE header
patterns = {
    "sha256": bytes.fromhex("300d060960864801650304020105000420"),
    "sha384": bytes.fromhex("300d060960864801650304020205000430"),
    "sha1":   bytes.fromhex("300906052b0e03021a050414"),
}
for alg, prefix in patterns.items():
    i = pkcs7.find(prefix)
    if i < 0:
        continue
    n = {"sha1": 20, "sha256": 32, "sha384": 48}[alg]
    signed = pkcs7[i + len(prefix):i + len(prefix) + n].hex()
    ours = h[alg].hexdigest() if alg in h else None
    print(f"\nsigned {alg}: {signed}")
    print("verdict: " + ("MATCH" if ours == signed else f"MISMATCH (computed {ours})"))
    break
else:
    print("\nno DigestInfo found in the signature")
PY
