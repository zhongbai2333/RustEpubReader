import SwiftUI

struct ReadingChrome {
    var tools = true
    var menuOpen = false
    var panel: ReaderPanel?
    var detent: PresentationDetent = .medium

    mutating func open(_ destination: ReaderPanel) {
        menuOpen = false
        switch destination {
        case .toc, .search, .stats: detent = .large
        case .settings, .speech, .annotations, .correction: break
        }
        panel = destination
    }

    func canRead(prepared: Bool, visible: Bool, active: Bool, overlay: Bool) -> Bool {
        prepared && visible && active && !overlay && !menuOpen && panel == nil
    }

    func showsTools(selecting: Bool) -> Bool { tools && panel == nil && !selecting }
    func showsTitle(selecting: Bool) -> Bool { tools && !selecting && (panel == nil || detent != .large) }
}

struct ReadingToolbar: View {
    @Namespace private var chromeGlass
    @EnvironmentObject private var appearanceLink: AppearanceCoordinator
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let book: PreviewBook
    let current: ReadingAnchor
    let position: String
    let viewport: ReaderWindowViewport
    let options: ReaderOptions
    let status: ReadingStatusInfo?
    let chrome: ReadingChrome
    let selecting: Bool
    @ObservedObject var speech: ReadingSpeech
    @ObservedObject var annotations: ReadingAnnotations
    @ObservedObject var navigation: ReadingNavigation
    let syncing: Bool
    let close: () -> Void
    let openPanel: (ReaderPanel) -> Void
    let toggleFloating: () -> Void
    let synchronize: () -> Void
    let menuChanged: (Bool) -> Void
    let returnTo: (ReadingAnchor) -> Void

    private var chromeInk: UIColor { appearanceLink.appDark ? UIColor(white: 0.9, alpha: 1) : UIColor(hex: "252525") }
    private var bookmarked: Bool {
        annotations.value.bookmarks.contains { $0.chapter == current.chapter && $0.block == current.block }
    }
    private var showTools: Bool { chrome.showsTools(selecting: selecting) }

    private var title: some View {
        HStack(spacing: 8) {
            if chrome.showsTitle(selecting: selecting) {
                ReaderChromeButton(
                    symbol: "xmark", label: L("nav.back_to_library"), tint: chromeInk, nativeGlass: false, action: close
                )
                .frame(width: 44, height: 44)
                .readerChromeGlass(in: Circle(), id: "close", namespace: chromeGlass)
                HStack(spacing: 0) {
                    Spacer(minLength: 0)
                    VStack(spacing: 2) {
                        Text(book.title).font(.system(size: 13, weight: .medium)).lineLimit(1)
                        Text(
                            "\(current.chapter+1)/\(book.chapters.count) · \(book.chapters.indices.contains(current.chapter) ? book.chapters[current.chapter].title : "")"
                        )
                        .font(.system(size: 11)).foregroundStyle(Color(uiColor: chromeInk).opacity(0.65)).lineLimit(1)
                    }.padding(.horizontal, 12).padding(.vertical, 7)
                        .background(Color(uiColor: options.paper).opacity(0.96), in: RoundedRectangle(cornerRadius: 16))
                        .readerChromeTitleGlass(namespace: chromeGlass)
                        .accessibilityElement(children: .combine)
                    Spacer(minLength: 0)
                }.frame(maxWidth: 420).frame(maxWidth: .infinity)
                    .allowsHitTesting(false)
                ReaderChromeButton(
                    symbol: bookmarked ? "bookmark.fill" : "bookmark",
                    label: bookmarked ? L("reader.remove_bookmark") : L("context.bookmark"),
                    tint: chromeInk, enabled: !annotations.busy, nativeGlass: false
                ) {
                    Task {
                        await annotations.perform([
                            "action": "bookmark", "chapter": current.chapter, "block": current.block,
                        ])
                    }
                }.frame(width: 44, height: 44)
                    .readerChromeGlass(in: Circle(), id: "bookmark", namespace: chromeGlass)
            }
        }
    }

    private func controls(width: CGFloat, left: CGFloat, right: CGFloat) -> some View {
        ZStack(alignment: .trailing) {
            if speech.hasSession && chrome.panel == nil && !selecting {
                ReadingSpeechCapsule(speech: speech, current: current, open: { openPanel(.speech) })
                    .padding(.leading, navigation.history.previous == nil ? 0 : 56)
                    .padding(.trailing, showTools ? 56 : 0)
            } else if options.readingMode == .scroll {
                Text(position).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.trailing, showTools ? 56 : 0).allowsHitTesting(false)
            }
            if showTools {
                ReadingToolsMenu(
                    tint: chromeInk,
                    contents: { openPanel(.toc) }, settings: { openPanel(.settings) },
                    speech: { openPanel(.speech) }, floating: toggleFloating,
                    annotations: { openPanel(.annotations) }, correction: { openPanel(.correction) },
                    search: { openPanel(.search) }, statistics: { openPanel(.stats) },
                    night: appearanceLink.readingDark, dayNight: { appearanceLink.toggleReading() },
                    visibility: menuChanged, synchronize: synchronize, syncing: syncing
                )
                .frame(width: 44, height: 44)
                .readerChromeGlass(in: Circle(), id: "menu", namespace: chromeGlass)
            }
        }.frame(maxWidth: .infinity, alignment: .trailing).frame(height: 44).padding(.leading, left + 16).padding(
            .trailing, right + 16
        )
        .overlay(alignment: .leading) {
            if showTools || navigation.returnExpanded, let point = navigation.history.previous {
                ReadingReturnButton(point: point, expanded: navigation.returnExpanded && !speech.hasSession) {
                    returnTo(point.anchor)
                }
                .frame(maxWidth: max(44, min(320, width - left - right - 104)), alignment: .leading)
                .padding(.leading, left + 16)
            }
        }
        .padding(.bottom, options.readingMode.paginated ? 24 : 0)
        .overlay(alignment: .bottomLeading) {
            if options.readingMode == .scroll, let statusInfo = status {
                ReadingImmersiveStatus(info: statusInfo, ink: options.ink).padding(.leading, left + 16)
            }
        }
    }

    var body: some View {
        GeometryReader { geometry in
            let frame = geometry.frame(in: .global)
            let top = viewport.bounds.isEmpty ? geometry.safeAreaInsets.top : max(0, viewport.safe.top - frame.minY)
            let bottom =
                viewport.bounds.isEmpty
                ? geometry.safeAreaInsets.bottom : max(0, frame.maxY - (viewport.bounds.maxY - viewport.safe.bottom))
            let left =
                viewport.bounds.isEmpty ? geometry.safeAreaInsets.leading : max(0, viewport.safe.left - frame.minX)
            let right =
                viewport.bounds.isEmpty
                ? geometry.safeAreaInsets.trailing : max(0, frame.maxX - (viewport.bounds.maxX - viewport.safe.right))
            ReaderChromeGlassContainer {
                VStack(spacing: 0) {
                    title.frame(height: 44).padding(.leading, left + 16).padding(.trailing, right + 16)
                    Spacer(minLength: 0)
                    controls(width: geometry.size.width, left: left, right: right)
                }
                .padding(.top, top + 8).padding(.bottom, bottom + 8)
                .foregroundStyle(Color(uiColor: chromeInk))
                .buttonStyle(.plain).dynamicTypeSize(...DynamicTypeSize.xxxLarge)
            }
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.35), value: chrome.panel)
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.35), value: chrome.detent)
        }
    }
}
