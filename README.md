# Hello Ginger

A small Actix web server, built into a Ginger disk and booted in QEMU with Secure Boot enforced
and a virtual TPM, so the appraiser checks the guest's IMA log against a quote the TPM signed.
It listens on port 8080 and serves:

| Path | Response |
|---|---|
| `GET /` | `Hello world!` |
| `GET /hey` | `Hey there!` |
| `GET /file` | `/etc/hello.html`, rendered from `ginger/html/hello.html` at build time |
| `POST /echo` | the request body |

## Prerequisites

- Rust with the musl target: `rustup target add x86_64-unknown-linux-musl`.
- A linker that supports `--package-metadata`: GNU ld 2.39 or later, lld 15 or later, or mold.
- `gingervm`, with a toolchain installed (`sudo gingervm toolchain install`), logged in to the
  console (`gingervm login`).
- QEMU, OVMF (`/usr/share/OVMF/OVMF_CODE_4M.secboot.fd`), `swtpm`, `qemu-nbd` and `bridge-utils`.
- An organization, an image and a server in the console. Create the image and server once:

  ```shell
  gingervm image create --org <org-id> --name hello-ginger
  gingervm server create --org <org-id> --name hello-ginger --ipv4 192.168.42.100
  ```

The steps below use these shell variables:

```shell
ORG=<org-id>
IMAGE=<image-id>
SERVER=<server-id>
```

## Building

The disk builds read relative paths, so run them from `ginger/`. Each `gingervm` build command
writes disks and needs root. The commands that only talk to the console do not.

### 1. Build the binary

```shell
cargo build --release --target x86_64-unknown-linux-musl
```

`build.rs` stamps the binary with an ELF package note holding its name and version, using
`build/ginger_build.rs`, a copy of the `ginger-build` crate from the ginger repository. The image
config reads both from that note (`{ auto: note }`), and the build fails without it.

The version comes from git:

- `0.1.0` on a clean commit tagged `0.1.0` or `v0.1.0`;
- otherwise `0.1.0-<12-char commit>`;
- with `+dirty` added when the working tree has changes.

To build outside a git clone, set the version yourself with
`GINGER_BUILD_VERSION_OVERRIDE=<version>`. To check it:

```shell
readelf -n target/x86_64-unknown-linux-musl/release/hello-ginger
```

### 2. Create the image version

```shell
cd ginger
sudo gingervm image version create --org "$ORG" --image "$IMAGE" \
    --config image.yaml --name <version-name> --vars vars.json --git-commit
```

This writes `../target/disk_image.raw` and publishes the image version. It prints the version's
ID; keep it:

```shell
VERSION=<image-version-id>
```

### 3. Create the server deployment

The deployment names the attestation key its TPM quotes with, so provision that key first. The
VM's TPM is `swtpm` serving the state directory `../target/tpm`, and the key lives in that
directory's saved state:

```shell
gingervm tpm provision-ak --tpm-state ../target/tpm --output ak.pem
```

Run it without `sudo`: a state directory owned by root can't be served by the `swtpm` that
`launch.sh` starts as you. The VM must be off, since `swtpm` locks the directory. Provision once
and keep `ak.pem` (it is ignored by git). Provision again only if you delete `../target/tpm`, and
then build a new deployment, because the old one names the old key.

```shell
sudo gingervm server deployment create --org "$ORG" --server "$SERVER" \
    --config deployment.yaml --version "$VERSION" --vars vars.json \
    --with-rootfs ../target/disk_image.raw --tpm-ak ak.pem --git-commit
```

`--tpm-ak` turns on TPM appraisal: the appraiser then requires a quote signed by that key with
every IMA log, and checks that the log replays into the PCR 10 the TPM signed.

`--with-rootfs` copies the image disk's ESP and root filesystem onto the deployment disk, so
`../target/disk_deployment.raw` is a whole bootable system and the image disk is not booted.
dm-verity protects the root filesystem, and the deployment signs its own kernel. It prints the
deployment's ID; keep it:

```shell
DEPLOYMENT=<deployment-id>
```

`--git-commit` on steps 2 and 3 records this repository's commit, so an auditor can trace a disk
back to the change that produced it. Leave it off if you don't want that.

### 4. Build the UEFI variable store

```shell
gingervm image version nvram --deployment "$DEPLOYMENT" --server "$SERVER" \
    --format ovmf --output UEFI_VARS.fd
```

This enrolls the deployment's certificate in `db`, so firmware boots only the kernel this
deployment signed. Use `--deployment`, not `--id <version>`: the deployment re-signed the kernel,
so the version's certificate does not match it. Run it without `sudo` so the file stays
writable by QEMU. Rebuild the store after every new deployment.

### 5. Create the data disk

```shell
sudo gingervm data-disk create --config data.yaml
```

This writes `../target/disk_data.raw`, which is mounted at `/var`. It only needs creating once.
Rebuild it to start from an empty `/var`.

The disks are written as root, so give them back to yourself before QEMU opens them:

```shell
sudo chown "$USER" ../target/disk_*.raw
```

## Running

Set up the bridge and taps once per boot of the host. Edit `eth_internet` in `setup.sh` to name
your host's internet-facing interface first:

```shell
sudo sh setup.sh
```

Then boot:

```shell
sh launch.sh
```

`launch.sh` starts `swtpm` on `../target/tpm` in the background and attaches it to the guest as
its TPM, so that directory must hold the key from step 3.

The guest comes up at `192.168.42.100` (see `init.yaml`):

```shell
curl http://192.168.42.100:8080/
```

`launch.sh` refuses to start without `UEFI_VARS.fd`, and warns if the store is not the 528 KiB
the 4MB OVMF build expects. Firmware ignores a store of the wrong size, and the guest then boots
with Secure Boot doing nothing.

## Looking inside the disks

```shell
sudo bash mount.sh     # deployment disk at /mnt (read-only), its ESP at /mnt/boot/efi, data at /mnt/var
sudo bash unmount.sh
```

Mounting the root filesystem read-write would change blocks dm-verity checks, and the disk would
no longer boot.
