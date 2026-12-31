# FeedLizard desktop integration

A desktop widget can show unread counts, open the inbox or a folder, and
ask the running reader to refresh. The app exposes a small session D-Bus
service. Clients need no access to the SQLite database.

## Try it

With FeedLizard running, request the current unread counts from the same
desktop session.

```sh
gdbus call --session \
  --dest io.github.fagioli.FeedLizard-COSMIC.Integration \
  --object-path /io/github/feedlizard/FeedLizard/Integration \
  --method io.github.feedlizard.FeedLizard.Integration1.GetUnreadState
```

The method returns a single string. This example shows the decoded JSON.

```json
{
  "protocol_version": 1,
  "total_unread": 12,
  "refreshing": false,
  "supports_later": true,
  "headlines": [],
  "folders": [
    { "id": 2, "name": "Technology", "unread": 7 },
    { "id": 5, "name": "Science", "unread": 3 }
  ]
}
```

The total covers the whole library. The folder list includes up to five
folders with unread articles, sorted by count from highest to lowest. Each
folder counts its own feeds. Unfiled feeds and folders outside the top five
can make the total larger than the sum of the listed counts. The reader
uses a single SQLite snapshot for the total and all folder rows.

To open Technology in the example above, pass its ID as a signed 64-bit
integer. Use an ID from your own current snapshot when trying this command.

```sh
gdbus call --session \
  --dest io.github.fagioli.FeedLizard-COSMIC.Integration \
  --object-path /io/github/feedlizard/FeedLizard/Integration \
  --method io.github.feedlizard.FeedLizard.Integration1.OpenFolder 2
```

## Service contract

| Property | Value |
| --- | --- |
| Bus name | `io.github.fagioli.FeedLizard-COSMIC.Integration` |
| Object path | `/io/github/feedlizard/FeedLizard/Integration` |
| Interface | `io.github.feedlizard.FeedLizard.Integration1` |

| Member | Kind | Behavior |
| --- | --- | --- |
| `GetUnreadState()` | Method | Returns the current JSON string |
| `UnreadChanged(string)` | Signal | Supplies a complete replacement snapshot in the same format |
| `OpenFeedLizard()` | Method | Requests that the app present its window |
| `OpenUnread()` | Method | Opens the Unread view |
| `OpenReadLater()` | Method | Opens Read Later when `supports_later` is true |
| `OpenFolder(int64)` | Method | Presents the reader and selects the specified folder |
| `ActivateWindow(string)` | Method | Forwards a one-use desktop activation token to the reader |
| `Refresh()` | Method | Requests a feed refresh |

Action methods return an empty reply when the service accepts the request.
A successful reply to `Refresh()` means the app received the request.
Individual feeds can still fail or be unchanged.

On Wayland, after a user opens the reader, Unread or a folder, dismiss the
popup and send a fresh activation token to the same reader with
`ActivateWindow`. The compositor decides whether to focus the window.
Skip this step for background refreshes. Older readers may return
`org.freedesktop.DBus.Error.UnknownMethod` for activation. The preceding
navigation request still stands.

`OpenFolder` accepts one positive local folder ID (D-Bus signature `x`).
It opens the same list as clicking the folder in the sidebar, including
articles already read. An invalid ID or a deleted folder produces
`org.freedesktop.DBus.Error.InvalidArgs`. Refresh the snapshot and drop
the stale selection. This method extends protocol 1. Older readers can
return `org.freedesktop.DBus.Error.UnknownMethod`, in which case clients
can offer `OpenUnread()` instead.

## Connecting a panel widget

1. Watch the bus name for an owner. When an owner appears, subscribe to
   `UnreadChanged` before requesting the initial snapshot.
2. Check `protocol_version` before reading the payload. Use the latest
   snapshot, ignoring duplicate values and stale responses from a previous
   owner. Rapid changes can be coalesced.
3. If the owner disappears, clear the badge. A closed reader and a library
   with zero unread articles are different states.
4. When the reader is closed, use its desktop entry to launch it. Wait for
   the integration bus name before sending actions. FeedLizard registers
   it once the library is ready. Request a fresh snapshot and use folder
   IDs from that session. Send actions to the same unique bus owner that
   supplied the snapshot. A replacement reader may have a different library
   with the same numerical folder IDs.

The reader retries a failed registration or update after half a second.
Repeated failures increase the delay up to 30 seconds. Successful delivery
resets the delay. The applet waits for signals between updates.

Rust clients in this workspace can use `feedlizard-integration` with
`default-features = false` for the bus constants and serializable snapshot
types. The default `service` feature adds the reader's database and D-Bus
service dependencies.

Clients with permission to use the interface can see folder names, local
folder IDs, refresh status and unread counts. With previews enabled,
`headlines` contains up to three unread titles of at most 72 characters each.
Treat this information as private and keep it out of logs. Fetching previews
is separate from the counts query. Readers without these fields default to
false flags and an empty list. The interface excludes article bodies,
subscription URLs, OPML, file paths and credentials.

## Launcher actions

The separate desktop launcher uses the application ID
`io.github.fagioli.FeedLizard-COSMIC`. Run `feedlizard --unread`,
`feedlizard --starred` or `feedlizard --add-feed` to open a particular view.
A second invocation forwards the request to an existing instance on the
same session bus. Relative file paths are resolved by the invoking process.
Use `feedlizard --quit` by itself to close the running instance.

If the session bus is unavailable, the reader can still open locally.
Single-instance forwarding and the unread service depend on the bus.
