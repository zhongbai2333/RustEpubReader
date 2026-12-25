import AVKit
import Combine
import SwiftUI

struct FloatingPalette: Equatable {
    var paper = "11171F"
    var ink = ""
    var transparency = 0.0

    func text(_ caption: Bool) -> UIColor {
        let color = ink.isEmpty ? (caption ? UIColor.systemMint : UIColor.white) : UIColor(hex: ink)
        return color.withAlphaComponent(1 - min(80, max(0, transparency)) / 100)
    }
}

struct FloatingPaletteControls: View {
    @Binding var paper: String
    @Binding var ink: String
    @Binding var transparency: Double

    private func color(_ value: Binding<String>) -> Binding<Color> {
        Binding(get: { Color(uiColor: UIColor(hex: value.wrappedValue.isEmpty ? "FFFFFF" : value.wrappedValue)) },
                set: { value.wrappedValue = UIColor($0).readerHex })
    }

    var body: some View {
        DisclosureGroup(L("floating.settings")) {
            ColorPicker(L("settings.background_color"), selection: color($paper), supportsOpacity: false)
            ColorPicker(L("settings.text_color"), selection: color($ink), supportsOpacity: false)
            VStack {
                LabeledContent(L("floating.text_transparency"), value: "\(Int(transparency))%")
                Slider(value: $transparency, in: 0...80, step: 1)
                    .accessibilityLabel(L("floating.text_transparency"))
            }
            Button(L("appearance.reset_custom")) {
                let defaults = FloatingPalette()
                paper = defaults.paper
                ink = defaults.ink
                transparency = defaults.transparency
            }
        }
    }
}

// Keep the video layer attached to a real view for the entire PiP lifetime.
struct FloatingVideoSurface: UIViewRepresentable {
    let reader: FloatingReader
    final class Surface: UIView {
        override class var layerClass: AnyClass { AVSampleBufferDisplayLayer.self }
    }
    func makeUIView(context: Context) -> Surface {
        let view = Surface()
        if let layer = view.layer as? AVSampleBufferDisplayLayer { reader.attach(layer) }
        return view
    }
    func updateUIView(_ view: Surface, context: Context) {}
}

// Pictures remain separate from the units used by the speech engine. The
// bridge already orders supplemental pictures around their source paragraph.
struct FloatingBookPage {
    let text: String
    let anchor: ReadingAnchor
    let end: ReadingAnchor
    var illustration: String?

    func delayMs(speed: Int32, imageSeconds: Int32, afterManualTurn: Bool) -> UInt64 {
        // An illustration occupies a whole PiP page. Its text is fallback alt text.
        reader_ios_floating_delay_ms(illustration == nil ? text : "", speed,
                                     illustration == nil ? 0 : imageSeconds, afterManualTurn)
    }

    static func paginate(_ units: [SpeechTextUnit], blocks: [BookBlock], chapter: Int,
                         fourLines: Bool, wide: Bool) -> [Self] {
        var pages: [Self] = []
        var start = 0, cursor = 0, source = 0
        func flush() {
            guard cursor > start else { return }
            let textPages = SpeechText.floatingPages(Array(units[start..<cursor]), fourLines: fourLines, wide: wide)
            pages += textPages.map { Self(text: $0.text, anchor: $0.anchor, end: $0.end) }
            start = cursor
        }
        for (index, block) in blocks.enumerated() {
            if block.type == "Paragraph" || block.type == "Heading" {
                while cursor < units.count && units[cursor].sourceIndex == source { cursor += 1 }
                source += 1
            } else if block.type == "Image" {
                flush()
                let point = ReadingAnchor(chapter: chapter, block: block.core_block ?? index,
                                          charOffset: block.core_char_offset ?? 0)
                pages.append(Self(text: block.alt ?? "", anchor: point, end: point, illustration: block.data ?? ""))
            }
        }
        cursor = units.count
        flush()
        return pages
    }
}

@MainActor final class FloatingReader: NSObject, ObservableObject, @preconcurrency AVPictureInPictureControllerDelegate,
    @preconcurrency AVPictureInPictureSampleBufferPlaybackDelegate {
    enum Mode { case manual, automatic, captions }

    @Published private(set) var presenting = false
    @Published var failed = false
    private(set) var message = ""
    private var pip: AVPictureInPictureController?
    private weak var layer: AVSampleBufferDisplayLayer?
    private weak var speech: ReadingSpeech?
    private var subscriptions = Set<AnyCancellable>()
    private var startup: Task<Void, Never>?
    private var timer: Task<Void, Never>?
    private var progressMotion: Task<Void, Never>?
    private var displayedChapter: Int?
    private var pages: [FloatingBookPage] = []
    private var showImages = true
    private var imageSeconds: Int32 = 5
    private var index = 0
    private var anchor = ReadingAnchor(chapter: 0)
    private var captions = false
    private var fourLines = true
    private var palette = FloatingPalette()
    private var timebase: CMTimebase?
    private var paused = false {
        didSet {
            if paused && !oldValue && timebase != nil { updatePosition(animated: false) }
        }
    }
    private var speed: Int32 = 300
    private var save: ((ReadingAnchor) -> Void)?
    private var restore: ((ReadingAnchor) -> Void)?
    private var ownsSession = false
    private var active = false
    private var moved = false
    private var lastFrame = ""

    func start(speech: ReadingSpeech, at point: ReadingAnchor, mode: Mode, speed: Double, fourLines: Bool,
               palette: FloatingPalette = .init(), showImages: Bool = true, imageSeconds: Double = 5,
               save: @escaping (ReadingAnchor) -> Void, restore: @escaping (ReadingAnchor) -> Void) {
        guard !presenting else { return }
        guard AVPictureInPictureController.isPictureInPictureSupported() else { fail(); return }
        self.speech = speech
        failed = false
        captions = mode == .captions
        self.showImages = showImages && !captions
        self.imageSeconds = Int32(min(30, max(1, imageSeconds)))
        self.fourLines = fourLines
        self.palette = palette
        self.speed = Int32(min(900, max(120, speed)))
        self.save = save
        self.restore = restore
        paused = mode == .manual
        moved = false
        anchor = captions && speech.hasSession ? speech.highlight?.start ?? point : point
        let requested = anchor
        guard load(from: anchor.chapter, direction: 1, at: anchor) else { fail("floating.empty"); return }
        if requested.chapter == anchor.chapter && requested.block >= anchor.block {
            anchor = requested
        }
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .spokenAudio)
            try session.setActive(true)
            ownsSession = !speech.hasSession
        } catch { fail(); return }
        presenting = true
    }

    private func load(from chapter: Int, direction: Int, at point: ReadingAnchor? = nil) -> Bool {
        guard let speech, let result = Self.screen(speech: speech, chapter: chapter, direction: direction,
                                                 point: point, fourLines: fourLines, showImages: showImages) else { return false }
        pages = result.pages
        index = result.index
        anchor = pages[index].anchor
        return true
    }

    static func screen(speech: ReadingSpeech, chapter: Int, direction: Int, point: ReadingAnchor?,
                       fourLines: Bool, showImages: Bool = true) -> (pages: [FloatingBookPage], index: Int)? {
        guard direction == 1 || direction == -1 else { return nil }
        var ch = chapter
        while speech.book.chapters.indices.contains(ch) {
            guard let content = try? speech.book.chapter(at: ch) else { return nil }
            let units = speech.floatingUnits(chapter: ch, content: content)
            let candidates = FloatingBookPage.paginate(units, blocks: showImages ? content.blocks : [],
                chapter: ch, fourLines: fourLines, wide: UIDevice.current.userInterfaceIdiom == .pad)
            if !candidates.isEmpty {
                let selected = direction < 0 ? candidates.count - 1 : candidates.firstIndex { page in
                    guard let point, point.chapter == ch else { return true }
                    if page.illustration != nil && page.anchor == point { return true }
                    return page.end.block > point.block ||
                        (page.end.block == point.block && page.end.charOffset > point.charOffset)
                }
                if let selected {
                    return (candidates, selected)
                }
            }
            ch += direction
        }
        return nil
    }

    func attach(_ layer: AVSampleBufferDisplayLayer) {
        guard presenting, pip == nil else { return }
        self.layer = layer
        var base: CMTimebase?
        guard CMTimebaseCreateWithSourceClock(allocator: nil, sourceClock: CMClockGetHostTimeClock(),
            timebaseOut: &base) == noErr, let base else { fail(); return }
        timebase = base
        layer.controlTimebase = base
        // A page has no elapsed playback time. Speech and the auto-turn timer
        // drive page changes, while AVKit gets its play state from the delegate.
        CMTimebaseSetRate(base, rate: 0)
        let source = AVPictureInPictureController.ContentSource(sampleBufferDisplayLayer: layer, playbackDelegate: self)
        let controller = AVPictureInPictureController(contentSource: source)
        pip = controller
        controller.delegate = self
        controller.requiresLinearPlayback = false
        draw()
        startup = Task { [weak self, weak controller] in
            var requested = false
            for _ in 0..<60 {
                do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
                guard let self, let controller, self.pip === controller, !self.active else { return }
                if !requested && controller.isPictureInPicturePossible && layer.superlayer != nil {
                    requested = true
                    controller.startPictureInPicture()
                }
            }
            self?.fail()
        }
    }

    func pictureInPictureControllerDidStartPictureInPicture(_ controller: AVPictureInPictureController) {
        guard controller === pip, !active, let speech else { return }
        startup?.cancel()
        active = true
        if captions {
            speech.follow()
            if !speech.hasSession || speech.state == .failed { speech.start(at: anchor) }
            ownsSession = false
            speech.$highlight.sink { [weak self] mark in
                guard let self, let mark else { return }
                let point = mark.start
                if self.anchor.chapter != point.chapter {
                    guard self.load(from: point.chapter, direction: 1, at: point) else { return }
                }
                if let match = self.pages.firstIndex(where: {
                    ($0.anchor.block < point.block || ($0.anchor.block == point.block && $0.anchor.charOffset <= point.charOffset)) &&
                    ($0.end.block > point.block || ($0.end.block == point.block && point.charOffset < $0.end.charOffset))
                }) {
                    self.index = match
                    self.anchor = point
                    self.draw(animated: true)
                }
            }.store(in: &subscriptions)
            speech.$state.receive(on: DispatchQueue.main).sink { [weak self] state in
                guard let self else { return }
                if state == .failed || state == .finished || state == .idle { self.close(); return }
                self.paused = state == .paused
                self.pip?.invalidatePlaybackState()
            }.store(in: &subscriptions)
        } else {
            speech.pause()
            speech.detach()
            schedule()
        }
    }

    private func schedule(afterManualTurn: Bool = false) {
        timer?.cancel()
        guard active, !captions, !paused, pages.indices.contains(index) else { return }
        let delay = pages[index].delayMs(speed: speed, imageSeconds: imageSeconds, afterManualTurn: afterManualTurn)
        timer = Task { [weak self] in
            do { try await Task.sleep(for: .milliseconds(delay)) } catch { return }
            self?.step(1)
        }
    }

    private func step(_ direction: Int, manual: Bool = false) {
        if captions {
            if direction > 0 { speech?.next() } else { speech?.previous() }
            return
        }
        if pages.indices.contains(index + direction) {
            index += direction
        } else if !load(from: anchor.chapter + direction, direction: direction) {
            if direction > 0 { paused = true; pip?.invalidatePlaybackState() }
            return
        }
        anchor = pages[index].anchor
        moved = true
        save?(anchor)
        draw(animated: !manual)
        schedule(afterManualTurn: manual)
    }

    // Keep a skip interval available at either edge for chapter changes.
    // The final 30 s reserve is less than one pixel on the system scrubber.
    static func timeline(page: Int, total: Int) -> (position: CMTime, range: CMTimeRange) {
        let count = max(1, total)
        let duration = max(36_000.0, Double(count) * 60)
        let position = min(duration - 30, duration * Double(max(1, page)) / Double(count))
        return (CMTime(seconds: position, preferredTimescale: 600),
                CMTimeRange(start: .zero, duration: CMTime(seconds: duration, preferredTimescale: 600)))
    }

    // Only interpolate a confirmed page change. No extra video frames or
    // elapsed-time drift while a sentence is loading or playback is paused.
    private func updatePosition(animated: Bool) {
        progressMotion?.cancel()
        guard let timebase else { return }
        let target = Self.timeline(page: index + 1, total: pages.count).position
        let start = CMTimebaseGetTime(timebase)
        guard animated, !UIAccessibility.isReduceMotionEnabled, target > start else {
            CMTimebaseSetTime(timebase, time: target)
            pip?.invalidatePlaybackState()
            return
        }
        progressMotion = Task { [weak self] in
            for step in 1...8 {
                do { try await Task.sleep(for: .milliseconds(50)) } catch { return }
                guard let self, !Task.isCancelled else { return }
                let t = Double(step) / 8
                let delta = CMTimeMultiplyByFloat64(target - start, multiplier: t * t * (3 - 2 * t))
                CMTimebaseSetTime(timebase, time: start + delta)
                self.pip?.invalidatePlaybackState()
            }
        }
    }

    private func draw(animated: Bool = false) {
        guard let layer, pages.indices.contains(index) else { return }
        let text = pages[index].text
        let frameKey = "\(anchor.chapter)/\(index)/\(text)"
        guard lastFrame != frameKey else { return }
        let position = Self.timeline(page: index + 1, total: pages.count).position
        updatePosition(animated: animated && !paused && displayedChapter == anchor.chapter)
        displayedChapter = anchor.chapter
        guard let sample = Self.frame(text, caption: captions, fourLines: fourLines, palette: palette, position: position, illustration: pages[index].illustration) else { fail(); return }
        if layer.status == .failed { layer.flush() }
        layer.enqueue(sample)
        lastFrame = frameKey
    }

    // No video encoder, silent audio track or display-link polling. Submit one
    // immediately displayable BGRA frame only when the visible text changes.
    static func frame(_ text: String, caption: Bool, fourLines: Bool,
                      palette: FloatingPalette = .init(), position: CMTime = .zero, illustration: String? = nil) -> CMSampleBuffer? {
        let w = 960, h = 800
        var pixel: CVPixelBuffer?
        let attrs = [kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary] as CFDictionary
        guard CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_32BGRA, attrs, &pixel) == kCVReturnSuccess,
              let pixel else { return nil }
        CVPixelBufferLockBaseAddress(pixel, [])
        defer { CVPixelBufferUnlockBaseAddress(pixel, []) }
        guard let context = CGContext(data: CVPixelBufferGetBaseAddress(pixel), width: w, height: h,
            bitsPerComponent: 8, bytesPerRow: CVPixelBufferGetBytesPerRow(pixel),
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue |
                CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        context.setFillColor(UIColor(hex: palette.paper).cgColor)
        context.fill(CGRect(x: 0, y: 0, width: w, height: h))
        context.translateBy(x: 0, y: CGFloat(h))
        context.scaleBy(x: 1, y: -1)
        UIGraphicsPushContext(context)
        defer { UIGraphicsPopContext() }
        if let illustration, let image = BookTypesetter.cachedIllustration(illustration) {
            // A short banner can be entirely covered by the system's skip buttons.
            // Give it the same clear band as the upper two lines of text.
            let banner = image.size.width >= 5 * image.size.height
            let bounds = banner ? CGRect(x: 50, y: 136, width: 860, height: 140)
                                : CGRect(x: 0, y: 0, width: w, height: h)
            let scale = min(bounds.width / image.size.width, bounds.height / image.size.height)
            let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
            image.draw(in: CGRect(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2,
                                   width: size.width, height: size.height))
        } else {
            let label = illustration == nil ? text : (text.isEmpty ? L("reader.image_load_failed") :
                String(text.prefix(30)).replacingOccurrences(of: "\n", with: " "))
            // The system does not report its overlay geometry. Keep both top
            // corners and the entire centre band empty, even when controls fade.
            let lines = label.components(separatedBy: "\n")
            guard lines.count <= (fourLines ? 4 : 2) else { return nil }
            let centres: [CGFloat] = switch lines.count {
            case 4: [176, 245, 555, 624]
            case 3: [176, 245, 596]
            case 2: [202, 600]
            default: [202]
            }
            for (line, centre) in zip(lines, centres) {
                let attributes: [NSAttributedString.Key: Any] = [
                    .font: UIFont.systemFont(ofSize: fourLines ? 53 : 68, weight: .medium),
                    .foregroundColor: palette.text(caption)]
                let size = (line as NSString).size(withAttributes: attributes)
                let scale = min(1, 860 / max(1, size.width), (fourLines ? 65 : 100) / max(1, size.height))
                context.saveGState()
                context.translateBy(x: 480, y: centre)
                context.scaleBy(x: scale, y: scale)
                (line as NSString).draw(at: CGPoint(x: -size.width / 2, y: -size.height / 2), withAttributes: attributes)
                context.restoreGState()
            }
        }
        var format: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: pixel,
            formatDescriptionOut: &format) == noErr, let format else { return nil }
        var timing = CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: position, decodeTimeStamp: .invalid)
        var sample: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: pixel, formatDescription: format,
            sampleTiming: &timing, sampleBufferOut: &sample) == noErr, let sample else { return nil }
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
           let first = (attachments as NSArray).firstObject as? NSMutableDictionary {
            first[kCMSampleAttachmentKey_DisplayImmediately] = true
        }
        return sample
    }

    func pictureInPictureController(_ controller: AVPictureInPictureController, setPlaying playing: Bool) {
        guard controller === pip, active else { return }
        paused = !playing
        if captions { playing ? speech?.resume() : speech?.pause() } else { schedule() }
        controller.invalidatePlaybackState()
    }
    func pictureInPictureControllerIsPlaybackPaused(_ controller: AVPictureInPictureController) -> Bool { paused }
    func pictureInPictureControllerTimeRangeForPlayback(_ controller: AVPictureInPictureController) -> CMTimeRange {
        Self.timeline(page: index + 1, total: pages.count).range
    }
    func pictureInPictureController(_ controller: AVPictureInPictureController, didTransitionToRenderSize size: CMVideoDimensions) {}
    func pictureInPictureController(_ controller: AVPictureInPictureController, skipByInterval interval: CMTime,
                                    completion: @escaping () -> Void) {
        defer { completion() }
        guard controller === pip, active, interval.seconds.isFinite, interval.seconds != 0 else { return }
        step(interval.seconds > 0 ? 1 : -1, manual: true)
    }
    func pictureInPictureController(_ controller: AVPictureInPictureController, failedToStartPictureInPictureWithError error: Error) {
        if controller === pip { fail() }
    }
    func pictureInPictureControllerDidStopPictureInPicture(_ controller: AVPictureInPictureController) {
        if controller === pip { close() }
    }
    func pictureInPictureController(_ controller: AVPictureInPictureController, restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completion: @escaping (Bool) -> Void) {
        completion(true)
    }
    private func fail(_ key: String = "floating.unavailable") {
        close()
        message = L(key)
        failed = true
    }
    func close() {
        let returnTo = active && moved && !captions ? restore : nil
        active = false
        startup?.cancel(); timer?.cancel(); progressMotion?.cancel()
        displayedChapter = nil
        subscriptions.removeAll()
        pip?.delegate = nil
        pip?.stopPictureInPicture()
        pip = nil
        layer?.flushAndRemoveImage()
        layer = nil
        timebase = nil
        if ownsSession && speech?.hasSession != true {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
        ownsSession = false
        pages = []; lastFrame = ""
        save = nil; restore = nil; speech = nil
        presenting = false
        returnTo?(anchor)
    }
}

// The preview uses the very same display buffer as PiP. Only the system chrome
// is illustrative. This layer never starts playback or acquires an audio session.
private struct PreviewSurface: UIViewRepresentable {
    let sample: CMSampleBuffer
    func makeUIView(context: Context) -> FloatingVideoSurface.Surface {
        FloatingVideoSurface.Surface()
    }
    func updateUIView(_ view: FloatingVideoSurface.Surface, context: Context) {
        guard let layer = view.layer as? AVSampleBufferDisplayLayer else { return }
        layer.flush()
        layer.enqueue(sample)
    }
}

struct FloatingPagePreview: View {
    let speech: ReadingSpeech
    let anchor: ReadingAnchor
    let fourLines: Bool
    let palette: FloatingPalette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var showImages = true
    @State private var page: (content: FloatingBookPage, number: Int, total: Int)?
    @State private var sample: CMSampleBuffer?
    @State private var controls = true

    var body: some View {
        VStack(spacing: 12) {
            ZStack {
                Color(uiColor: UIColor(hex: palette.paper))
                if let sample {
                    PreviewSurface(sample: sample)
                    if controls {
                        GeometryReader { geo in
                            let w = geo.size.width, h = geo.size.height
                            Group {
                                symbol("xmark", size: w * 0.105).position(x: w * 0.10, y: h * 0.11)
                                symbol("pip.exit", size: w * 0.105).position(x: w * 0.90, y: h * 0.11)
                                symbol("gobackward.10", size: w * 0.155).position(x: w * 0.17, y: h * 0.5)
                                symbol("play.fill", size: w * 0.204).position(x: w * 0.50, y: h * 0.5)
                                symbol("goforward.10", size: w * 0.155).position(x: w * 0.83, y: h * 0.5)
                                if let page {
                                    let ratio = CGFloat(page.number) / CGFloat(page.total)
                                    ZStack(alignment: .leading) {
                                        Capsule().fill(.white.opacity(0.20))
                                        Capsule().fill(.white).frame(width: w * 0.85 * ratio)
                                    }
                                    .frame(width: w * 0.85, height: w * 0.024)
                                    .position(x: w * 0.50, y: h * 0.90)
                                }
                            }
                        }.accessibilityHidden(true)
                    }
                } else {
                    Text(L("floating.empty")).foregroundStyle(.white)
                }
            }
            .aspectRatio(1.2, contentMode: .fit)
            .frame(maxWidth: 330)
            .clipShape(RoundedRectangle(cornerRadius: 23, style: .continuous))
            .shadow(color: .black.opacity(0.12), radius: 8, y: 4)
            .contentShape(Rectangle())
            .animation(reduceMotion ? nil : .easeInOut(duration: 0.18), value: controls)
            .onTapGesture { controls.toggle() }
            .accessibilityLabel(L("appearance.preview"))
            Toggle(L("floating.preview_controls"), isOn: $controls).font(.subheadline)
        }
        .frame(maxWidth: .infinity)
        .task(id: [fourLines, showImages]) {
            let screen = FloatingReader.screen(speech: speech, chapter: anchor.chapter,
                direction: 1, point: anchor, fourLines: fourLines, showImages: showImages)
            page = screen.map { ($0.pages[$0.index], $0.index + 1, $0.pages.count) }
            render()
        }
        .onChange(of: palette) { _, _ in render() }
    }

    private func render() {
        sample = page.flatMap {
            FloatingReader.frame($0.content.text, caption: false, fourLines: fourLines, palette: palette, illustration: $0.content.illustration)
        }
    }

    private func symbol(_ name: String, size: CGFloat) -> some View {
        Image(systemName: name).font(.system(size: size * 0.43, weight: .medium))
            .foregroundStyle(.white).frame(width: size, height: size)
            .background(.white.opacity(0.12), in: Circle())
            .overlay(Circle().stroke(.white.opacity(0.15), lineWidth: 0.8))
    }
}

extension View {
    @ViewBuilder func floatingSheetSize() -> some View {
        if UIDevice.current.userInterfaceIdiom == .pad {
            if #available(iOS 18.0, *) {
                self.presentationSizing(.page)
            } else {
                self.presentationDetents([.large])
            }
        } else {
            self.presentationDetents([.medium, .large])
        }
    }
}
