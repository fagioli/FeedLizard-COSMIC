# FeedLizard encrypted subscription snapshot protocol v1

**Back Up Now** creates an independent encrypted copy of the subscription
list. Each backup contains the full OPML document. FeedLizard leaves earlier
snapshots on the relays and performs no scheduled backup, synchronization or
pruning.

## Identity and event

Use a standard secp256k1 Nostr key pair. A user can generate a dedicated
key or supply an existing Bech32 `nsec`. The same private key is needed for
recovery. Local secret storage is independent of the wire format.

Each snapshot is a signed NIP-78 event with these fields.

| Field | Value |
| --- | --- |
| `kind` | `78` |
| `pubkey` | The configured key’s public key |
| `created_at` | Non-negative Unix timestamp in UTC seconds |
| `tags` | `[["d", "feedlizard-subscriptions-v1"]]` |
| `content` | NIP-44 v2 ciphertext addressed to the author’s own public key |

Kind 78 allows multiple events for the same application. Using addressable
kind 30078 would allow relays to replace earlier events under the same
address. Each encryption uses a fresh nonce, so snapshots with identical
OPML and timestamps still have distinct signed event IDs. Use the event ID
as the opaque snapshot identifier.

Public tags and event fields must omit subscription and site URLs, names,
folder paths and feed or folder counts.

## Encrypted envelope

Before encryption, serialize a UTF-8 JSON object with the following shape.
The `opml` value here is a placeholder for the encoded data.

```json
{
  "format": "feedlizard-subscriptions-v1",
  "created_at": 1777000000,
  "encoding": "gzip+base64",
  "opml": "..."
}
```

Compress the UTF-8 OPML 2.0 document with gzip, then encode the compressed
bytes with standard Base64. OPML includes feed URLs, site URLs, formats,
folder paths and custom names where representable. Articles, read status,
stars, images, cache data and preferences stay outside the backup. Derive
feed and folder counts from the validated OPML after decryption.

The envelope’s `created_at` MUST equal the signed event’s `created_at`.
Implementations MUST reject a mismatch. Use the validated envelope timestamp
for ordering and display.

| Data | Maximum size |
| --- | --- |
| Encrypted event content | 128 KiB |
| Decrypted JSON envelope | 60 KiB |
| Compressed OPML | 48 KiB |
| Decompressed OPML | 4 MiB |

Apply limits at each decoding step, including during decompression.

## Relay queries and validation

Manual backups send the same signed event to five default relays in parallel.
FeedLizard counts positive acknowledgements. A timeout or rejection from one
relay leaves the confirmations from the others intact. Acknowledgement does
not guarantee future retention.

For recovery, the client needs the same private key and a reachable relay
holding a valid snapshot. The Linux client’s default relay list lives in
[the Nostr worker](../crates/feedlizard-app/src/nostr_worker.rs).

Query up to eight distinct `wss://` relays. Filter on the configured public
key as author, kind `78` and `#d` equal to `feedlizard-subscriptions-v1`.
Request at most 100 events per relay. Combine the results by event ID,
keeping at most 100 unique candidates for validation, newest first. Limit
both network requests and the number of decryption attempts.

For each candidate, perform the following checks before presenting it.

1. Enforce the event content limit.
2. Verify the event ID and Schnorr signature.
3. Verify the author, kind and single FeedLizard grouping tag.
4. Authenticate and decrypt the content with NIP-44 v2.
5. Verify the envelope size, format, encoding and timestamp.
6. Decode Base64, enforce the compressed size limit and decompress with
   a bounded reader.
7. Validate the UTF-8 OPML document.

Verify each relay copy before grouping it by event ID. Discard any candidate
that fails validation. A single relay can supply a
valid snapshot. Show the same validated event only once, even when several
relays return it. Searching and previewing leave the subscription library
unchanged. If any relay fails and no valid snapshot is available from the
others, report an incomplete search. Only report an empty history when all
relays answered and no valid backup was found.

## History and restore

Sort valid snapshots by decrypted `created_at` descending. Break ties by
lowercase event ID ascending. Label the first result **Latest**. Show the
five newest snapshots initially and offer **Show Older Backups** if the
bounded result set contains more. This display limit has no effect on
relay retention.

Selecting a snapshot opens a preview with the backup time, feed and folder
counts, additions and existing subscriptions. Only **Restore** confirms a
transactional OPML merge. Restore adds missing subscriptions only. Existing
feed addresses, folders and custom names stay unchanged. When the same feed
appears more than once in a snapshot, the first occurrence determines its
folder and name. Preview and restore count the subscription once. Canceling
the preview makes no changes.

## Privacy and key custody

The Linux app uses the desktop secret store for the private key. Keep private
keys out of Nostr events, OPML, SQLite, settings and logs. Clipboard managers
may retain a key copied during setup. FeedLizard cannot recover a lost key.

Relay operators can observe the public key, event kind, grouping tag,
publication times and frequency, approximate ciphertext sizes, IP addresses
and connection timing. They may retain, replay, omit or delete events.
Removing a local key does not delete remote events. Keep an independent
copy of any subscription list you need to recover.

## Optional reading state exchange

The separate **Sync Reading Now** command uses kind 78 with the sole tag
`["d","feedlizard-reading-v1"]`. The same author signs and encrypts to self
with NIP-44 v2. Subscription restore ignores this stream. Relays can tell
the streams apart. Deleting a local key cannot recall published events.

The plaintext is a UTF-8 JSON array of 1–160 entries, capped at 60 KiB.
See the [test vector](../fixtures/compatibility/reading-v1.json). Each entry
has an article ID from the v1 identity algorithm, booleans `read`, `star` and
`full`, a relative `progress` between 0 and 1, and Unix millisecond clocks
`read_at`, `star_at` and `position_at`. Zero clocks mean untouched fields.
The `full` flag selects publisher text or the feed article. Page numbers and
local paragraph anchors are device-specific.

Check the signature, author, kind, tag, lengths, timestamp and field ranges
before applying changes. Reject events or clocks over five minutes ahead.
Deduplicate by verified event ID. Read up to 100 recent valid events.
For each matching local article, merge fields independently by newest clock.
True wins boolean ties. Greater progress, then full text, breaks position ties.
Only publish the most recent 160 locally available states. Another device
can repeat the exchange to pick up changes. Delivery and retention depend on
relay availability. This does not provide a complete archive or live sync.
