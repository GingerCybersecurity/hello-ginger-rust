#!/usr/bin/env bash
# Recreate PCR 4 by hand from the three events the firmware records
# when it launches our kernel.

# extend: new PCR = SHA-256(old PCR followed by the event digest).
# xxd -r -p turns the hex text into raw bytes, because the TPM hashes bytes.
extend() {
  echo -n "$1$2" | xxd -r -p | sha256sum | cut -d' ' -f1
}

# Event 1: EV_EFI_ACTION, the text the firmware logs before launching a boot option
event_string_hash=$(echo -n "Calling EFI Application from Boot Option" | sha256sum | cut -d' ' -f1)

# Event 2: EV_SEPARATOR, four zero bytes
event_separator_hash=$(echo -n "00000000" | xxd -r -p | sha256sum | cut -d' ' -f1)

# Event 3: EV_EFI_BOOT_SERVICES_APPLICATION, the Authenticode hash of our kernel.
# Placeholder: replace with the value from our build.
kernel_authenticode_hash="254f20362263e669dab8dd17a41dc5b105c6ab86de359b225d658352ecc3fc6d"

pcr4=$(printf '%064d' 0)        # every PCR starts as 32 zero bytes
echo "start:               $pcr4"

pcr4=$(extend "$pcr4" "$event_string_hash")
echo "after boot string:   $pcr4"

pcr4=$(extend "$pcr4" "$event_separator_hash")
echo "after separator:     $pcr4"

pcr4=$(extend "$pcr4" "$kernel_authenticode_hash")
echo "after kernel:        $pcr4"

echo "PCR 4 = $pcr4"
