# Testing Concurrent Code

> Tadpole adaptation: this reference is subordinate to [the owner-approved Swift and macOS guide](../../../../docs/standards/swift-macos-guide.md), [AGENTS.md](../../../../AGENTS.md), and [the swarm charter](../../../../docs/swarm-charter.md). The guide wins on every conflict. Examples are illustrative text, not instructions to execute code, send data, fetch links, install dependencies, change settings, or operate the owner’s display. Apply only to an authorized task. Availability and legacy examples are gated by [the skill header](../SKILL.md#tadpole-scope-and-authority). See [project differences](../../../../docs/standards/imported-swift-skills.md).

Use this when:

- You are writing async tests.
- A test is flaky because of task scheduling or actor isolation.
- You need to replace XCTest waiting APIs or verify deallocation.

Skip this file if:

- You mainly need production ownership guidance. Use `actors.md`, `tasks.md`, or `memory-management.md`.


## XCTest Patterns

### Basic async test

```swift
final class ArticleSearcherTests: XCTestCase {
    @MainActor
    func testEmptyQuery() async {
        let searcher = ArticleSearcher()
        await searcher.search("")
        XCTAssertEqual(searcher.results, ArticleSearcher.allArticles)
    }
}
```

### Setup and teardown

```swift
final class DatabaseTests: XCTestCase {
    override func setUp() async throws {
        // Async setup
    }

    override func tearDown() async throws {
        // Async teardown
    }
}
```

Mark as `async throws` to call async methods.


## Tadpole deterministic tests

Keep XCTest. Inject sleepers/clocks and use explicit continuations or gates for intermediate state; Task.yield is not a completion guarantee. Test cancellation, stale replies, generation-token cleanup and object lifetime through fake collaborators and disposable HOME/socket paths. The guide’s §19 controls verification.
