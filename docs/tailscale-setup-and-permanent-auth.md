# Tailscale Setup & Permanent Authentication Guide

By default, Tailscale enforces a **180-day node key expiration** on user-authenticated devices, and one-time/reusable **Auth Keys** have a maximum creation validity of 90 days.

If you are building an always-on service, daemon, IoT agent, or personal device mesh with `tailscale-rpc`, follow the steps below so your authentication is **100% permanent and never expires**.

---

## 1. Understanding the Two Layers of Auth

When using `tailscale-rpc`, authentication exists at two independent layers:

| Layer | Managed By | Default Expiry | How to Make Permanent |
| :--- | :--- | :--- | :--- |
| **Layer 1: Network Tunnel Auth** | Tailscale OS Client (`WireGuard` identity) | **180 days** (for standard user login) | Enable **Disable key expiry** or assign an **ACL Tag** (`tag:...`) |
| **Layer 2: Application Token Auth** | `tailscale-rpc` (`.auth_token("...")`) | **Never expires (Permanent)** | Store any static secret/key in your app config |

---

## 2. Making Tailscale Node Auth Permanent (3 Methods)

### Method A: Disable Key Expiry via Admin Console (Simplest — No Config Code)

Use this for desktops, laptops, servers, and Android/iOS phones already signed into Tailscale:

1. Open the [Tailscale Machines Console](https://login.tailscale.com/admin/machines).
2. Find each participating device (e.g., your PC and Android phone).
3. Click the **`⋯` (three dots)** menu on the right side of the device row.
4. Click **Disable key expiry**.
5. Confirm the badge under the machine name changes to **`Expiry disabled`**.

Once **`Expiry disabled`** is shown, that device's WireGuard node key will **never expire**—even across reboots, IP changes, or months of inactivity.

---

### Method B: Automatic Permanent Auth via ACL Tags (Best for Servers & Headless Nodes)

In Tailscale, **any device assigned an ACL Tag (`tag:...`) automatically has key expiry disabled permanently from the moment it registers**.

1. Open [Tailscale Access Controls (ACLs)](https://login.tailscale.com/admin/acls/file) and define a tag owner in your policy JSON:
   ```json
   {
     "tagOwners": {
       "tag:rpc-node": ["autogroup:admin"]
     }
   }
   ```
2. Register the machine using `--advertise-tags`:
   ```bash
   tailscale up --advertise-tags=tag:rpc-node
   ```
   *(Or assign the tag from the Admin Console: click `⋯` on the device → **Edit ACL tags** → add `tag:rpc-node`).*

> **Why don't Auth Keys expiring after 90 days break existing devices?**
> A Tailscale `tskey-auth-...` key's 1–90 day expiration **only limits when NEW machines can use that string to join**. Once a machine has joined with `Expiry disabled` (or a `tag:...`), its node key remains **permanent forever**, even long after the initial `tskey-auth-...` registration token expires.

---

### Method C: Unattended / Automated Fleet Provisioning via OAuth Clients (Never Expires)

If your deployment scripts provision new machines year-round and you do not want to regenerate `tskey-auth-...` keys every 90 days:

1. Go to **Settings → OAuth clients** in the Tailscale Admin Console.
2. Generate an **OAuth client secret** (`tskey-client-...`) with `Devices Core: Write` scope bound to `tag:rpc-node`. **OAuth client secrets do not have a 90-day expiry.**
3. Pass the OAuth secret directly to `tailscale up` on new machines:
   ```bash
   tailscale up --auth-key="tskey-client-XXXX?ephemeral=false&preauthorized=true" --advertise-tags=tag:rpc-node
   ```
   Every machine registered this way is immediately pre-authorized and permanently exempt from key expiration.

---

## 3. Connecting Devices Owned by Different Users (Node Sharing)

`tailscale-rpc` also works across **different Tailscale accounts** without merging organizations:

1. In the Tailscale Admin Console on **Account A**, click `⋯` next to the host machine → **Share...** → copy the invite link.
2. Accept the invite on **Account B**.
3. Both sides now see each other's `100.x.y.z` Tailscale IP, and `NetworkMode::Tailscale` accepts the shared peer automatically.
4. *(Recommended when sharing across users)*: Add `.auth_token("your-app-secret")` on both `Server` and `Client` so only your specific application on the shared peer can invoke endpoints.

---

## 4. Permanent Application-Level Auth in `tailscale-rpc`

`Server::auth_token` and `Client::auth_token` validate a static `Bearer` secret in constant format with **zero TTL or token expiration**:

```rust
use tailscale_rpc::{Client, Error, NetworkMode, Response, Server};

fn start_protected_node(secret: &str) -> Result<(), Error> {
    let server = Server::new()
        .mode(NetworkMode::Tailscale)
        .auth_token(secret) // Permanent: valid as long as your app runs
        .route("/ping", |_req| Response::text("pong"))
        .bind(9400)?
        .spawn();

    let client = Client::new(server.local_addr()).auth_token(secret);
    let resp = client.get("/ping")?;
    assert_eq!(resp.status, 200);
    Ok(())
}
```

If a peer connects without the matching token, `Server` immediately returns `401 Unauthorized` (`{"error":"unauthorized"}`).

---

## 5. OS Installation & Always-On Checklist

- **Windows / macOS**: Enable *"Allow unattended mode"* (Windows) in Tailscale Preferences so the tunnel stays active before user login and across reboots.
- **Linux**: Enable the systemd daemon (`sudo systemctl enable --now tailscaled`) and run `sudo tailscale up`.
- **Android**: Disable Android battery optimization (*Unrestricted battery*) for the Tailscale app and enable *Always-on VPN* in **Android Settings → Network & internet → VPN → Tailscale** so the OS never suspends the tunnel in the background.
