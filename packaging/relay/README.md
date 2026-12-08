# Sovra relay

**Optional.** Phone control normally meets through n0's public Iroh relays, and the desktop
keeps an endpoint on every one of them, so a phone on a network that filters some relays
(on a UAE 4G network the Singapore and Frankfurt handshakes were cut while the US relays
worked) still gets in through another; nothing needs hosting. Run your own relay only to
leave n0's infrastructure entirely, for example on a network that filters all of them.

The relay forwards QUIC packets that are already end-to-end encrypted between the phone and
the desktop. It sees endpoint IDs, which endpoints talk and how much, never content. See the
[phone-control guide](../../docs/remote-control.md) and the [network inventory](../../docs/network.md).

## What is here

| File | Purpose |
| --- | --- |
| `Dockerfile` | Builds `iroh-relay` 1.4.1, the version the desktop and phones use, into a small image |
| `relay.toml` | Plain HTTP on port 8080 behind a TLS-terminating proxy; no QUIC address discovery or metrics; a per-client speed limit |
| `cloudbuild.yaml` | Builds the image with Cloud Build |

## Deploy on Cloud Run

Needs a Google Cloud project with billing enabled and the Cloud Run, Cloud Build and Artifact
Registry APIs. Cloud Run supplies the HTTPS certificate and carries the WebSocket upgrade.
Run exactly one instance: a relay only joins endpoints connected to the same process.

```sh
PROJECT=your-project REGION=me-central1
IMAGE=$REGION-docker.pkg.dev/$PROJECT/sovra/relay:1.4.1
gcloud artifacts repositories create sovra --repository-format docker \
  --location "$REGION" --project "$PROJECT"
gcloud builds submit packaging/relay --project "$PROJECT" \
  --config packaging/relay/cloudbuild.yaml --substitutions _IMAGE="$IMAGE"
gcloud run deploy sovra-relay --project "$PROJECT" --region "$REGION" --image "$IMAGE" \
  --port 8080 --min-instances 1 --max-instances 1 --no-cpu-throttling \
  --timeout 3600 --allow-unauthenticated
```

Cloud Run ends a request after `--timeout` (at most one hour); Iroh reconnects to the relay
on its own. Pick the region nearest your users.

## Who can use it

As deployed above, **anyone**. The relay accepts any Iroh endpoint that knows its address
(`--allow-unauthenticated`, and `relay.toml` leaves `access` at its default, `everyone`), and
the address is in every pairing code. There is no cap on how many endpoints connect or on
total traffic, so on a host that bills for outgoing data a stranger can run up a cost.

The one limit `iroh-relay` 1.4.1 enforces is the per-client speed limit in `relay.toml`
(`[limits.client.rx]`): each connected endpoint may send about 512 KiB a second into the
relay. It stops one client from starving the rest; it does not stop many clients.
`limits.accept_conn_limit` and `limits.accept_conn_burst` exist in the configuration format
but 1.4.1 ignores them, so do not rely on them.

To restrict the relay to your own devices, list their endpoint IDs under `[access]`
`allowlist` in `relay.toml` (a commented example is in the file) and rebuild the image.
Both the computer and each phone need to be listed, so every newly paired phone means a
new entry. Also set a budget alert on the project.

## Use it

Start the desktop with the service URL, then start phone control and pair:

```sh
SOVRA_REMOTE_RELAY=https://sovra-relay-…run.app cargo xtask dev
```

Every pairing code then names this relay, and phones dial through it; they need no setting.
Several relays are separated by commas; the desktop keeps an endpoint on each.

## Check it locally

```sh
cargo install iroh-relay --version '=1.4.1' --locked --features server
sed 's/\[::\]:8080/127.0.0.1:18080/' packaging/relay/relay.toml > /tmp/relay.toml
iroh-relay --config-path /tmp/relay.toml
```

The SovraiOS transport test `phone_reaches_a_computer_pinned_to_sovras_own_relay` runs a
desktop pinned to the relay and a relay-only phone through it:
`SOVRA_TEST_RELAY=http://127.0.0.1:18080 cargo test -- --include-ignored sovras_own_relay`
in `modules/sovra-remote/rust`.
