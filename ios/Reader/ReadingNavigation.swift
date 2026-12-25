import SwiftUI

/// Only the current request can publish prepared styles, change history or persist a jump.
/// Local turns invalidate pending sync offers, even when preparation is still doing I/O.
@MainActor
final class ReadingNavigation: ObservableObject {
    struct Request {
        let id: Int
        let target: ReadingAnchor
        let origin: ReadingReturnPoint
        let remote: Bool
        let returning: Bool
    }

    @Published private(set) var history: ReadingJumpHistory
    @Published private(set) var ready: Request?
    @Published private(set) var returnExpanded = false
    private(set) var closed = false
    private var pending: Request?
    private var sequence = 0
    private var preparation: Task<Void, Never>?
    private var collapse: Task<Void, Never>?

    init(history: ReadingJumpHistory) { self.history = history }

    func begin(to target: ReadingAnchor, from origin: ReadingReturnPoint, remote: Bool, returning: Bool) -> Request? {
        guard !closed, remote || pending == nil else { return nil }
        if target == origin.anchor {
            if returning && history.previous?.anchor == target { _ = history.pop() }
            // A remote jump already handed to UIKit may still be animating.
            // Queue the original page again in that case, otherwise just cancel preparation.
            guard remote, pending?.remote == true else { return nil }
            if ready == nil { cancel(); return nil }
        }
        cancel()
        sequence += 1
        let request = Request(id: sequence, target: target, origin: origin, remote: remote, returning: returning)
        pending = request
        return request
    }

    func allows(_ id: Int) -> Bool { !closed && pending?.id == id }

    func present(_ request: Request) {
        guard allows(request.id) else { return }
        preparation = nil
        ready = request
    }

    func prepare(_ request: Request, load: @escaping () async throws -> Void,
                 failed: @escaping (Error) -> Void) {
        guard allows(request.id) else { return }
        preparation = Task { [weak self] in
            do {
                try await load()
                guard !Task.isCancelled, let self, self.allows(request.id) else { return }
                self.present(request)
            } catch {
                guard !Task.isCancelled, let self, self.allows(request.id) else { return }
                self.cancel()
                failed(error)
            }
        }
    }

    func complete(_ anchor: ReadingAnchor, id: Int, reduceMotion: Bool) -> Request? {
        guard allows(id), let request = ready, request.id == id, request.target == anchor else { return nil }
        pending = nil
        ready = nil
        withAnimation(reduceMotion ? nil : .easeOut(duration: 0.14)) {
            if request.returning { _ = history.pop() }
            else { history.record(request.origin, target: anchor) }
        }
        collapse?.cancel()
        let animation: Animation? = reduceMotion ? nil : .easeInOut(duration: 0.2)
        withAnimation(animation) { returnExpanded = true }
        collapse = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(3)) } catch { return }
            guard let self else { return }
            withAnimation(animation) { self.returnExpanded = false }
        }
        return request
    }

    func cancel() {
        preparation?.cancel()
        preparation = nil
        pending = nil
        if ready != nil { ready = nil }
    }

    func resume() { closed = false }

    func close() {
        closed = true
        cancel()
        collapse?.cancel()
        returnExpanded = false
    }
}
