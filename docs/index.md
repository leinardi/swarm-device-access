---
title: Home
template: home.html
hide: [navigation, toc]
home:
  text: The devices option Docker Swarm never had
  tagline: Give Docker Swarm services access to the GPUs, USB devices and other hardware on your nodes, with a bind mount and a label.
  logo: assets/icon.svg
  actions:
    - { text: Get started, link: getting-started/, primary: true }
    - { text: GitHub, link: https://github.com/leinardi/swarm-device-access }
---

<div class="rdt-showcase" markdown>

**Mount it. Label it. Use it.**

```yaml
services:
  jellyfin:
    image: jellyfin/jellyfin:12.4
    volumes:
      - /dev/dri:/dev/dri
    labels:
      swarm-device-access.enable: "true"
      swarm-device-access.device-allow: "/dev/dri/renderD*"
```

The same two labels work for webcams, sound cards, USB and serial adapters, and disks.

</div>

## Access that keeps up with your hardware

- **Plug it in later.** Mount a directory such as `/dev/bus/usb`, and a new device works within
  seconds. Unplug it, and the access is gone.
- **Start in any order.** Services that were already running get their devices when the daemon
  starts.
- **Update without a gap for running services.** They keep their devices while the daemon restarts.
- **Roll back like any service.** The daemon always runs the image of its Swarm service.

## Only the containers you label get in

<div class="rdt-pair" markdown>

```bash title="Without the label"
docker run --rm -v /dev/ttyS0:/dev/ttyS0 alpine \
  sh -c 'echo x >/dev/ttyS0'
# Operation not permitted
```

```bash title="With the label"
docker run --rm -v /dev/ttyS0:/dev/ttyS0 \
  --label swarm-device-access.enable=true alpine \
  sh -c 'sleep 1 && echo x >/dev/ttyS0 && echo "access granted"'
# access granted
```

</div>

- Choose devices by name, for one service or for the whole node. A deny always wins.
- A label can only narrow what you allow globally.
- The daemon itself runs privileged, with the Docker socket. Read the
  [security model](security.md).

## The Swarm way, for more than NVIDIA GPUs

|  | More than NVIDIA GPUs | Stays a normal Swarm task | You choose who gets the device |
| --- | --- | --- | --- |
| **swarm-device-access** | Yes | Yes | Yes, with labels |
| `generic_resources` with the NVIDIA runtime | No | Yes | Yes, by reservation |
| A service that calls `docker run --device` | Yes | No | Yes |
| `device-mapping-manager` | Yes | Yes | No, every container that mounts a device |

Only NVIDIA GPUs, with the NVIDIA runtime installed? Use `generic_resources`: Swarm can then schedule
by GPU count. [Compare all options](alternatives.md)

## One deploy covers every node

<div class="rdt-install" markdown>

```bash
git clone https://github.com/leinardi/swarm-device-access.git
cd swarm-device-access/deployments/docker
docker stack deploy -c docker-compose.yaml swarm-device-access
```

</div>

- Each node needs Linux 5.6 or newer, on amd64 or arm64.
- On systemd hosts, turn on [`--dbus`](deployment.md) in the compose file. `systemctl daemon-reload`,
  which package updates can run, can remove the device rules, and this puts them back at once.
