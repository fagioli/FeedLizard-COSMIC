# FeedLizard desktop integration

A desktop widget can show unread counts, open the inbox or ask the running
reader to refresh. The app exposes a small session D-Bus service. Clients
need no access to the SQLite database.

## Try it

With FeedLizard running, request the current unread counts from the same
desktop session.

```sh
gdbus call --session \
  --dest io.github.feedlizard.FeedLizard.Integration \
  --object-path /io/github/feedlizard/FeedLizard/Integration \
  --method io.github.feedlizard.FeedLizard.Integration1.GetUnreadState
```

The method returns a single string. This example shows the decoded JSON.

```json
{
  "protocol_version": 1,
  "total_unread": 12,
  "folders": [
    { "id": 2, "name": "Technology", "unread": 7 },
    { "id": 5, "name": "Science", "unread": 3 }
  ]
}
```

The total covers the whole library. The folder list includes up to five
folders with unread articles, sorted by count from highest to lowest. Each
folder counts its own feeds. Unfiled feeds and folders outside the top five
can make the total larger than the sum of the listed counts.

## Service contract

| Property | Value |
| --- | --- |
| Bus name | `io.github.feedlizard.FeedLizard.Integration` |
| Object path | `/io/github/feedlizard/FeedLizard/Integration` |
| Interface | `io.github.feedlizard.FeedLizard.Integration1` |

| Member | Kind | Behavior |
| --- | --- | --- |
| `GetUnreadState()` | Method | Returns the current JSON string |
| `UnreadChanged(string)` | Signal | Supplies a complete replacement snapshot in the same format |
| `OpenFeedLizard()` | Method | Requests that the app present its window |
| `OpenUnread()` | Method | Opens the Unread view |
| `Refresh()` | Method | Requests a feed refresh |

The three action methods take no arguments and return an empty reply when
the service accepts the request. A successful reply to `Refresh()` means the
app received the request. Individual feeds can still fail or be unchanged.

## Connecting a panel widget

1. Watch the bus name for an owner. When an owner appears, subscribe to
   `UnreadChanged` before requesting the initial snapshot.
2. Check `protocol_version` before reading the payload. Use the latest
   snapshot, ignoring duplicate values and stale responses from a previous
   owner. Rapid changes can be coalesced.
3. If the owner disappears, clear the badge. A closed reader and a library
   with zero unread articles are different states.
4. When the reader is closed, use its desktop entry to launch it. Reconnect
   and request a fresh snapshot once the service is available again.

Clients with permission to use the interface can see folder names, local
folder IDs and unread counts. Keep these out of logs. The interface does
not expose article content, subscription URLs, OPML, file paths, settings
or credentials.

## Launcher actions

The separate desktop launcher uses the application ID
`io.github.feedlizard.FeedLizard`. Run `feedlizard --unread`,
`feedlizard --starred` or `feedlizard --add-feed` to open a particular view.
A second invocation forwards the request to an existing instance on the
same session bus. Relative file paths are resolved by the invoking process.
Use `feedlizard --quit` by itself to close the running instance.

If the session bus is unavailable, the reader can still open locally.
Single-instance forwarding and the unread service depend on the bus.
