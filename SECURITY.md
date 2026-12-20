# Security policy

Please report suspected vulnerabilities privately to the maintainers through
GitHub’s **Security → Report a vulnerability** for this repository. If that
option is unavailable, ask the project owner for a private reporting channel.
Keep details of an unpatched issue out of public issues and pull requests.

Include the affected commit or version, Linux distribution, installation
method, steps to reproduce, impact and any suggested mitigation. The current
development branch is the supported source for fixes.

Use synthetic data. Omit private Nostr keys, keyring exports, private feed
URLs, access tokens, real OPML files, personal databases and payment details.
Check logs and screenshots for folder names, article titles and private URLs
before sharing them.

## Data boundaries

FeedLizard stores its local library in SQLite. A plain OPML export contains
subscription URLs and may contain credentials embedded by a feed provider.
The optional encrypted backup uses a separate Nostr key held by the desktop
secret store. See [the backup protocol](docs/NOSTR_BACKUP_PROTOCOL.md) for
the information visible to relays.

Feed requests can reach public sites and local network services. Site icons,
thumbnail discovery and article images can cause additional requests. The
[desktop integration](docs/DESKTOP_INTEGRATION.md) exposes unread totals,
folder names and counts to clients with access to that session-bus service.
If you enable previews, those clients can also see three recent unread titles.
Desktop alerts are optional. Automatic retries and image caching make
additional requests to publishers.

Full library exports are unencrypted SQLite files. Only restore a trusted
backup. Reading sync is a separate manual Nostr action sharing encrypted
article identifiers, field timestamps, read status, stars and positions.
The grouping tag, public key and timing are visible to relays.
