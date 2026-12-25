import SwiftUI
import UIKit
import CoreText

struct ReaderWindowViewport: Equatable { var bounds: CGRect = .zero; var safe: UIEdgeInsets = .zero }

struct NativeReader: UIViewControllerRepresentable {
    let book: PreviewBook
    let initial: ReadingAnchor
    let options: ReaderOptions
    let annotations: ReaderAnnotations
    let annotationRevision: Int
    let speechHighlight: SpeechHighlight?
    let followSpeech: Bool
    let selected: (SelectedPassage) -> Void
    let jump: ReadingAnchor?
    let jumpID: Int
    let toggleTools: () -> Void
    let turning: () -> Void
    let visible: (ReadingAnchor, String) -> Void
    let committed: (ReadingAnchor) -> Void
    var publicationNote: ((Int,String)->Void)? = nil
    var publicationEvent: ((Int,Int)->Void)? = nil
    var publicationLink: ((Int,String)->Void)? = nil
    var nativeStyles: [Int: [NativeStyle]] = [:]
    var failed: (Error) -> Void = { _ in }
    var viewportChanged: (ReaderWindowViewport) -> Void = { _ in }
    var contentVisible = true
    var immersiveStatus: ReadingStatusInfo? = nil
    var navigated: (ReadingAnchor, Int) -> Void = { _, _ in }
    var navigationAllowed: (Int) -> Bool = { _ in true }
    func makeUIViewController(context: Context) -> NativeReadingController {
        let controller=NativeReadingController(book: book, anchor: initial, options: options)
        controller.contentVisible=contentVisible
        return controller
    }
    func updateUIViewController(_ controller: NativeReadingController, context: Context) {
        controller.contentVisible = contentVisible
        controller.viewportChanged = viewportChanged
        controller.toggleTools = toggleTools; controller.turning = turning
        controller.visible = visible; controller.committed = committed
        controller.navigated = navigated
        controller.navigationAllowed = navigationAllowed
        controller.selected = selected
        controller.failed = failed
        controller.book = book; controller.publicationNote = publicationNote; controller.publicationEvent = publicationEvent; controller.publicationLink = publicationLink; controller.nativeStyles = nativeStyles
        controller.update(options: options, jump: jump, jumpID: jumpID, annotations: annotations, revision: annotationRevision)
        controller.updateSpeech(speechHighlight, following: followSpeech)
        controller.updateImmersiveStatus(immersiveStatus)
    }
}

final class NativeReadingController: UIViewController, UIPageViewControllerDataSource, UIPageViewControllerDelegate, UIGestureRecognizerDelegate, UIScrollViewDelegate {
    var failed: ((Error)->Void)?
    private var chapterLoadFailed = false
    var book: PreviewBook
    var contentVisible=true {
        didSet {if isViewLoaded {UIView.performWithoutAnimation {view.alpha=contentVisible ? 1 : 0}}}
    }
    var publicationNote: ((Int,String)->Void)? = nil
    var publicationEvent: ((Int,Int)->Void)?
    var publicationLink: ((Int,String)->Void)?
    var nativeStyles: [Int: [NativeStyle]] = [:]
    var anchor: ReadingAnchor
    var options: ReaderOptions
    var pages: [ReadingPage] = []
    var annotations = ReaderAnnotations.empty
    var annotationRevision = -1
    var selected: ((SelectedPassage) -> Void)?
    var pager: UIPageViewController?
    var dual = false
    private var continuous: ReadingScrollViewport?
    private let backdrop = UIImageView()
    private let paperLeaves = NSHashTable<PaperController>.weakObjects()
    private let paging = ReadingPageWindow()
    private let scrolling = ReadingScrollWindow()
    private var chapterLayouts: ReaderChapterLayouts {
        ReaderChapterLayouts(book: book, options: options, nativeStyles: nativeStyles, annotations: annotations)
    }
    private var scrollReset = false
    private var restoringScroll = false
    private var restoredScrollOffset: CGFloat?
    var residentPagedChapters: [Int] { Array(Set(pages.map(\.chapter))).sorted() }
    var pagingTypesetCount: Int { paging.builds }
    private var initialVisibilityPending: DispatchWorkItem?
    private var firstContentReported = false
    var viewportChanged: ((ReaderWindowViewport) -> Void)?
    private var reportedViewport = ReaderWindowViewport()
    private var pendingWarmup: DispatchWorkItem?
    private var lastSavedScrollAnchor: ReadingAnchor?
    var residentScrollChapters: [Int] { scrolling.chapters }
    var scrollTypesetCount: Int { scrolling.builds }
    var scrollAnchorViewportY: CGFloat { scrollAnchorPixelY() }
    var currentIndex = 0
    var lastSize: CGSize = .zero
    var layoutOptions: ReaderOptions?
    var verticalInset: CGFloat = 80
    private var contentTopInset: CGFloat = 80
    private var horizontalInset: CGFloat = 0
    private var footerSafeBottom: CGFloat = 0
    private var immersiveStatus: ReadingStatusInfo?
    private var readerFrame: CGRect { view.bounds.insetBy(dx: horizontalInset, dy: 0) }
    private var scrollFrame: CGRect {
        let bounds = readerFrame
        return CGRect(x: bounds.minX, y: contentTopInset, width: bounds.width,
                      height: max(60, bounds.height - contentTopInset - verticalInset))
    }
    var toggleTools: (() -> Void)?
    var turning: (() -> Void)?
    var visible: ((ReadingAnchor, String) -> Void)?
    var committed: ((ReadingAnchor) -> Void)?
    var navigated: ((ReadingAnchor, Int) -> Void)?
    var navigationAllowed: (Int) -> Bool = { _ in true }
    private var speechHighlight: SpeechHighlight?
    private let transitions = ReaderTransitions()
    var transitioning: Bool { transitions.active }
    init(book: PreviewBook, anchor: ReadingAnchor, options: ReaderOptions) {
        self.book = book; self.anchor = anchor; self.options = options
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityIdentifier="book-reading-content"
        view.alpha=contentVisible ? 1 : 0
        view.backgroundColor = options.paper
        backdrop.contentMode = .scaleAspectFill; backdrop.clipsToBounds = true
        backdrop.isUserInteractionEnabled = false; view.insertSubview(backdrop, at: 0)
        updatePaperAppearance()
        NotificationCenter.default.addObserver(self, selector: #selector(flushScrollPosition), name: UIApplication.willResignActiveNotification, object: nil)
    }
    deinit { initialVisibilityPending?.cancel(); pendingWarmup?.cancel(); NotificationCenter.default.removeObserver(self) }
    override func viewWillDisappear(_ animated: Bool) { super.viewWillDisappear(animated); flushScrollPosition() }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if let window=view.window {
            let viewport=ReaderWindowViewport(bounds:window.bounds,safe:window.safeAreaInsets)
            if viewport != reportedViewport { reportedViewport=viewport; DispatchQueue.main.async { [weak self] in self?.viewportChanged?(viewport) } }
        }
        backdrop.frame = readerFrame
        rebuildIfNeeded()
        pager?.view.frame = readerFrame
        continuous?.frame = scrollFrame
        applyQueuedNavigation()
    }
    func update(options: ReaderOptions, jump: ReadingAnchor?, jumpID: Int, annotations: ReaderAnnotations, revision: Int) {
        if revision != annotationRevision { self.annotations = annotations; annotationRevision = revision; layoutOptions = nil; scrolling.invalidate(); paging.invalidate() }
        if self.options.readingMode == .scroll && options.readingMode != .scroll { flushScrollPosition(); pendingWarmup?.cancel() }
        let languageChanged=self.options.language != options.language
        self.options = options
        if isViewLoaded { updatePaperAppearance() }
        if let jump {
            transitions.enqueue(jump, id: jumpID)
            applyQueuedNavigation()
        }
        if isViewLoaded { rebuildIfNeeded(); if languageChanged {reportVisible()} }
    }
    private func applyQueuedNavigation() {
        guard isViewLoaded, view.window != nil, view.bounds.width > 100, view.bounds.height > 100,
              let (target, token) = transitions.takeNext(),
              navigationAllowed(token), book.chapters.indices.contains(target.chapter) else { return }
        let previous = anchor
        if previous == target { navigated?(target, token); return }
        pendingWarmup?.cancel()
        chapterLoadFailed = false
        let finish: () -> Void = { [weak self] in
            guard let self else { return }
            self.transitions.end()
            if self.navigationAllowed(token) {
                self.anchor = target
                self.lastSavedScrollAnchor = target
                self.reportVisible()
                self.navigated?(target, token)
            }
            self.rebuildIfNeeded()
            self.applyQueuedNavigation()
        }
        if options.readingMode != .scroll, let pager, !paging.textRect.isEmpty {
            guard let prepared = preparePages(around: target.chapter, in: paging.textRect) else { return }
            let forward = (target.chapter, target.block, target.charOffset) > (previous.chapter, previous.block, previous.charOffset)
            anchor = target
            pages = prepared
            layoutOptions = options.textLayoutOptions
            currentIndex = ReadingLayout.pageIndex(for: target, in: pages)
            if dual { currentIndex = spreadStart(for: currentIndex) }
            transitions.begin()
            transitions.display(controllers(at: currentIndex), in: pager, container: view,
                                mode: options.readingMode, forward: forward, operation: .jump) { _ in finish() }
        } else {
            let animated = options.readingMode != .none && !UIAccessibility.isReduceMotionEnabled
            let source = animated ? view.snapshotView(afterScreenUpdates: false) : nil
            anchor = target
            scrollReset = true
            layoutOptions = nil
            rebuildIfNeeded()
            guard !chapterLoadFailed else {
                anchor = previous
                layoutOptions = nil
                rebuildIfNeeded()
                return
            }
            source?.frame = view.bounds
            transitions.begin()
            transitions.crossfade(source, in: view, completion: finish)
        }
    }

    func updateSpeech(_ highlight: SpeechHighlight?, following: Bool) {
        speechHighlight = highlight
        if following, !transitioning, let highlight, !pages.isEmpty, let table = continuous {
            let previous = anchor
            if scrolling.center != highlight.start.chapter { changeScrollWindow(around: highlight.start.chapter, target: highlight.start, pixelY: 24, table: table) }
            guard scrolling.center == highlight.start.chapter, !scrolling.pages.isEmpty else { return }
            let target = ReadingLayout.pageIndex(for: highlight.start, in: pages)
            if target != currentIndex || previous != highlight.start {
                restoreScroll(highlight.start, in: table); flushScrollPosition()
            }
        }
        if following, !transitioning, let highlight, !pages.isEmpty, pager != nil {
            if !paging.range.contains(highlight.start.chapter) {
                let previous = anchor
                anchor = highlight.start; layoutOptions = nil; rebuildIfNeeded()
                guard paging.range.contains(highlight.start.chapter), !pages.isEmpty else {
                    anchor = previous
                    return
                }
            }
            guard let pager else { return }
            var target = ReadingLayout.pageIndex(for: highlight.start, in: pages)
            if dual { target = spreadStart(for: target) }
            if target != currentIndex {
                let direction: UIPageViewController.NavigationDirection = target > currentIndex ? .forward : .reverse
                anchor = highlight.start; currentIndex = target
                pager.setViewControllers(controllers(at: target), direction: direction, animated: false)
                committed?(highlight.start); reportVisible()
            }
        }
        pager?.viewControllers?.forEach { controller in
            if let leaf = controller as? PaperController { leaf.speechHighlight = highlight }
            (controller as? SpreadController)?.leaves.forEach { $0.speechHighlight = highlight }
        }
        continuous?.papers.forEach { $0.speechHighlight = highlight }
    }
    func updateImmersiveStatus(_ info: ReadingStatusInfo?) {
        guard immersiveStatus != info else { return }
        immersiveStatus = info
        for leaf in paperLeaves.allObjects { leaf.statusInfo = info }
    }
    private func updatePaperAppearance() {
        let image = options.backgroundImage
        if backdrop.image !== image { backdrop.image = image }
        backdrop.alpha = min(1, max(0, options.backgroundImageOpacity)); backdrop.isHidden = image == nil
        view.backgroundColor = options.paper
        continuous?.backgroundColor = image == nil ? options.paper : .clear
        continuous?.papers.forEach { $0.backgroundColor = image == nil ? options.paper : .clear; $0.isOpaque = image == nil }
        for leaf in paperLeaves.allObjects {
            leaf.backgroundImage = image; leaf.backgroundOpacity = options.backgroundImageOpacity
            leaf.footerInk = options.ink
            leaf.footerText = pageInfo(for: leaf.index)
        }
    }
    private func reportLayoutFailure(_ error: Error) {
        chapterLoadFailed = true
        let callback = failed
        DispatchQueue.main.async { callback?(error) }
    }

    private func preparePages(around chapter: Int, in rect: CGRect) -> [ReadingPage]? {
        do {
            let prepared = try paging.prepare(around: chapter, in: rect, using: chapterLayouts)
            return prepared.isEmpty ? nil : prepared
        } catch {
            reportLayoutFailure(error)
            return nil
        }
    }

    private func ensurePagingBefore(_ index: Int, count: Int) {
        do {
            let prefix = try paging.prepend(before: index, count: count, using: chapterLayouts)
            guard !prefix.isEmpty else { return }
            pages.insert(contentsOf: prefix, at: 0)
            currentIndex += prefix.count
            // UIKit may also cache controllers outside the visible spread.
            for leaf in paperLeaves.allObjects { leaf.index += prefix.count }
        } catch { reportLayoutFailure(error) }
    }

    private func ensurePagingThrough(_ index: Int) {
        do {
            let suffix = try paging.append(through: index, existing: pages.count, using: chapterLayouts)
            pages.append(contentsOf: suffix)
        } catch { reportLayoutFailure(error) }
    }

    func pageInfo(for index: Int) -> String {
        guard pages.indices.contains(index) else { return "" }
        let chapter = pages[index].chapter
        let first = pages.firstIndex(where: {$0.chapter == chapter}) ?? index
        let last = pages.lastIndex(where: {$0.chapter == chapter}) ?? index
        return L("reader.page_info", index-first+1, last-first+1)
    }
    private func rebuildIfNeeded() {
        guard view.window != nil else { return }
        let size = view.bounds.size
        guard size.width > 100 && size.height > 100 else { return }
        guard size != lastSize || layoutOptions != options.textLayoutOptions else { return }
        if transitioning { return }
        if let viewport = continuous, (viewport.isDragging || viewport.isDecelerating),
           size == lastSize, layoutOptions?.nativeRevision != options.nativeRevision { return }
        chapterLoadFailed = false
        let sizeChanged = size != lastSize
        lastSize = size; layoutOptions = options.textLayoutOptions
        view.backgroundColor = options.paper
        // Freeze safe-area and header budgets for this size. Hiding system or app
        // chrome must never repaginate; only actual size/options changes do so.
        let screenSafe = view.window?.safeAreaInsets ?? view.safeAreaInsets
        if sizeChanged {
            verticalInset = max(68, max(screenSafe.top, screenSafe.bottom) + 24)
            // Floating controls overlay the paper; keep equal body margins even
            // while chrome is hidden. Chrome visibility must not repaginate.
            contentTopInset = verticalInset
            horizontalInset = max(screenSafe.left, screenSafe.right)
            footerSafeBottom = screenSafe.bottom
        }
        let contentWidth = size.width - horizontalInset * 2
        dual = options.readingMode != .scroll && ReadingSpread.columns(width: contentWidth, height: size.height, margin: options.pageMargin, fontSize: options.fontSize, forceSingleColumn: options.forceSingleColumn) == 2
        let leafWidth = dual ? contentWidth / 2 : contentWidth
        let textWidth = min(options.readingMode == .scroll ? options.fontSize * 34 : 620, leafWidth - options.pageMargin * 2)
        let textRect = CGRect(x: (leafWidth-textWidth)/2, y: verticalInset, width: textWidth, height: max(60, size.height-contentTopInset-verticalInset))
        if options.readingMode == .scroll {
            let sameGeometry = scrolling.configure(rect: textRect, using: chapterLayouts)
            let pixelY = sameGeometry && !scrollReset ? scrollAnchorPixelY() : 24
            scrollReset = false
            guard prepareScrollWindow(around: anchor.chapter, target: anchor, viewport: scrollFrame.size) else { return }
            restoringScroll = true
            if let old = pager {
                old.dataSource = nil; old.delegate = nil; old.willMove(toParent: nil)
                old.view.removeFromSuperview(); old.removeFromParent(); pager = nil
            }
            let table: ReadingScrollViewport
            if let existing = continuous { table = existing; table.frame = scrollFrame }
            else {
                pages.removeAll()
                table = ReadingScrollViewport(frame: scrollFrame)
                table.delegate = self
                table.contentInsetAdjustmentBehavior = .never
                table.showsVerticalScrollIndicator = false
                continuous = table; view.addSubview(table)
                let tap = UITapGestureRecognizer(target: self, action: #selector(centerTapped))
                tap.delegate = self; tap.cancelsTouchesInView = false; table.addGestureRecognizer(tap)
            }
            table.backgroundColor = options.backgroundImage == nil ? options.paper : .clear
            displayScrollWindow(target: anchor, pixelY: pixelY, table: table)
            return
        }
        guard let preparedPages = preparePages(around: anchor.chapter, in: textRect) else { return }
        continuous?.delegate = nil
        continuous?.removeFromSuperview()
        continuous = nil
        scrolling.reset()
        pages = preparedPages
        currentIndex = ReadingLayout.pageIndex(for: anchor, in: pages)
        if dual { currentIndex = spreadStart(for: currentIndex) }
        if let old = pager {
            old.dataSource = nil; old.delegate = nil
            old.willMove(toParent: nil); old.view.removeFromSuperview(); old.removeFromParent()
        }
        pager = nil
        let controller = UIPageViewController(transitionStyle: options.sliding ? .scroll : .pageCurl, navigationOrientation: .horizontal, options: options.sliding ? nil : [.spineLocation: NSNumber(value: dual ? UIPageViewController.SpineLocation.mid.rawValue : UIPageViewController.SpineLocation.min.rawValue)])
        controller.isDoubleSided = dual && !options.sliding
        controller.dataSource = options.readingMode.customTransition ? nil : self; controller.delegate = self
        pager = controller
        addChild(controller); controller.view.frame = readerFrame
        controller.view.backgroundColor = options.paper
        view.addSubview(controller.view); controller.didMove(toParent: self)
        controller.setViewControllers(controllers(at: currentIndex), direction: .forward, animated: false)
        let tap = UITapGestureRecognizer(target: self, action: #selector(centerTapped))
        tap.delegate = self; tap.cancelsTouchesInView = false
        controller.view.addGestureRecognizer(tap)
        if options.readingMode.customTransition {
            for direction in [UISwipeGestureRecognizer.Direction.left, .right] {
                let swipe = UISwipeGestureRecognizer(target: self, action: #selector(customSwiped))
                swipe.direction = direction; swipe.delegate = self
                controller.view.addGestureRecognizer(swipe)
            }
        }
        reportVisible()
    }
    private func leaf(_ index: Int) -> PaperController {
        ensurePagingThrough(index)
        let page = pages.indices.contains(index) ? pages[index] : nil
        let leaf = PaperController(index: index, page: page, paper: options.paper, selected: { [weak self] in self?.selected?($0) })
        leaf.accessibleTurn = { [weak self] forward in self?.turnSpread(forward: forward) ?? false }
        leaf.publicationNote = publicationNote; leaf.publicationLink = publicationLink; leaf.publicationEvent = publicationEvent
        leaf.speechHighlight = speechHighlight
        leaf.footerText = pageInfo(for: index)
        leaf.footerInk = options.ink; leaf.footerSafeBottom = footerSafeBottom
        leaf.statusInfo = immersiveStatus
        leaf.backgroundImage = options.backgroundImage; leaf.backgroundOpacity = options.backgroundImageOpacity
        paperLeaves.add(leaf)
        return leaf
    }
    private func spreadStart(for index: Int) -> Int {
        paging.spreadStart(for: index)
    }
    private func controllers(at index: Int) -> [UIViewController] {
        if dual && index == 0 && paging.parity == 1 {
            return options.sliding ? [SpreadController(index: 0, leaves: [leaf(0)])] : [leaf(-1), leaf(0)]
        }
        if dual && options.sliding { return [SpreadController(index: index, leaves: [leaf(index), leaf(index + 1)])] }
        return dual ? [leaf(index), leaf(index + 1)] : [leaf(index)]
    }
    private var leafCount: Int { dual ? pages.count + (pages.count + paging.parity) % 2 : pages.count }
    func pageViewController(_ pageViewController: UIPageViewController, viewControllerBefore viewController: UIViewController) -> UIViewController? {
        guard pageViewController === pager else { return nil }
        if let spread = viewController as? SpreadController {
            ensurePagingBefore(spread.index, count: 2)
            return spread.index > 0 ? controllers(at: max(0,spread.index-2)).first : nil
        }
        guard let leaf = viewController as? PaperController else { return nil }
        ensurePagingBefore(leaf.index, count: 1)
        return leaf.index > 0 || (dual && leaf.index == 0 && paging.parity == 1) ? self.leaf(leaf.index-1) : nil
    }
    func pageViewController(_ pageViewController: UIPageViewController, viewControllerAfter viewController: UIViewController) -> UIViewController? {
        guard pageViewController === pager else { return nil }
        if let spread = viewController as? SpreadController {
            let next = spread.index + spread.leaves.count
            ensurePagingThrough(next)
            return next < pages.count ? controllers(at: next).first : nil
        }
        guard let leaf = viewController as? PaperController else { return nil }
        ensurePagingThrough(leaf.index+1)
        return leaf.index+1 < leafCount ? self.leaf(leaf.index+1) : nil
    }
    func pageViewController(_ pageViewController: UIPageViewController, willTransitionTo pendingViewControllers: [UIViewController]) {
        guard pageViewController === pager else { return }
        transitions.begin()
        turning?()
    }

    func pageViewController(_ pageViewController: UIPageViewController, didFinishAnimating finished: Bool,
                            previousViewControllers: [UIViewController], transitionCompleted completed: Bool) {
        finishTurn(in: pageViewController, completed: completed)
    }

    private func finishTurn(in controller: UIPageViewController, completed: Bool, announce: Bool = false) {
        guard controller === pager else { return }
        transitions.end()
        defer {
            rebuildIfNeeded()
            applyQueuedNavigation()
        }
        let indices = controller.viewControllers?.compactMap {
            ($0 as? PaperController)?.index ?? ($0 as? SpreadController)?.index
        } ?? []
        guard let next = ReadingLayout.completedAnchor(completed: completed, visible: indices, pages: pages),
              let index = indices.filter({ pages.indices.contains($0) }).min() else { return }
        currentIndex = index
        anchor = next
        committed?(next)
        reportVisible()
        trimPagingWindow()
        if announce && UIAccessibility.isVoiceOverRunning {
            UIAccessibility.post(notification: .pageScrolled, argument: pageInfo(for: currentIndex))
        }
    }

    private func trimPagingWindow() {
        if options.readingMode != .scroll && paging.trim(around: anchor.chapter, pages: pages, chapterCount: book.chapters.count) {
            layoutOptions = nil
        }
    }
    private func reportVisible() {
        guard pages.indices.contains(currentIndex) else { return }
        let count = dual && !(currentIndex == 0 && paging.parity == 1) ? 2 : 1
        let visibleEnd=min(pages.count,currentIndex+count)
        let firstPages=Array(pages[currentIndex..<visibleEnd])
        let imagesReady=firstPages.allSatisfy {BookTypesetter.prefetch($0)}
        if !firstContentReported && !imagesReady {
            initialVisibilityPending?.cancel()
            let retry=DispatchWorkItem { [weak self] in self?.reportVisible() }
            initialVisibilityPending=retry
            DispatchQueue.main.asyncAfter(deadline:.now()+0.016,execute:retry)
            return
        }
        firstContentReported=true
        for index in max(0,currentIndex-1)..<min(pages.count,currentIndex+4) { _ = BookTypesetter.prefetch(pages[index]) }
        let current = anchor
        let label = pageInfo(for: currentIndex)
        let callback = visible
        DispatchQueue.main.async { callback?(current, label) }
    }
    private func scrollAnchorPixelY() -> CGFloat {
        guard let table = continuous, scrolling.pages.indices.contains(currentIndex) else { return 24 }
        return table.rectForRow(at: IndexPath(row: currentIndex, section: 0)).minY + scrolling.map(currentIndex).verticalOffset(for: anchor) - table.contentOffset.y
    }
    private func prepareScrollWindow(around chapter: Int, target: ReadingAnchor, viewport: CGSize) -> Bool {
        pendingWarmup?.cancel()
        do {
            try scrolling.rebuild(around: chapter, target: target, viewport: viewport, using: chapterLayouts)
            return !scrolling.pages.isEmpty
        } catch {
            reportLayoutFailure(error)
            return false
        }
    }

    private func changeScrollWindow(around chapter: Int, target: ReadingAnchor, pixelY: CGFloat, table: ReadingScrollViewport) {
        guard prepareScrollWindow(around: chapter, target: target, viewport: table.bounds.size) else { return }
        displayScrollWindow(target: target, pixelY: pixelY, table: table)
    }

    private func displayScrollWindow(target: ReadingAnchor, pixelY: CGFloat, table: ReadingScrollViewport) {
        restoringScroll = true
        pages = scrolling.pages
        table.contentInset.top = scrolling.topInset
        table.contentSize = CGSize(width: table.bounds.width, height: scrolling.contentHeight(viewport: table.bounds.height))
        table.configure(pages: pages, frames: scrolling.frames) { [weak self] row, surface in
            guard let self, self.scrolling.pages.indices.contains(row) else { return }
            surface.page = self.scrolling.pages[row]
            surface.cachedFrame = self.scrolling.map(row).frame
            surface.backgroundColor = self.options.backgroundImage == nil ? self.options.paper : .clear
            surface.isOpaque = self.options.backgroundImage == nil
            surface.selected = self.selected; surface.speechHighlight = self.speechHighlight
            surface.publicationAccessibilityActions(note: self.publicationNote, link: self.publicationLink, action: self.publicationEvent)
        }
        restoreScroll(target, in: table, pixelY: pixelY)
        scheduleWarmup()
    }
    private func scheduleWarmup() {
        pendingWarmup?.cancel()
        let center = scrolling.center
        let work = DispatchWorkItem { [weak self] in
            guard let self, self.options.readingMode == .scroll, self.scrolling.center == center,
                  let table = self.continuous, !table.isDragging, !table.isDecelerating else { return }
            self.scrolling.warmNeighbors(using: self.chapterLayouts)
        }
        pendingWarmup = work; DispatchQueue.main.asyncAfter(deadline: .now() + 0.2, execute: work)
    }
    private func restoreScroll(_ target: ReadingAnchor, in table: ReadingScrollViewport, pixelY: CGFloat = 24) {
        guard !scrolling.pages.isEmpty else { return }
        restoringScroll = true
        currentIndex = ReadingLayout.pageIndex(for: target, in: scrolling.pages); anchor = target
        let row = table.rectForRow(at: IndexPath(row: currentIndex, section: 0))
        let y = row.minY + scrolling.map(currentIndex).verticalOffset(for: target) - pixelY
        let minY = -table.adjustedContentInset.top
        let maxY = max(minY, table.contentSize.height - table.bounds.height + table.adjustedContentInset.bottom)
        // Adjust the origin without starting a new scroll animation during a window shift.
        let nextY = min(maxY, max(minY, y))
        if abs(table.bounds.origin.y - nextY) > 0.5 { table.bounds.origin.y = nextY }
        restoredScrollOffset = table.bounds.origin.y
        restoringScroll = false; reportVisible()
    }
    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        pendingWarmup?.cancel(); continuous?.startDisplayUpdates(); turning?()
    }
    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        continuous?.renderVisibleRows()
        if let restoredScrollOffset, abs(scrollView.contentOffset.y - restoredScrollOffset) < 0.5 { return }
        restoredScrollOffset = nil
        guard !restoringScroll, let table = continuous, scrollView === table,
              let path = table.indexPathForRow(at: CGPoint(x: 1, y: max(0, table.contentOffset.y + 24))) else { return }
        guard scrolling.pages.indices.contains(path.row) else { return }
        let row = table.rectForRow(at: path)
        let next = scrolling.map(path.row).anchor(at: max(0, table.contentOffset.y + 24 - row.minY))
        let refill = scrolling.needsRefill(bounds: table.bounds, chapterCount: book.chapters.count)
        guard next != anchor || refill else { return }
        if next != anchor {
            currentIndex = path.row; anchor = next
            flushScrollPosition(); reportVisible()
        }
        if next.chapter != scrolling.center || refill {
            let pixelY = scrollAnchorPixelY()
            changeScrollWindow(around: next.chapter, target: next, pixelY: pixelY, table: table)
        }
    }
    @objc private func flushScrollPosition() {
        // CoreStore serializes disk writes. Capture each changed line before remote progress can overtake it.
        guard options.readingMode == .scroll, anchor != lastSavedScrollAnchor else { return }
        lastSavedScrollAnchor = anchor; committed?(anchor)
    }
    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { continuous?.stopDisplayUpdates(); flushScrollPosition(); rebuildIfNeeded(); scheduleWarmup() }
    }
    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { continuous?.stopDisplayUpdates(); flushScrollPosition(); rebuildIfNeeded(); scheduleWarmup() }
    func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) { flushScrollPosition(); rebuildIfNeeded(); scheduleWarmup() }
    @objc private func centerTapped(_ gesture: UITapGestureRecognizer) {
        if activatePublication(at:gesture.location(in:view),in:view) { return }
        let x = gesture.location(in: view).x / view.bounds.width
        if pager != nil && options.sliding && (x < 0.32 || x > 0.68) { turnSpread(forward: x > 0.68) }
        else { toggleTools?() }
    }
    func activatePublication(at point:CGPoint,in root:UIView)->Bool {
        guard !root.isHidden,root.alpha>0.01,root.bounds.contains(point) else{return false}
        if let paper=root as? PaperSurface {
            if let (chapter,href)=paper.note(at:point){publicationNote?(chapter,href);return true}
            if let (chapter,node)=paper.action(at:point){publicationEvent?(chapter,node);return true}
            if let (chapter,href)=paper.link(at:point){publicationLink?(chapter,href);return true}
        }
        for child in root.subviews.reversed() where activatePublication(at:child.convert(point,from:root),in:child) {return true}
        return false
    }
    @objc private func customSwiped(_ gesture: UISwipeGestureRecognizer) {
        guard gesture.state == .ended else {return}
        turnSpread(forward: gesture.direction == .left)
    }
    @discardableResult func turnSpread(forward: Bool) -> Bool {
        guard let pager, !transitioning else { return false }
        chapterLoadFailed = false
        var step = dual ? 2 : 1
        if forward && dual && currentIndex == 0 && paging.parity == 1 { step = 1 }
        if forward { ensurePagingThrough(currentIndex+step) }
        else { ensurePagingBefore(currentIndex, count: step) }
        guard !chapterLoadFailed else {return false}
        let next = forward ? currentIndex + step : max(0, currentIndex - step)
        guard next != currentIndex else { return false }
        guard pages.indices.contains(next) else { return false }
        transitions.begin()
        turning?()
        transitions.display(controllers(at: next), in: pager, container: view,
                            mode: options.readingMode, forward: forward, operation: .turn) { [weak self, weak pager] completed in
            guard let self, let pager else { return }
            self.finishTurn(in: pager, completed: completed, announce: true)
        }
        return true
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        var target=touch.view
        while let value=target {
            if let paper=value as? PaperSurface, (paper.action(at:touch.location(in:paper)) != nil || paper.note(at:touch.location(in:paper)) != nil) {return true}
            target=value.superview
        }
        let x = touch.location(in: view).x / view.bounds.width
        return (pager != nil && options.sliding) || (x >= 0.32 && x <= 0.68)
    }
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer) -> Bool { true }
}

final class SpreadController: UIViewController {
    var index: Int { leaves.first?.index ?? 0 }
    let leaves: [PaperController]
    init(index: Int, leaves: [PaperController]) { self.leaves = leaves; super.init(nibName: nil, bundle: nil) }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func viewDidLoad() {
        super.viewDidLoad()
        for leaf in leaves { addChild(leaf); view.addSubview(leaf.view); leaf.didMove(toParent: self) }
    }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        for (offset, leaf) in leaves.enumerated() { leaf.view.frame = CGRect(x: CGFloat(leaves.count == 1 ? 1 : offset) * view.bounds.width / 2, y: 0, width: view.bounds.width / 2, height: view.bounds.height) }
    }
}

final class PaperController: UIViewController {
    private var surface: PaperSurface?
    var accessibleTurn: ((Bool) -> Bool)?
    var publicationNote: ((Int, String) -> Void)?
    var publicationLink: ((Int, String) -> Void)?
    var publicationEvent: ((Int, Int) -> Void)?
    // This label belongs to the leaf, so UIKit curls/slides and cover snapshots
    // carry the outgoing and incoming page numbers with their own paper.
    let pageFooter = UILabel()
    let immersiveFooter = PaperImmersiveStatus()
    var statusInfo: ReadingStatusInfo? { didSet { if oldValue != statusInfo { immersiveFooter.update(statusInfo, ink: footerInk) } } }
    var footerText = "" { didSet { guard oldValue != footerText else { return }; pageFooter.text = footerText; pageFooter.isHidden = footerText.isEmpty; surface?.accessibilityValue = footerText } }
    var footerInk: UIColor = .secondaryLabel { didSet { pageFooter.textColor = footerInk.withAlphaComponent(0.38); immersiveFooter.update(statusInfo, ink: footerInk) } }
    var footerSafeBottom: CGFloat = 0
    var index: Int
    let page: ReadingPage?
    let paper: UIColor
    var backgroundImage: UIImage? { didSet { surface?.backgroundImage = backgroundImage } }
    var backgroundOpacity = 0.22 { didSet { surface?.backgroundImageOpacity = backgroundOpacity } }
    let selected: (SelectedPassage) -> Void
    var speechHighlight: SpeechHighlight? {
        didSet { surface?.speechHighlight = speechHighlight }
    }
    init(index: Int, page: ReadingPage?, paper: UIColor, selected: @escaping (SelectedPassage) -> Void) {
        self.index = index; self.page = page; self.paper = paper; self.selected = selected
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func loadView() {
        let surface = PaperSurface()
        self.surface = surface
        surface.page = page; surface.backgroundColor = paper; surface.selected = selected
        surface.backgroundImage = backgroundImage; surface.backgroundImageOpacity = backgroundOpacity
        surface.speechHighlight = speechHighlight
        surface.isAccessibilityElement = page != nil
        surface.accessibilityIdentifier = "reading-page-\(index)"
        surface.accessibleTurn = accessibleTurn
        surface.publicationAccessibilityActions(note: publicationNote, link: publicationLink, action: publicationEvent)
        if page != nil {
            surface.accessibilityCustomActions = [
                UIAccessibilityCustomAction(name: L("reader.next_page")) { [weak surface] _ in surface?.accessibleTurn?(true) ?? false },
                UIAccessibilityCustomAction(name: L("reader.previous_page")) { [weak surface] _ in surface?.accessibleTurn?(false) ?? false }
            ] + (surface.accessibilityCustomActions ?? [])
        }
        if let page { surface.accessibilityLabel = BookTypesetter.accessibilityText(page.text.attributedSubstring(from:NSRange(location:page.range.location,length:page.range.length))) }
        if page?.surfaceHeight != nil {
            let scroll = UIScrollView()
            scroll.contentInsetAdjustmentBehavior = .never; scroll.backgroundColor = paper
            scroll.addSubview(surface); view = scroll
        } else { view = surface }
        pageFooter.text = footerText; pageFooter.isHidden = footerText.isEmpty
        pageFooter.font = .monospacedDigitSystemFont(ofSize: 12, weight: .regular)
        pageFooter.textColor = footerInk.withAlphaComponent(0.38)
        pageFooter.textAlignment = .right
        pageFooter.isUserInteractionEnabled = false; pageFooter.isAccessibilityElement = false
        pageFooter.accessibilityIdentifier = "reading-page-footer"
        surface.accessibilityValue = footerText
        pageFooter.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(pageFooter)
        immersiveFooter.translatesAutoresizingMaskIntoConstraints = false
        immersiveFooter.update(statusInfo, ink: footerInk); view.addSubview(immersiveFooter)
        // The overflow fallback may scroll its body; its footer stays on the
        // page viewport while still participating in the outer page turn.
        let guide: UILayoutGuide = (view as? UIScrollView)?.frameLayoutGuide ?? view.layoutMarginsGuide
        let trailing = view is UIScrollView ? guide.trailingAnchor : view.trailingAnchor
        let bottom = view is UIScrollView ? guide.bottomAnchor : view.bottomAnchor
        NSLayoutConstraint.activate([
            pageFooter.trailingAnchor.constraint(equalTo: trailing, constant: -16),
            pageFooter.bottomAnchor.constraint(equalTo: bottom, constant: -max(0, footerSafeBottom)-8),
            pageFooter.leadingAnchor.constraint(greaterThanOrEqualTo: view.leadingAnchor, constant: 16),
            immersiveFooter.leadingAnchor.constraint(equalTo: view is UIScrollView ? guide.leadingAnchor : view.leadingAnchor, constant: 16),
            immersiveFooter.bottomAnchor.constraint(equalTo: pageFooter.bottomAnchor)
        ])
    }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if let scroll = view as? UIScrollView, let surface, let page {
            let height = max(view.bounds.height, page.textRect.maxY + 32)
            surface.frame = CGRect(x:0,y:0,width:view.bounds.width,height:height)
            scroll.contentSize = surface.bounds.size
        }
    }
}
final class PaperSurface: UIView, UIGestureRecognizerDelegate {
    var accessibleTurn: ((Bool) -> Bool)?
    override func accessibilityScroll(_ direction: UIAccessibilityScrollDirection) -> Bool {
        guard let accessibleTurn else { return super.accessibilityScroll(direction) }
        switch direction {
        case .left, .next: return accessibleTurn(true)
        case .right, .previous: return accessibleTurn(false)
        default: return super.accessibilityScroll(direction)
        }
    }
    func publicationAccessibilityActions(note: ((Int, String) -> Void)?, link: ((Int, String) -> Void)?, action: ((Int, Int) -> Void)?) {
        guard let page else { accessibilityCustomActions = []; return }
        let range = NSRange(location: page.range.location, length: page.range.length)
        var actions = [UIAccessibilityCustomAction]()
        for key in [BookTypesetter.noteKey, BookTypesetter.linkKey, BookTypesetter.actionKey] {
            page.text.enumerateAttribute(key, in: range) { value, span, _ in
                guard value != nil else { return }
                // Footnote links also carry a normal link: expose one action.
                if key == BookTypesetter.linkKey && page.text.attribute(BookTypesetter.noteKey, at: span.location, effectiveRange: nil) != nil { return }
                let text = BookTypesetter.accessibilityText(page.text.attributedSubstring(from: span)).trimmingCharacters(in: .whitespacesAndNewlines)
                if key == BookTypesetter.noteKey, let href = value as? String, let note {
                    actions.append(UIAccessibilityCustomAction(name: L("reader.publication_note") + ": " + (text.isEmpty ? href : text)) { _ in note(page.chapter, href); return true })
                } else if key == BookTypesetter.linkKey, let href = value as? String, let link {
                    actions.append(UIAccessibilityCustomAction(name: L("toolbar.open") + ": " + (text.isEmpty ? href : text)) { _ in link(page.chapter, href); return true })
                } else if key == BookTypesetter.actionKey, let node = value as? Int, let action, !text.isEmpty {
                    actions.append(UIAccessibilityCustomAction(name: text) { _ in action(page.chapter, node); return true })
                }
            }
        }
        accessibilityCustomActions = actions
    }
    var page: ReadingPage? { didSet { cachedFrame = nil; setNeedsDisplay() } }
    var cachedFrame: CTFrame?
    var backgroundImage: UIImage? { didSet { if oldValue !== backgroundImage { setNeedsDisplay() } } }
    var backgroundImageOpacity = 0.22 { didSet { if oldValue != backgroundImageOpacity { setNeedsDisplay() } } }
    var selected: ((SelectedPassage) -> Void)?
    var speechHighlight: SpeechHighlight? { didSet { if oldValue != speechHighlight { setNeedsDisplay() } } }
    private var selection: NSRange?
    private var firstIndex = 0
    override init(frame: CGRect) {
        super.init(frame: frame)
        NotificationCenter.default.addObserver(self, selector: #selector(illustrationLoaded), name: BookTypesetter.illustrationReady, object: nil)
        let press = UILongPressGestureRecognizer(target: self, action: #selector(selectText(_:))); press.minimumPressDuration = 0.4; press.delegate = self; addGestureRecognizer(press)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldBeRequiredToFailBy otherGestureRecognizer: UIGestureRecognizer) -> Bool {
        // A held selection wins over the ancestor pager's curl/pan gestures.
        // A normal swipe fails the long press on movement and turns as usual.
        guard gestureRecognizer is UILongPressGestureRecognizer, let ancestor = otherGestureRecognizer.view,
              ancestor !== self else {return false}
        return isDescendant(of:ancestor)
    }
    deinit { NotificationCenter.default.removeObserver(self) }
    @objc private func illustrationLoaded() { setNeedsDisplay() }
    private func frame(_ page: ReadingPage) -> CTFrame {
        if let cachedFrame { return cachedFrame }
        let value = CTFramesetterCreateFrame(page.framesetter ?? CTFramesetterCreateWithAttributedString(page.text), page.range, CGPath(rect: page.textRect, transform: nil), nil)
        cachedFrame = value; return value
    }
    private func index(at point: CGPoint, page: ReadingPage) -> Int? {
        let painted=CGRect(x:page.textRect.minX,y:bounds.height-page.textRect.maxY,width:page.textRect.width,height:page.textRect.height)
        guard painted.insetBy(dx: -8, dy: -8).contains(point) else { return nil }
        let frame = frame(page), lines = CTFrameGetLines(frame) as! [CTLine]
        var origins = Array(repeating: CGPoint.zero, count: lines.count); CTFrameGetLineOrigins(frame, CFRange(location: 0, length: 0), &origins)
        let local = CGPoint(x: point.x-page.textRect.minX, y: bounds.height-point.y-page.textRect.minY)
        guard let nearest = lines.indices.min(by: { abs(origins[$0].y-local.y) < abs(origins[$1].y-local.y) }) else { return nil }
        let line = lines[nearest]
        var ascent:CGFloat=0,descent:CGFloat=0
        let width=CTLineGetTypographicBounds(line,&ascent,&descent,nil)
        let x=local.x-origins[nearest].x,y=local.y-origins[nearest].y
        guard x >= -4,x <= width+4,y >= -descent-4,y <= ascent+4 else{return nil}
        let result = CTLineGetStringIndexForPosition(line, CGPoint(x: local.x-origins[nearest].x, y: 0))
        return result == kCFNotFound ? nil : min(page.range.location+page.range.length-1, max(page.range.location,result))
    }
    func note(at point:CGPoint)->(Int,String)? {
        guard let page,let index=index(at:point,page:page),index>=0,index<page.text.length,let href=page.text.attribute(BookTypesetter.noteKey,at:index,effectiveRange:nil) as? String else{return nil}
        return(page.chapter,href)
    }
    func link(at point:CGPoint)->(Int,String)? {
        guard let page,let index=index(at:point,page:page),index>=0,index<page.text.length,
              let href=page.text.attribute(BookTypesetter.linkKey,at:index,effectiveRange:nil) as? String else{return nil}
        return(page.chapter,href)
    }
    func action(at point:CGPoint)->(Int,Int)? {
        guard let page, let index=index(at:point,page:page), index>=0,index<page.text.length,
              let node=page.text.attribute(BookTypesetter.actionKey,at:index,effectiveRange:nil) as? Int else {return nil}
        return (page.chapter,node)
    }
    @objc private func selectText(_ gesture: UILongPressGestureRecognizer) {
        guard let page else { return }
        let text = page.text.string as NSString
        switch gesture.state {
        case .began:
            guard let at = index(at: gesture.location(in: self), page: page) else { return }
            if page.text.attribute(BookTypesetter.imageKey,at:at,effectiveRange:nil) != nil{return}
            firstIndex = at
            let range = text.rangeOfComposedCharacterSequence(at: at)
            selection = range
            // Select a word initially; dragging after holding extends to any range on this page.
            page.text.string.enumerateSubstrings(in: page.text.string.startIndex..<page.text.string.endIndex, options: .byWords) { _, range, _, stop in
                let word = NSRange(range, in: page.text.string)
                if NSLocationInRange(at,word) && word.location >= page.range.location && NSMaxRange(word) <= page.range.location+page.range.length { self.selection = word; stop = true }
            }
        case .changed:
            if let at = index(at: gesture.location(in: self), page: page) { selection = text.rangeOfComposedCharacterSequences(for: NSRange(location: min(firstIndex,at), length: abs(at-firstIndex)+1)) }
        case .ended:
            if let range = selection, range.length > 0 {
                let end = NSMaxRange(range)
                let startAnchor = page.content.anchor(chapter: page.chapter, at: range.location)
                let endAnchor = page.content.anchor(chapter: page.chapter, at: end)
                if startAnchor.block < endAnchor.block || startAnchor.block == endAnchor.block && startAnchor.charOffset < endAnchor.charOffset {
                    selected?(.init(start: startAnchor, end: endAnchor, text: text.substring(with: range)))
                }
            }
            selection = nil
        default: selection = nil
        }
        setNeedsDisplay()
    }
    override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext() else { return }
        if let image = backgroundImage, page?.surfaceHeight == nil {
            let scale = max(bounds.width / image.size.width, bounds.height / image.size.height)
            let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
            image.draw(in: CGRect(x: (bounds.width - size.width) / 2, y: (bounds.height - size.height) / 2, width: size.width, height: size.height), blendMode: .normal, alpha: min(1, max(0, backgroundImageOpacity)))
        }
        guard let page else { return }
        context.textMatrix = .identity
        context.translateBy(x: 0, y: bounds.height); context.scaleBy(x: 1, y: -1)
        let frame = frame(page)
        let lines = CTFrameGetLines(frame) as! [CTLine]
        var origins = Array(repeating: CGPoint.zero, count: lines.count); CTFrameGetLineOrigins(frame, CFRange(location: 0,length: 0), &origins)
        let origin = CTFrameGetPath(frame).boundingBox.origin
        for (i,line) in lines.enumerated() {
            let lineRange = CTLineGetStringRange(line)
            let range = NSRange(location: lineRange.location, length: lineRange.length)
            page.text.enumerateAttribute(NSAttributedString.Key("ReaderHighlight"), in: range) { value, range, _ in
                if let color = value as? UIColor { self.paint(range, color: color, line: line, origin: CGPoint(x: origin.x+origins[i].x,y: origin.y+origins[i].y), context: context) }
            }
            if let highlight = speechHighlight, highlight.start.chapter == page.chapter {
                let begin = page.content.utf16(for: highlight.start), end = page.content.utf16(for: highlight.end)
                if end > begin {
                    let overlap = NSIntersectionRange(range, NSRange(location: begin, length: end - begin))
                    if overlap.length > 0 { paint(overlap, color: UIColor.systemBlue.withAlphaComponent(0.18), line: line, origin: CGPoint(x: origin.x + origins[i].x, y: origin.y + origins[i].y), context: context) }
                }
            }
            if let selection { let overlap = NSIntersectionRange(range, selection); if overlap.length > 0 { paint(overlap, color: UIColor.systemBlue.withAlphaComponent(0.25), line: line, origin: CGPoint(x:origin.x+origins[i].x,y:origin.y+origins[i].y), context: context) } }
        }
        CTFrameDraw(frame, context)
        BookTypesetter.drawImages(frame: frame, context: context)
    }
}

extension PaperSurface {
    fileprivate func paint(_ range: NSRange, color: UIColor, line: CTLine, origin: CGPoint, context: CGContext) {
        let x = CTLineGetOffsetForStringIndex(line, range.location, nil), end = CTLineGetOffsetForStringIndex(line, NSMaxRange(range), nil)
        var ascent: CGFloat = 0, descent: CGFloat = 0; _ = CTLineGetTypographicBounds(line, &ascent, &descent, nil)
        context.setFillColor(color.cgColor); context.fill(CGRect(x:origin.x+x,y:origin.y-descent,width:max(0,end-x),height:ascent+descent))
    }
}

// Virtualizes paper rows without resetting UIScrollView's pan/deceleration state.
final class ReadingScrollViewport: UIScrollView {
    private var pages: [ReadingPage] = []
    private var frames: [CGRect] = []
    private var surfaces: [String: PaperSurface] = [:]
    private var prepare: ((Int, PaperSurface) -> Void)?
    private var displayLink: CADisplayLink?
    private lazy var displayTarget = ReadingScrollDisplayTarget(self)
    private(set) var trackingDisplayTicks = 0
    var papers: [PaperSurface] { Array(surfaces.values) }
    var updatingDuringDrag: Bool { displayLink != nil }
    func startDisplayUpdates() {
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: displayTarget, selector: #selector(ReadingScrollDisplayTarget.tick))
        // UIKit tracks a held finger in UITrackingRunLoopMode. Drawing new rows
        // must continue there, including when a layout pass is deferred.
        link.add(to: .main, forMode: .common); displayLink = link
    }
    func stopDisplayUpdates() { displayLink?.invalidate(); displayLink = nil }
    func renderVisibleRows() { render(refresh: false) }
    fileprivate func displayTick() { trackingDisplayTicks += 1; renderVisibleRows() }
    override func didMoveToWindow() { super.didMoveToWindow(); if window == nil { stopDisplayUpdates() } }
    deinit { displayLink?.invalidate() }
    override func accessibilityScroll(_ direction: UIAccessibilityScrollDirection) -> Bool {
        let delta: CGFloat
        switch direction {
        case .down, .next: delta = bounds.height * 0.85
        case .up, .previous: delta = -bounds.height * 0.85
        default: return false
        }
        let minimum = -adjustedContentInset.top
        let maximum = max(minimum, contentSize.height - bounds.height + adjustedContentInset.bottom)
        let next = min(maximum, max(minimum, contentOffset.y + delta))
        guard abs(next - contentOffset.y) > 0.5 else { return false }
        setContentOffset(CGPoint(x: 0, y: next), animated: !UIAccessibility.isReduceMotionEnabled)
        UIAccessibility.post(notification: .pageScrolled, argument: nil)
        return true
    }
    func rectForRow(at index: IndexPath) -> CGRect { frames[index.row] }
    func indexPathForRow(at point: CGPoint) -> IndexPath? {
        var low = 0, high = frames.count
        while low < high {
            let middle = (low + high) / 2
            if frames[middle].maxY <= point.y { low = middle + 1 } else { high = middle }
        }
        return low < frames.count && frames[low].minY <= point.y ? IndexPath(row: low, section: 0) : nil
    }
    func configure(pages: [ReadingPage], frames: [CGRect], prepare: @escaping (Int, PaperSurface) -> Void) {
        self.pages = pages; self.frames = frames; self.prepare = prepare
        render(refresh: true)
    }
    override func layoutSubviews() { super.layoutSubviews(); render(refresh: false) }
    private func render(refresh: Bool) {
        let visible = bounds.insetBy(dx: 0, dy: -bounds.height / 2)
        var retained = Set<String>()
        var first = 0, last = frames.count
        while first < last {
            let middle = (first + last) / 2
            if frames[middle].maxY < visible.minY { first = middle + 1 } else { last = middle }
        }
        for row in first..<frames.count {
            if frames[row].minY > visible.maxY { break }
            let page = pages[row], key = "\(page.chapter)/\(page.range.location)"
            retained.insert(key)
            let existing = surfaces[key]
            let surface = existing ?? PaperSurface()
            surface.frame = frames[row]
            if existing == nil || refresh {
                prepare?(row, surface)
                surface.isAccessibilityElement = true; surface.accessibilityTraits = .staticText
                surface.accessibilityIdentifier = "reading-scroll-page-\(page.chapter)-\(page.range.location)"
                surface.accessibilityLabel = BookTypesetter.accessibilityText(page.text.attributedSubstring(from:NSRange(location:page.range.location,length:page.range.length)))
                surface.accessibilityCustomActions = [
                    UIAccessibilityCustomAction(name: L("reader.scroll_down")) { [weak self] _ in self?.accessibilityScroll(.down) ?? false },
                    UIAccessibilityCustomAction(name: L("reader.scroll_up")) { [weak self] _ in self?.accessibilityScroll(.up) ?? false }
                ] + (surface.accessibilityCustomActions ?? [])
            }
            if existing == nil {
                surfaces[key] = surface; addSubview(surface)
                // A new paper must acquire its backing contents while the pan is
                // still held, rather than waiting for a deferred UIView draw pass.
                if displayLink != nil { surface.layer.displayIfNeeded() }
            }
        }
        for key in Array(surfaces.keys) where !retained.contains(key) { surfaces.removeValue(forKey: key)?.removeFromSuperview() }
    }
}

private final class ReadingScrollDisplayTarget: NSObject {
    weak var viewport: ReadingScrollViewport?
    init(_ viewport: ReadingScrollViewport) { self.viewport = viewport }
    @objc func tick() { viewport?.displayTick() }
}
