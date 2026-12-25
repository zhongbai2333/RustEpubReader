import UIKit

/// UIKit may lay out the reader repeatedly while a turn is in flight. Keep only
/// the latest unconsumed destination, and drain it on completion or cancellation.
@MainActor
final class ReaderTransitions {
    private var lastID: Int?
    private var queued: (ReadingAnchor, Int)?
    private(set) var active = false

    func enqueue(_ anchor: ReadingAnchor, id: Int) {
        guard id != lastID else { return }
        lastID = id
        queued = (anchor, id)
    }

    func takeNext() -> (ReadingAnchor, Int)? {
        guard !active else { return nil }
        defer { queued = nil }
        return queued
    }

    func begin() { active = true }
    func end() { active = false }

    enum Operation { case jump, turn }

    func display(_ controllers: [UIViewController], in pager: UIPageViewController, container: UIView,
                 mode: ReadingMode, forward: Bool, operation: Operation, completion: @escaping (Bool) -> Void) {
        let direction: UIPageViewController.NavigationDirection = forward ? .forward : .reverse
        let animated = mode != .none && !UIAccessibility.isReduceMotionEnabled
        // A locator jump can replace the entire page collection. UIKit's scrolling
        // completion is unreliable for these jumps, so fade the previous paper.
        let fade = mode == .slide && operation == .jump
        if animated && !mode.customTransition && !fade {
            pager.setViewControllers(controllers, direction: direction, animated: true, completion: completion)
            return
        }
        let paper = animated ? pager.view.snapshotView(afterScreenUpdates: false) : nil
        paper?.frame = pager.view.frame
        pager.setViewControllers(controllers, direction: direction, animated: false)
        guard let paper else { completion(true); return }
        if fade {
            crossfade(paper, in: container) { completion(true) }
            return
        }
        paper.isUserInteractionEnabled = false
        pager.view.layoutIfNeeded()
        if forward {
            container.insertSubview(paper, belowSubview: pager.view)
            pager.view.transform = CGAffineTransform(translationX: pager.view.bounds.width, y: 0)
        } else {
            container.addSubview(paper)
        }
        UIView.animate(withDuration: 0.22, delay: 0, options: [.curveEaseOut]) {
            if forward { pager.view.transform = .identity }
            else { paper.transform = CGAffineTransform(translationX: paper.bounds.width, y: 0) }
        } completion: { _ in
            paper.removeFromSuperview()
            pager.view.transform = .identity
            completion(true)
        }
    }

    func crossfade(_ previous: UIView?, in container: UIView, completion: @escaping () -> Void) {
        guard let previous else { completion(); return }
        previous.isUserInteractionEnabled = false
        container.addSubview(previous)
        UIView.animate(withDuration: 0.22, animations: { previous.alpha = 0 }) { _ in
            previous.removeFromSuperview()
            completion()
        }
    }
}
