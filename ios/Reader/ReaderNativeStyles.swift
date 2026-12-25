import SwiftUI

/// Per-book presentation state. Only decoded styles for the visible neighbourhood
/// and an outstanding jump are retained. Script input survives cache eviction.
@MainActor
final class ReaderNativeStyles: ObservableObject {
    struct Policy: Equatable, Sendable {
        let css: String
        let scripts: Bool
    }

    struct Request: Equatable {
        let chapter: Int
        let policy: Policy
        let prepared: Bool
        let eventRevision: Int
    }

    typealias Loader = (Int, Policy, [Int]) async throws -> [NativeStyle]
    private let count: Int
    private let load: Loader
    private var invalidated = Set<Int>()
    private var policy: Policy?
    private var events: [Int: [Int]] = [:]
    @Published private(set) var eventRevision = 0
    @Published private(set) var styles: [Int: [NativeStyle]] = [:]
    private(set) var revision = 0

    init(count: Int, load: @escaping Loader) {
        self.count = count
        self.load = load
    }

    convenience init(book: PreviewBook, client: CoreClient) {
        self.init(count: book.chapters.count) { chapter, policy, nodes in
            try await Task.detached {
                _ = try book.chapter(at: chapter)
                return try client.call("native_presentation", [
                    "id": book.id, "chapter": chapter, "policy": policy.css, "scripts": policy.scripts,
                    "events": nodes.map { ["node": $0] }
                ], as: NativePresentation.self).styles
            }.value
        }
    }

    // A remote jump may arrive before the first reading task has started.
    func configure(_ next: Policy) {
        guard policy != next else { return }
        if policy?.scripts != next.scripts { events.removeAll() }
        policy = next
        invalidated.removeAll()
        publish([:])
    }

    func record(chapter: Int, node: Int) {
        guard policy?.scripts == true, (0..<count).contains(chapter),
              (events[chapter]?.count ?? 0) < 128 else { return }
        events[chapter, default: []].append(node)
        // Keep the current page visible until the new presentation is ready.
        invalidated.insert(chapter)
        eventRevision += 1
    }

    func isReady(_ chapter: Int) -> Bool {
        styles[chapter] != nil && !invalidated.contains(chapter)
    }

    private func publish(_ next: [Int: [NativeStyle]]) {
        guard next != styles else { return }
        revision += 1
        styles = next
    }

    /// Navigation must propagate chapter failures, unlike optional prefetch.
    func prepare(_ chapter: Int) async throws {
        while !isReady(chapter) {
            try Task.checkCancellation()
            guard let policy else { throw CancellationError() }
            let nodes = events[chapter] ?? []
            let result = try await load(chapter, policy, nodes)
            try Task.checkCancellation()
            guard policy == self.policy, nodes == events[chapter] ?? [] else { continue }
            invalidated.remove(chapter)
            var next = styles
            next[chapter] = result
            publish(next)
        }
    }

    func refresh(_ request: Request, pinned: () -> Int?) async {
        guard !Task.isCancelled, request.eventRevision == eventRevision else { return }
        configure(request.policy)
        let chapter = request.chapter
        do {
            try await prepare(chapter)
        } catch {
            guard !Task.isCancelled, policy == request.policy, request.eventRevision == eventRevision else { return }
            // Let the reader render unstyled content or report the chapter error.
            var next = styles
            if next[chapter] == nil { next[chapter] = [] }
            publish(next)
            invalidated.insert(chapter)
        }
        guard request.prepared, !Task.isCancelled, (0..<count).contains(chapter) else { return }
        let neighbours = max(0, chapter - 2)..<min(count, chapter + 3)
        var fetched: [Int: [NativeStyle]] = [:]
        for index in neighbours where index != chapter && !isReady(index) {
            guard !Task.isCancelled, policy == request.policy, eventRevision == request.eventRevision else { return }
            fetched[index] = try? await load(index, request.policy, events[index] ?? [])
        }
        guard !Task.isCancelled, policy == request.policy, eventRevision == request.eventRevision else { return }
        let target = pinned()
        var next = styles.filter { neighbours.contains($0.key) || $0.key == target }
        for (index, value) in fetched {
            next[index] = value
            invalidated.remove(index)
        }
        invalidated.formIntersection(next.keys)
        publish(next)
    }
}
