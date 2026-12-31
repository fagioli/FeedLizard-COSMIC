// SPDX-License-Identifier: MPL-2.0
// Build with the Apple project's StableIdentityCore.swift on macOS.
// This uses synthetic values and does not access a library or relay.
import Foundation

private struct ReadingState: Codable, Equatable {
    let id: String
    let read: Bool
    let read_at: Int64
    let star: Bool
    let star_at: Int64
    let full: Bool
    let position_at: Int64
    let progress: Float
}

@main
struct CheckReadingState {
    static func main() throws {
        let fixture = URL(fileURLWithPath: "fixtures/compatibility/reading-v1.json")
        let entries = try JSONDecoder().decode([ReadingState].self, from: Data(contentsOf: fixture))
        let feed = StableIdentity.feedID(for: URL(string: "https://example.com/feed/")!)
        let id = StableIdentity.articleID(
            feedID: feed, guid: "story-1", canonicalURL: nil, title: nil, publishedAt: nil
        )
        let expected = ReadingState(
            id: id, read: true, read_at: 99_800, star: true, star_at: 99_111,
            full: true, position_at: 99_110, progress: 0.525
        )
        precondition(entries == [expected])
        let encoded = try JSONEncoder().encode(entries)
        let decoded = try JSONDecoder().decode([ReadingState].self, from: encoded)
        precondition(decoded == entries)
        print("Apple identity and reading-state JSON round trip passed")
    }
}
