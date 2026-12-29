# Getting started

Run one daemon instance on every Swarm node that may run services needing host
device access.

The daemon handles every labelled container on its node, not only Swarm tasks.
Outside Swarm you seldom need it:
[`docker run --device`](https://docs.docker.com/reference/cli/docker/container/run/)
and [`devices:` in Compose](https://docs.docker.com/reference/compose-file/services/)
work there.

The daemon needs host-level privileges: `privileged`, host cgroup namespace,
host PID namespace, host user namespace, the host Docker socket, `/sys` mounted
at `/host/sys`, and `/dev` mounted into the daemon container.

It negotiates the Docker API version with the engine once, so current
releases work, Docker Engine 29 included.

Swarm does not allow those runtime options directly on a service. So the image
has a second mode, `launch`: the Swarm service runs the image unprivileged, with
only the Docker socket, and the launcher creates the privileged daemon container
from the very image it runs itself (see
[Docker Compose for Swarm](#docker-compose-for-swarm)).

## Docker Compose for Swarm

```yaml
services:
  swarm-device-access:
    image: ghcr.io/leinardi/swarm-device-access:2
    # Swarm does not support privileged/cgroup/pid/userns on services. The launcher runs
    # unprivileged and creates the daemon container from this same image.
    command:
      - launch
      # Launcher flags. Reapply device rules after systemctl daemon-reload:
      # - --dbus
      # Bind a host directory read-only at /etc/swarm-device-access. Mount the
      # directory, not the file: an editor that replaces the file would leave a
      # file mount on the old content, and a reload would silently apply it.
      # - --config-dir=/etc/swarm-device-access
      - --
      # Daemon flags, passed to the daemon verbatim.
      # Reload the config file with: docker kill -s HUP swarm-device-access
      # - --config=/etc/swarm-device-access/config.yaml
      - --log-level=info
      - --log-format=text
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
    deploy:
      mode: global
      restart_policy:
        condition: any
      update_config:
        order: stop-first
    # The launcher's shutdown takes at most 20s; see below.
    stop_grace_period: 30s

  # Example consumer service: a Swarm task that bind-mounts a GPU device.
  cuda-worker:
    image: nvidia/cuda:12.4.0-base-ubuntu22.04
    command: ["nvidia-smi"]
    volumes:
      - /dev/nvidia0:/dev/nvidia0
      - /dev/nvidiactl:/dev/nvidiactl
      - /dev/nvidia-uvm:/dev/nvidia-uvm
    # Use top-level labels: so they reach the task container, where the daemon
    # reads them. Labels under deploy.labels: are ignored.
    labels:
      swarm-device-access.enable: "true"
      swarm-device-access.device-allow: "/dev/nvidia*"
    deploy:
      mode: replicated
      replicas: 1
```

The daemon compose file is also available at
[`deployments/docker/docker-compose.yaml`](https://github.com/leinardi/swarm-device-access/blob/master/deployments/docker/docker-compose.yaml).
To deploy it as a stack from a manager node:

```bash
git clone https://github.com/leinardi/swarm-device-access.git
cd swarm-device-access/deployments/docker
docker stack deploy -c docker-compose.yaml swarm-device-access
```

## Verifying device passthrough

On most x86 Linux hosts, `/dev/ttyS0` (a serial port) is present but **not** in
Docker's default cgroup allowlist, making it a reliable test target.

First, confirm access is denied without the label (opt-in mode, the default):

```bash
docker run --rm -v /dev/ttyS0:/dev/ttyS0 alpine \
  sh -c 'echo x >/dev/ttyS0' 2>&1
# Expected: opening the device fails with "Operation not permitted"
```

Now run with the opt-in label. The daemon reacts to the container's start, so
access comes a moment after the process begins, and the `sleep 1` waits for it:

```bash
docker run --rm \
  --label swarm-device-access.enable=true \
  --label 'swarm-device-access.device-allow=/dev/ttyS0' \
  -v /dev/ttyS0:/dev/ttyS0 \
  alpine sh -c 'sleep 1 && echo x >/dev/ttyS0 && echo "access granted"'
# Expected: access granted
```

An application that opens its device at once can fail the first time: let it
retry, or start it with a short wait, for example
`sh -c 'sleep 1 && exec my-app'`.

In a Swarm stack, look at the daemon's log:

```bash
docker service logs swarm-device-access_swarm-device-access
```

Each labelled container with a mount under `/dev` gets a `container processed`
line:

- `devices_granted`: how many devices the container may open.
- `skipped`: names that were not granted, because the policy leaves them out or
  because they are not devices. A high number is normal when you mount a whole
  directory.
- `errors`: devices that could not be identified. If it is not 0, the container
  gets no devices until a retry succeeds.

No line at all? The label is missing, it sits under `deploy.labels:`, or nothing
under `/dev` is bind-mounted. A misspelled label logs
`unrecognized swarm-device-access label on container`, and a rule that could not
be applied logs a warning or an error with the reason.

With debug logs enabled, successful processing looks like this:

```text
DEBUG device mount detected id=abc123 pid=1234 source=/dev/ttyS0 destination=/dev/ttyS0
DEBUG setting device rule pid=1234 cgroup=/host/sys/fs/cgroup/... type=c major=4 minor=64
```
