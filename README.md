# Hello Ginger

A small Actix web server, built into a Ginger disk and booted in QEMU with Secure Boot enforced
and a virtual TPM, so the appraiser checks the guest's IMA log against a quote the TPM signed. It can
also [run on AWS](#running-on-aws). It listens on port 8080 and serves:

| Path | Response |
|---|---|
| `GET /` | `Hello world!` |
| `GET /hey` | `Hey there!` |
| `GET /file` | `/etc/hello.html`, rendered from `ginger/html/hello.html` at build time |
| `POST /echo` | the request body |

## Prerequisites

See <https://www.gingercybersecurity.com/setup-dev.html> for setting up a development machine.

The instructions below assume the image and server have already been created, and that these
shell variables are set:

```shell
org_id=<organization-id>
image_id=<image-id>
server_id=<server-id>
```

## Building

The disk builds read relative paths, so run them from `ginger/`. Each `gingervm` build command
writes disks and needs root. Run those as `sudo env HOME="$HOME" gingervm ...`, so `gingervm`
finds your console credentials and build toolchain under your home directory rather than root's.
The commands that only talk to the console don't need `sudo`.

### 1. Build the binary

```shell
cargo build --release --target x86_64-unknown-linux-musl
```

`build.rs` stamps the binary with an ELF package note holding its name and version. The image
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
sudo env HOME="$HOME" gingervm image version create --org "$org_id" --image "$image_id" \
    --config image.yaml --name <version-name> --vars vars.json --git-commit
```

This writes `../target/disk_image.raw` and publishes the image version. It prints the version's
ID; keep it:

```shell
image_version_id=<image-version-id>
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
sudo env HOME="$HOME" gingervm server deployment create --org "$org_id" --server "$server_id" \
    --config deployment.yaml --version "$image_version_id" --vars vars.json \
    --with-rootfs ../target/disk_image.raw --tpm-ak ak.pem --git-commit
```

`--tpm-ak` turns on TPM appraisal: the appraiser then requires a quote signed by that key with
every IMA log, and checks that the log replays into the PCR 10 the TPM signed.

`--with-rootfs` copies the image disk's ESP and root filesystem onto the deployment disk, so
`../target/disk_deployment.raw` is a whole bootable system and the image disk is not booted.
dm-verity protects the root filesystem, and the deployment signs its own kernel. It prints the
deployment's ID; keep it:

```shell
server_deployment_id=<server-deployment-id>
```

`--git-commit` on steps 2 and 3 records this repository's commit, so an auditor can trace a disk
back to the change that produced it. Leave it off if you don't want that.

### 4. Build the UEFI variable store

```shell
gingervm image version nvram --deployment "$server_deployment_id" --server "$server_id" \
    --format ovmf --output UEFI_VARS.fd
```

This enrolls the deployment's certificate in `db`, so firmware boots only the kernel this
deployment signed. Use `--deployment`, not `--id <version>`: the deployment re-signed the kernel,
so the version's certificate does not match it. Run it without `sudo` so the file stays
writable by QEMU. Rebuild the store after every new deployment.

### 5. Create the data disk

```shell
sudo env HOME="$HOME" gingervm data-disk create --config data.yaml --vars vars.json
```

This writes `../target/disk_data.raw`, which is mounted at `/var`. It only needs creating once.
Rebuild it to start from an empty `/var`.

The disks are written as root, so give them back to yourself before QEMU opens them:

```shell
sudo chown "$USER" ../target/disk_*.raw
```

## Running in QEMU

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

## Running on AWS

The same image version can run on EC2. The deployment becomes an AMI, and `/var` is an EBS volume.
Nothing in the configuration files is specific to an AWS account.

Run these steps on an EC2 instance, so `gingervm` can attach the volume to it, and from `ginger/`.
Do steps 1 and 2 of [Building](#building) first. The variable store isn't needed: the AMI holds its
own.

### 1. Set the AWS environment

```shell
export AWS_PROFILE=<profile>
export AWS_REGION=<region>
aws sso login   # if the profile signs in with SSO
```

`AWS_PROFILE` names the credentials in `~/.aws/config` to use. `sudo` drops these variables, so the
commands below pass them through.

Besides launching the stack in step 4, the credentials need these permissions:

- **AMI:** `ebs:StartSnapshot`, `ebs:PutSnapshotBlock`, `ebs:CompleteSnapshot`,
  `ec2:RegisterImage`, `ec2:CreateTags`, `ec2:DescribeImages` and `ec2:DescribeSnapshots`
- **Data volume:** `ec2:CreateVolume`, `ec2:AttachVolume`, `ec2:DetachVolume` and
  `ec2:DescribeVolumes`

### 2. Create the server deployment as an AMI

```shell
sudo env HOME="$HOME" AWS_PROFILE="$AWS_PROFILE" AWS_REGION="$AWS_REGION" \
    gingervm server deployment create --org "$org_id" --server "$server_id" \
    --config deployment.yaml --version "$image_version_id" --env aws --vars vars_aws.json \
    --with-rootfs ../target/disk_image.raw --git-commit
```

`--env aws` selects the AMI, and `vars_aws.json` has the guest get its address from DHCP. There is
no `--tpm-ak`, because that key belongs to the QEMU guest's TPM.

It prints the AMI's ID, then the deployment's. Keep the first:

```shell
ami_id=<ami-id>
```

The AMI is tagged with `ginger_server_id` and `ginger_deployment_id`, so a running instance can be
traced to its deployment in the console.

### 3. Create the data volume

Create the volume in the availability zone of the instance you are building on:

```shell
export DATA_VOLUME_ID=$(aws ec2 create-volume --size 1 --volume-type gp3 \
    --availability-zone <availability-zone> --query VolumeId --output text \
    --tag-specifications 'ResourceType=volume,Tags=[{Key=Name,Value=hello-ginger-data}]')
aws ec2 wait volume-available --volume-ids "$DATA_VOLUME_ID"
```

Then write the data disk onto it. `envsubst` fills in the volume ID in `data.yaml`:

```shell
envsubst < data.yaml | sudo env HOME="$HOME" AWS_PROFILE="$AWS_PROFILE" AWS_REGION="$AWS_REGION" \
    gingervm data-disk create --config /dev/stdin --env aws --vars vars_aws.json
```

This only needs doing once. Doing it again erases `/var`.

### 4. Launch the instance

The subnet must be public, and in the same availability zone as the volume:

```shell
aws cloudformation deploy --stack-name hello-ginger --template-file stack.yaml \
    --parameter-overrides AmiId="$ami_id" DataVolumeId="$DATA_VOLUME_ID" \
        VpcId=<vpc-id> SubnetId=<subnet-id> AllowedCidr=<your-ip>/32
```

Only `AllowedCidr` can reach the web server. Print its URL with:

```shell
aws cloudformation describe-stacks --stack-name hello-ginger \
    --query 'Stacks[0].Outputs' --output table
```

### Launching a new AMI

The data volume outlives the instance, but can only be attached to one at a time. Delete the stack,
then repeat step 4 with the new AMI:

```shell
aws cloudformation delete-stack --stack-name hello-ginger
aws cloudformation wait stack-delete-complete --stack-name hello-ginger
```

## Looking inside the disks

```shell
sudo bash mount.sh     # deployment disk at /mnt (read-only), its ESP at /mnt/boot/efi, data at /mnt/var
sudo bash unmount.sh
```

Mounting the root filesystem read-write would change blocks dm-verity checks, and the disk would
no longer boot.
