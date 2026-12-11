#!/bin/sh
# warroom-sbx firewall: keep sandbox containers off the metadata endpoint,
# loopback, and the tailnet — except the hub itself.
#
# Requires: sudo, nftables, and a running `warroom-sbx` docker network.
# Env: HUB_IP and HUB_PORT (the hub address containers may reach);
#      SBX_SUBNET overrides the subnet read from docker.
# Revert: sudo nft delete table inet warroom_sbx
set -eu

: "${HUB_IP:?set HUB_IP to the hub address containers may reach}"
: "${HUB_PORT:?set HUB_PORT to the hub port}"

if [ -z "${SBX_SUBNET:-}" ]; then
    SBX_SUBNET="$(docker network inspect warroom-sbx --format '{{range .IPAM.Config}}{{.Subnet}}{{end}}')"
fi
[ -n "$SBX_SUBNET" ] || { echo "could not determine sandbox subnet; set SBX_SUBNET" >&2; exit 1; }

sudo nft add table inet warroom_sbx
sudo nft add chain inet warroom_sbx forward '{ type filter hook forward priority -10; policy accept; }'
sudo nft add rule inet warroom_sbx forward iifname "br-*" ip saddr "$SBX_SUBNET" ip daddr 169.254.0.0/16 drop
sudo nft add rule inet warroom_sbx forward iifname "br-*" ip saddr "$SBX_SUBNET" ip daddr 127.0.0.0/8 tcp dport != "$HUB_PORT" drop
sudo nft add rule inet warroom_sbx forward iifname "br-*" ip saddr "$SBX_SUBNET" ip daddr 127.0.0.0/8 ip daddr != "$HUB_IP" drop
sudo nft add rule inet warroom_sbx forward iifname "br-*" ip saddr "$SBX_SUBNET" ip daddr 100.64.0.0/10 ip daddr != "$HUB_IP" drop

echo "warroom_sbx firewall installed for $SBX_SUBNET (hub $HUB_IP:$HUB_PORT)"
echo "revert: sudo nft delete table inet warroom_sbx"
