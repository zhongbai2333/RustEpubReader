import UIKit

/// A single layout pass uses the same publication styles, highlights and corrections
/// in both presentation modes. Chapter failures never become cached empty chapters.
@MainActor
struct ReaderChapterLayouts {
    let book: PreviewBook
    let options: ReaderOptions
    let nativeStyles: [Int: [NativeStyle]]
    let annotations: ReaderAnnotations

    var count: Int { book.chapters.count }

    var signature: ReaderOptions {
        var value = options.textLayoutOptions
        // Native overrides are included in the cache's per-chapter source comparison.
        value.nativeRevision = 0
        return value
    }

    func chapterSource(_ chapter: Int) throws -> BookChapter {
        let source = try book.chapter(at: chapter)
        guard let styles = nativeStyles[chapter] else { return source }
        return BookChapter(title: source.title, blocks: source.blocks.enumerated().map { index, block in
            var value = block
            let logical = block.core_block ?? index
            value.native_style = styles.indices.contains(logical) ? styles[logical] : nil
            return value
        })
    }

    private func layoutChapter(_ source: BookChapter, chapter: Int, in rect: CGRect) -> LaidOutChapter {
        let content = BookTypesetter.chapters([source], options: options, rect: rect)[0]
        let highlights = annotations.highlights.filter { $0.chapter == chapter }
        let corrections = (annotations.corrections ?? []).filter { $0.chapter == chapter && $0.status == "accepted" }
        guard !highlights.isEmpty || !corrections.isEmpty else { return content }

        let text = NSMutableAttributedString(attributedString: content.text)
        for item in highlights {
            let begin = content.utf16(for: item.start), end = content.utf16(for: item.end)
            guard begin >= 0, end > begin, end <= text.length else { continue }
            text.addAttribute(NSAttributedString.Key("ReaderHighlight"), value: item.tint.withAlphaComponent(0.25),
                              range: NSRange(location: begin, length: end - begin))
        }
        for item in corrections {
            let at = content.utf16(for: .init(chapter: chapter, block: item.block_idx, charOffset: item.char_offset))
            let length = item.original.utf16.count
            // Keep all coordinates in the original UTF-16 space.
            guard length > 0, length == item.corrected.utf16.count, at >= 0, at <= text.length - length else { continue }
            let range = NSRange(location: at, length: length)
            text.replaceCharacters(in: range, with: item.corrected)
            text.addAttribute(.underlineStyle, value: NSUnderlineStyle.single.rawValue, range: range)
        }
        return LaidOutChapter(text: text, coordinates: content.coordinates)
    }

    func pages(for source: BookChapter, chapter: Int, in rect: CGRect) -> [ReadingPage] {
        let content = layoutChapter(source, chapter: chapter, in: rect)
        return ReadingLayout.paginate([content], in: rect, chapterOffset: chapter)
    }
}

/// Keeps the paged reader's chapter range and facing-page parity together. UIKit
/// owns the controllers; this object returns only pages and index adjustments.
@MainActor
final class ReadingPageWindow {
    private let cache = ReadingChapterCache<BookChapter, [ReadingPage]>()
    private var signature: ReaderOptions?
    private(set) var textRect = CGRect.zero
    private(set) var range = 0..<0
    private(set) var parity = 0
    var builds: Int { cache.builds }

    func invalidate() { cache.clear() }

    func spreadStart(for index: Int) -> Int {
        max(0, index - (index + parity) % 2)
    }

    private func load(_ chapter: Int, using layouts: ReaderChapterLayouts) throws -> [ReadingPage] {
        let source = try layouts.chapterSource(chapter)
        return cache.value(chapter: chapter, source: source) {
            layouts.pages(for: source, chapter: chapter, in: textRect)
        }
    }

    func prepare(around chapter: Int, in rect: CGRect, using layouts: ReaderChapterLayouts) throws -> [ReadingPage] {
        guard layouts.count > 0 else { return [] }
        let changed = signature != layouts.signature || textRect != rect
        if changed {
            invalidate()
            signature = layouts.signature
            textRect = rect
        }
        let center = min(layouts.count - 1, max(0, chapter))
        let reset = changed || !range.contains(center) || range.upperBound > layouts.count
        var next = reset ? center..<(center + 1) : range
        // Prepare off to the side. A failed jump leaves the currently visible spread intact.
        defer { cache.retain(range) }
        var pages = try next.flatMap { try load($0, using: layouts) }
        while pages.isEmpty && next.upperBound < layouts.count {
            pages += try load(next.upperBound, using: layouts)
            next = next.lowerBound..<(next.upperBound + 1)
        }
        while pages.isEmpty && next.lowerBound > 0 {
            pages = try load(next.lowerBound - 1, using: layouts)
            next = (next.lowerBound - 1)..<next.upperBound
        }
        guard !pages.isEmpty else { return [] }
        range = next
        if reset { parity = 0 }
        return pages
    }

    func prepend(before index: Int, count: Int, using layouts: ReaderChapterLayouts) throws -> [ReadingPage] {
        var first = range.lowerBound
        var prefix: [ReadingPage] = []
        while index + prefix.count < count && first > 0 {
            first -= 1
            prefix.insert(contentsOf: try load(first, using: layouts), at: 0)
        }
        range = first..<range.upperBound
        parity = (parity + prefix.count) % 2
        return prefix
    }

    func append(through index: Int, existing: Int, using layouts: ReaderChapterLayouts) throws -> [ReadingPage] {
        var end = range.upperBound
        var suffix: [ReadingPage] = []
        while index >= existing + suffix.count && end < layouts.count {
            suffix += try load(end, using: layouts)
            end += 1
        }
        range = range.lowerBound..<end
        return suffix
    }

    func trim(around chapter: Int, pages: [ReadingPage], chapterCount: Int) -> Bool {
        guard range.count > 7 else { return false }
        let retained = ReadingChapterCache<BookChapter, [ReadingPage]>.range(around: chapter, count: chapterCount, radius: 2)
        let removed = pages.prefix { $0.chapter < retained.lowerBound }.count
        parity = (parity + removed) % 2
        range = retained
        cache.retain(range)
        return true
    }
}

@MainActor
private final class ScrollChapterLayout {
    let pages: [ReadingPage]
    var height: CGFloat { pages.reduce(0) { $0 + ($1.surfaceHeight ?? 0) } }
    private var maps: [Int: ReadingLineMap] = [:]
    init(_ pages: [ReadingPage]) { self.pages = pages }
    func map(_ row: Int) -> ReadingLineMap {
        if let value = maps[row] { return value }
        let value = ReadingLineMap(pages[row]); maps[row] = value; return value
    }
}

/// Layout and line maps for continuous reading. Rows retain their chapter layout,
/// so the map cannot drift from the page as neighboring chapters enter or leave.
@MainActor
final class ReadingScrollWindow {
    private struct Row {
        let layout: ScrollChapterLayout
        let index: Int
    }
    private let cache = ReadingChapterCache<BookChapter, ScrollChapterLayout>()
    private var signature: ReaderOptions?
    private var textRect = CGRect.zero
    private var chapterStarts: [Int: CGFloat] = [:]
    private var bookStart: CGFloat?
    private var bookEnd: CGFloat?
    private var rows: [Row] = []
    private var range = 0..<0
    private(set) var center = -1
    private(set) var pages: [ReadingPage] = []
    private(set) var frames: [CGRect] = []
    var chapters: [Int] { cache.chapters }
    var builds: Int { cache.builds }
    var topInset: CGFloat { -(bookStart ?? 0) }

    func contentHeight(viewport: CGFloat) -> CGFloat {
        bookEnd ?? ((frames.last?.maxY ?? 0) + viewport * 8)
    }

    func invalidate() { cache.clear() }

    func reset() {
        invalidate()
        rows.removeAll()
        pages.removeAll()
        frames.removeAll()
        chapterStarts.removeAll()
        bookStart = nil
        bookEnd = nil
        range = 0..<0
        center = -1
        signature = nil
    }

    func configure(rect: CGRect, using layouts: ReaderChapterLayouts) -> Bool {
        if signature == layouts.signature && textRect == rect { return true }
        invalidate()
        signature = layouts.signature
        textRect = rect
        chapterStarts.removeAll()
        bookStart = nil
        bookEnd = nil
        return false
    }

    func map(_ index: Int) -> ReadingLineMap {
        let row = rows[index]
        return row.layout.map(row.index)
    }

    private func load(_ index: Int, using layouts: ReaderChapterLayouts) throws -> ScrollChapterLayout {
        let source = try layouts.chapterSource(index)
        return cache.value(chapter: index, source: source) {
            let pages = layouts.pages(for: source, chapter: index, in: textRect)
            return ScrollChapterLayout(pages.enumerated().map { row, page in
                ReadingLayout.continuousPage(page, topInset: row == 0 ? 24 : 0, bottomInset: row + 1 == pages.count ? 24 : 0)
            })
        }
    }

    func rebuild(around chapter: Int, target: ReadingAnchor, viewport: CGSize, using layouts: ReaderChapterLayouts) throws {
        guard layouts.count > 0 else { reset(); return }
        let nextCenter = min(layouts.count - 1, max(0, chapter))
        let current = try load(nextCenter, using: layouts)
        let knownStart = chapterStarts[nextCenter]
        let origin = knownStart ?? 1_000_000
        let localRow = ReadingLayout.pageIndex(for: target, in: current.pages)
        let preceding = current.pages.prefix(localRow).reduce(CGFloat(0)) { $0 + ($1.surfaceHeight ?? 0) }
        let localOffset = current.pages.isEmpty ? 0 : current.map(localRow).verticalOffset(for: target)
        let targetY = origin + preceding + localOffset

        var first = nextCenter, last = nextCenter
        var start = origin, end = origin + current.height
        var before: [ScrollChapterLayout] = []
        var after: [ScrollChapterLayout] = []
        // One screen may span many short chapters. Fill by visible height.
        while first > 0 && (first == nextCenter || targetY - start < viewport.height * 1.5) {
            first -= 1
            let layout = try load(first, using: layouts)
            before.append(layout)
            start -= layout.height
        }
        while last + 1 < layouts.count && (last == nextCenter || end - targetY < viewport.height * 2) {
            last += 1
            let layout = try load(last, using: layouts)
            after.append(layout)
            end += layout.height
        }

        center = nextCenter
        range = first..<(last + 1)
        cache.retain(max(0, first - 1)..<min(layouts.count, last + 2))
        // Keep previously discovered book limits while panning over overlapping chapters.
        if knownStart == nil { bookStart = nil; bookEnd = nil }
        if first == 0 { bookStart = start }
        if last + 1 == layouts.count { bookEnd = end }
        rows.removeAll(keepingCapacity: true)
        pages.removeAll()
        frames.removeAll()
        chapterStarts.removeAll(keepingCapacity: true)
        var y = start
        for (offset, layout) in (before.reversed() + [current] + after).enumerated() {
            chapterStarts[first + offset] = y
            for (index, page) in layout.pages.enumerated() {
                let height = page.surfaceHeight ?? 0
                frames.append(CGRect(x: 0, y: y, width: viewport.width, height: height))
                rows.append(Row(layout: layout, index: index))
                pages.append(page)
                y += height
            }
        }
    }

    func needsRefill(bounds: CGRect, chapterCount: Int) -> Bool {
        guard let first = frames.first, let last = frames.last else { return false }
        let margin = bounds.height * 0.75
        return (range.upperBound < chapterCount && bounds.maxY + margin > last.maxY)
            || (range.lowerBound > 0 && bounds.minY - margin < first.minY)
    }

    func warmNeighbors(using layouts: ReaderChapterLayouts) {
        // The active range is already cached. Speculative reads must not interrupt the current page.
        for index in [range.lowerBound - 1, range.upperBound] where layouts.book.chapters.indices.contains(index) {
            _ = try? load(index, using: layouts)
        }
    }
}
