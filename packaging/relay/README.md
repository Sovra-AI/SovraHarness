# Sovra relay

Phone control normally meets through n0's public Iroh relays. Some mobile networks filter
some of them: on a UAE 4G network the phone's TLS handshakes to the Singapore and Frankfurt
relays were cut every time, while the US relays worked, and the desktop had picked
Singapore. Running one relay and pinning the desktop to it removes that dependency.

The relay forwards QUIC packets that are already end-to-end encrypted between the phone and
the desktop. It sees endpoint IDs, which endpoints talk and how much, never content. See the
[phone-control guide](../../docs/remote-control.md) and the [network inventory](../../docs/network.md).

## What is here

| File | Purpose |
| --- | --- |
| `Dockerfile` | Builds `iroh-relay` 1.4.1, the version the desktop and phones use, into a small image |
| `relay.toml` | Plain HTTP on port 8080 behind a TLS-terminating proxy; no QUIC address discovery or metrics |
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

## Use it

Start the desktop with the service URL, then start phone control and pair:

```sh
SOVRA_REMOTE_RELAY=https://sovra-relay-…run.app cargo xtask dev
```

Every pairing code then names this relay, and phones dial through it; they need no setting.
Phones paired earlier keep the relay from their old code, so pair them again once.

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
