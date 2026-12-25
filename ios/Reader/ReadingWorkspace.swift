import SwiftUI
import UIKit

struct ReaderOptions: Equatable {
    var fontSize: Double
    var lineHeight: Double
    var fontName: String
    var theme: String
    var sliding: Bool
    var backgroundHex = "F7F2E8"
    var textHex = "252525"
    var paragraphSpacing = 0.65
    var pageMargin = 24.0
    var firstLineIndent = 2.0
    var justified = true
    var cjkFontName: String? = nil
    var nativeRevision = 0
    var readingMode: ReadingMode = .curl
    var backgroundImageName = ""
    var backgroundImageEnabled = true
    var language = ReaderI18n.shared.resolvedCode
    var backgroundImageOpacity = 0.22
    var forceSingleColumn = false
    var paper: UIColor {
        switch theme {
        case "dark": return UIColor(hex: "1A1A1C")
        case "light": return .white
        case "warm": return UIColor(hex: "EEDDC4")
        case "gray": return UIColor(hex: "E4E4E2")
        case "green": return UIColor(hex: "E2EADC")
        case "custom": return UIColor(hex: backgroundHex)
        default: return UIColor(red: 0.97, green: 0.95, blue: 0.91, alpha: 1)
        }
    }
    var ink: UIColor { theme == "custom" ? UIColor(hex: textHex) : theme == "dark" ? UIColor(white: 0.86, alpha: 1) : UIColor(hex: "252525") }
    var darkAppearance: Bool { var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0; paper.getRed(&r, green: &g, blue: &b, alpha: &a); return r * 0.299 + g * 0.587 + b * 0.114 < 0.45 }
}

extension UIColor {
    convenience init(hex: String) {
        let rgb = UInt32(hex, radix: 16) ?? 0xF7F2E8
        self.init(red: CGFloat((rgb >> 16) & 255) / 255, green: CGFloat((rgb >> 8) & 255) / 255, blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }
    var readerHex: String {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        getRed(&r, green: &g, blue: &b, alpha: &a)
        return String(format: "%02X%02X%02X", Int((r * 255).rounded()), Int((g * 255).rounded()), Int((b * 255).rounded()))
    }
}

struct ReadingWorkspace: View {
    @Environment(\.scenePhase) private var phase
    @AppStorage(ReadingIntroduction.storageKey) private var introductionSeen = false
    @State private var introducing = false
    @State private var chrome = ReadingChrome()
    @EnvironmentObject private var appearanceLink: AppearanceCoordinator
    @ObservedObject private var readerI18n = ReaderI18n.shared
    let book: PreviewBook
    var contentVisible: Bool
    var openSync: () -> Void = {}
    var close: () -> Void = {}
    var ready: () -> Void = {}
    var paperChanged: (UIColor) -> Void = { _ in }
    @ObservedObject var library: PreviewLibrary
    @ObservedObject var account: GitHubAccount
    @StateObject private var annotations: ReadingAnnotations
    @StateObject private var model: ChineseCorrection
    @StateObject private var speech: ReadingSpeech
    @StateObject private var floating = FloatingReader()
    @State private var floatingMenu = false
    @StateObject private var activity: ReadingActivity
    @State private var passage: SelectedPassage?
    @State private var prepared = false
    @State private var annotationsReady = false
    @State private var viewport = ReaderWindowViewport()
    private var display = ReaderDisplaySettings()
    @State private var statusInfo: ReadingStatusInfo?
    @StateObject private var native: ReaderNativeStyles
    @State private var publicationNote: NativeNote?
    @State private var publicationTask: Task<Void,Never>?
    init(book: PreviewBook, library: PreviewLibrary, account: GitHubAccount, openSync: @escaping () -> Void = {}, close: @escaping () -> Void = {}, ready: @escaping () -> Void = {}, paperChanged: @escaping (UIColor) -> Void = { _ in }, contentVisible: Bool = true) {
        ReadingIntroduction.prepare()
        ReaderFontPicker.migrateLegacySettings()
        ReadingMode.migrate()
        ReadingAppearance.migrate()
        _current = State(initialValue: library.anchors[book.id] ?? book.entry.anchor)
        self.contentVisible = contentVisible
        self.account = account
        _navigation = StateObject(wrappedValue: ReadingNavigation(history: library.jumpHistory(for: book.id)))
        self.book = book; self.library = library; self.openSync = openSync; self.close = close; self.ready = ready; self.paperChanged = paperChanged
        _native = StateObject(wrappedValue: ReaderNativeStyles(book: book, client: library.client))
        _annotations = StateObject(wrappedValue: ReadingAnnotations(library: library, book: book))
        _model = StateObject(wrappedValue: ChineseCorrection(root: library.client.root))
        _speech = StateObject(wrappedValue: ReadingSpeech(book: book))
        _activity = StateObject(wrappedValue: ReadingActivity(library: library, id: book.id))
    }
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.openURL) private var openURL
    @State private var current = ReadingAnchor(chapter: 0)
    @State private var position = ""
    @StateObject private var navigation: ReadingNavigation

    private func navigate(to target: ReadingAnchor, remote: Bool = false, returning: Bool = false) {
        guard book.chapters.indices.contains(target.chapter) else { return }
        let origin = ReadingReturnPoint(anchor: current, chapterTitle: book.chapters[safe: current.chapter]?.title ?? "",
                                        pageLabel: position)
        guard let request = navigation.begin(to: target, from: origin, remote: remote, returning: returning) else {
            if returning && target == current { library.saveJumpHistory(navigation.history, for: book.id) }
            return
        }
        activity.touch()
        publicationTask?.cancel()
        speech.detach()
        chrome.panel = nil
        native.configure(display.policy)
        if native.isReady(target.chapter) {
            navigation.present(request)
            return
        }
        navigation.prepare(request) {
            try await native.prepare(target.chapter)
        } failed: { error in
            library.fail(error, title: L("reader.error_open_failed"))
        }
    }

    private func completedNavigation(_ anchor: ReadingAnchor, _ token: Int) {
        guard let request = navigation.complete(anchor, id: token, reduceMotion: reduceMotion) else { return }
        library.saveJumpHistory(navigation.history, for: book.id)
        current = anchor
        if request.remote { library.anchors[book.id] = anchor }
        else { library.save(anchor, for: book) }
    }

    private var options: ReaderOptions {
        display.options(dark: appearanceLink.readingDark, reduceMotion: reduceMotion, nativeRevision: native.revision)
    }
    private var overlayPresented: Bool {
        passage != nil || publicationNote != nil || floatingMenu || floating.failed || library.error != nil
    }

    private func openPanel(_ panel: ReaderPanel) {
        if panel == .correction { model.suggestions = [] }
        if panel == .stats { activity.flush() }
        chrome.open(panel)
    }

    private func showNote(chapter: Int, href: String) {
        publicationTask?.cancel()
        let client = library.client, id = book.id
        publicationTask = Task {
            let note = await Task.detached {
                try? client.call("native_note", ["id": id, "chapter": chapter, "href": href], as: NativeNote.self)
            }.value
            guard !Task.isCancelled, !navigation.closed else { return }
            publicationNote = note
        }
    }

    private func openLink(chapter: Int, href: String) {
        publicationTask?.cancel()
        let link = href.trimmingCharacters(in: .whitespacesAndNewlines)
        if let url = URL(string: link), let scheme = url.scheme?.lowercased(),
           ["https", "http", "mailto", "tel"].contains(scheme) {
            openURL(url)
            return
        }
        let client = library.client, id = book.id
        publicationTask = Task {
            let target = await Task.detached {
                try? client.call("native_link", ["id": id, "chapter": chapter, "href": link], as: ReadingAnchor?.self)
            }.value
            guard !Task.isCancelled, !navigation.closed, let target else { return }
            navigate(to: target)
        }
    }

    private var readingSurface: some View {
        ZStack {
            Color(uiColor: options.paper).ignoresSafeArea()
            if prepared || (annotationsReady && native.styles[current.chapter] != nil) {
            NativeReader(book: book, initial: library.anchors[book.id] ?? book.entry.anchor, options: options, annotations: annotations.value, annotationRevision: annotations.revision,
                         speechHighlight: speech.highlight, followSpeech: speech.following, selected: { activity.touch(); passage = $0 }, jump: navigation.ready?.target, jumpID: navigation.ready?.id ?? 0,
                         toggleTools: { activity.touch(); withAnimation(.easeInOut(duration: reduceMotion ? 0 : 0.35)) { chrome.tools.toggle() } },
                         turning: { activity.touch(); speech.detach(); withAnimation(.easeInOut(duration: reduceMotion ? 0 : 0.25)) { chrome.tools = false } },
                         visible: { anchor, label in current = anchor; position = label; if !prepared { prepared = true; ready() } },
                         committed: { anchor in
                             // A page turn completed after the remote offer: this local edit is newer.
                             publicationTask?.cancel()
                             navigation.cancel()
                             library.save(anchor, for: book)
                         },
                         publicationNote: showNote,
                         publicationEvent: { native.record(chapter: $0, node: $1) },
                         publicationLink: openLink,
                         nativeStyles: native.styles, failed: {navigation.cancel();library.fail($0,title:L("reader.error_open_failed"))}, viewportChanged: { viewport = $0 }, contentVisible: contentVisible, immersiveStatus: display.showImmersiveStatus ? statusInfo : nil, navigated: completedNavigation, navigationAllowed: navigation.allows)
                .ignoresSafeArea()
            }
            ReadingToolbar(
                book: book, current: current, position: position, viewport: viewport,
                options: options, status: display.showImmersiveStatus ? statusInfo : nil,
                chrome: chrome, selecting: passage != nil, speech: speech, annotations: annotations,
                navigation: navigation, syncing: account.syncing, close: close, openPanel: openPanel,
                toggleFloating: { if floating.presenting { floating.close() } else { floatingMenu = true } },
                synchronize: { if account.enabled { account.syncNow() } else { openSync() } },
                menuChanged: { chrome.menuOpen = $0; activity.touch() },
                returnTo: { navigate(to: $0, returning: true) }
            )
        }
    }
    private var readingPanels: some View {
        readingSurface
        .sheet(item: $publicationNote) { note in
            NavigationStack {ScrollView {Text(note.text).textSelection(.enabled).frame(maxWidth:.infinity,alignment:.leading).padding(24)}.navigationTitle(L("reader.publication_note")).navigationBarTitleDisplayMode(.inline).toolbar {ToolbarItem(placement:.confirmationAction){Button(L("settings.close")){publicationNote=nil}}}}.readerPanelSurface(appearance: appearanceLink).presentationDetents([.medium,.large])
        }
        .sheet(item: $passage) { SelectedTextView(passage: $0, annotations: annotations).readerPanelSurface(appearance: appearanceLink) }
        .statusBarHidden(!chrome.tools)
        .persistentSystemOverlays(chrome.tools ? .visible : .hidden)
        .sheet(item: $chrome.panel) { selected in
            ReadingPanelSheet(panel: selected, detent: $chrome.detent) {
                switch selected {
                case .toc:
                    ReaderContentsView(book: book, current: current) { navigate(to: $0) }
                case .search:
                    ReaderSearchView(book: book) { navigate(to: $0) }
                case .annotations:
                    AnnotationsView(annotations: annotations, current: current, jump: { navigate(to: $0) })
                case .correction:
                    CorrectionView(model: model, annotations: annotations, chapter: current.chapter)
                case .stats:
                    ReadingStatsView(library: library, currentID: book.id, syncSettings: { activity.stop(); openSync() })
                case .speech:
                    ReadingSpeechPanel(speech: speech, current: current)
                case .settings:
                    ReaderAppearanceSettings()
                }
            }
        }
    }
    private func closeSession() {
        navigation.close()
        publicationTask?.cancel()
        publicationTask = nil
        activity.stop()
        floating.close()
        speech.stop()
        model.cancel()
    }

    private func updateStatus() async {
        guard display.showImmersiveStatus && phase == .active else {
            statusInfo = nil
            return
        }
        ReadingStatusInfo.beginMonitoring()
        defer { ReadingStatusInfo.endMonitoring() }
        while !Task.isCancelled {
            statusInfo = ReadingStatusInfo.current()
            do { try await Task.sleep(for: .seconds(15)) } catch { return }
        }
    }

    private var session: some View {
        let paper = options.paper
        let reading = chrome.canRead(
            prepared: prepared, visible: contentVisible, active: phase == .active,
            overlay: overlayPresented || introducing
        )
        let needsIntroduction = reading && !introductionSeen
        let countReading = reading && introductionSeen
        return readingPanels
            .onAppear {
                navigation.resume()
                paperChanged(paper)
                #if DEBUG
                    if CommandLine.arguments.contains("--appearance-settings") {
                        chrome.detent = .large
                        chrome.open(.settings)
                    }
                #endif
            }
            .onDisappear(perform: closeSession)
            .task(id: library.annotationSyncRevision) {
                _ = await annotations.perform()
                if !Task.isCancelled { annotationsReady = true }
            }
            .onChange(of: annotations.revision) { _, _ in
                speech.refreshText(corrections: annotations.value.corrections ?? [])
            }
            .onChange(of: paper) { _, value in paperChanged(value) }
            .task(id: display.showImmersiveStatus && phase == .active) { await updateStatus() }
            .task(id: needsIntroduction) {
                if needsIntroduction {
                    chrome.tools = true
                    introducing = true
                }
            }
            .sheet(isPresented: $introducing, onDismiss: { chrome.tools = true }) {
                ReadingIntroductionView {
                    introducing = false
                    chrome.tools = true
                }
                .onAppear { introductionSeen = true }
            }
            // Change the timer input immediately on cover/background transitions.
            // Audible narration can continue while the page is hidden.
            .task(id: countReading) {
                while !Task.isCancelled {
                    activity.sample(reading: countReading, listening: speech.audible)
                    do { try await Task.sleep(for: .seconds(1)) } catch { return }
                }
            }
            .onChange(of: current) { _, _ in
                if !speech.following || speech.state == .idle { activity.touch() }
            }
            .onChange(of: chrome.showsTools(selecting: overlayPresented)) { _, visible in
                if !visible { chrome.menuOpen = false }
            }
            .onChange(of: chrome.panel) { _, _ in activity.touch() }
            .onChange(of: phase) { _, next in
                if next == .active {
                    activity.touch()
                } else {
                    activity.sample(reading: false, listening: speech.audible)
                    activity.flush()
                }
            }
    }

    private var nativeReading: some View {
        let request = ReaderNativeStyles.Request(
            chapter: current.chapter, policy: display.policy, prepared: prepared, eventRevision: native.eventRevision
        )
        return session
        .task(id: request) {
            await native.refresh(request) { navigation.ready?.target.chapter }
        }
        .onChange(of: library.offer, initial: true) { _, offer in
            guard let offer, offer.path == book.entry.path, offer.path == library.openPath else { return }
            library.offer = nil
            navigate(to: offer.anchor, remote: true)
        }
    }
    var body: some View {
        nativeReading
        .overlay(alignment: .bottom) {
            if floating.presenting {
                FloatingVideoSurface(reader: floating)
                    .frame(width: 240, height: 200).allowsHitTesting(false)
            }
        }
        .sheet(isPresented: $floatingMenu) {
            FloatingSettingsSheet(reader: floating, speech: speech, current: current) { anchor in
                library.save(anchor, for: book)
            } restore: { anchor in
                if !navigation.closed { navigate(to: anchor) }
            }
        }
        .alert(L("floating.title"), isPresented: $floating.failed) {
            Button(L("manage.done"), role: .cancel) {}
        } message: { Text(floating.message) }
        .alert(LM(library.errorTitle), isPresented: Binding(get: { library.error != nil }, set: { if !$0 { library.error = nil } })) {
            Button(L("manage.done"), role: .cancel) { library.error = nil }
        } message: { Text(LM(library.error ?? "")) }
    }
}

private extension Array { subscript(safe index:Int)->Element? {indices.contains(index) ? self[index] : nil} }
