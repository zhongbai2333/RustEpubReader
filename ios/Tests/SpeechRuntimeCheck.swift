#if DEBUG
import AVFoundation
import SwiftUI
import AVKit

// The default text fixture has stable offsets for the AVKit control tests.
// Use --floating-illustrations with Documents/floating.epub to exercise the real book bridge.
struct FloatingVerificationHost: View {
    @StateObject private var floating = FloatingReader()
    @State private var speech: ReadingSpeech?
    @State private var status = "Preparing"
    var body: some View {
        VStack(spacing: 24) {
            Text(floating.failed ? floating.message : status)
            if floating.presenting {
                FloatingVideoSurface(reader: floating).frame(width: 300, height: 250)
            }
            Button("Picture in Picture") { launch() }
        }.task {
            try? await Task.sleep(for: .seconds(1))
            launch()
        }
    }
    private func launch() {
        guard !floating.presenting else { return }
        let json = #"{"entry":{"id":"floating-fixture","title":"Floating","path":"","last_chapter":0,"last_opened":0},"chapters":[{"title":"One","blocks":[{"type":"Paragraph","core_block":0,"spans":[{"text":"雨后的山谷还笼着淡淡薄雾远处的灯火在溪流中摇曳。风从山间吹来，树叶轻响。他推开了窗户，望向远方。青石小路的尽头，一位旅人正撑伞走来。","style":"Normal"}]}]},{"title":"Two","blocks":[{"type":"Paragraph","core_block":0,"spans":[{"text":"第二章，风停了。","style":"Normal"}]}]}],"toc":[]}"#
        let book: PreviewBook
        do {
            if CommandLine.arguments.contains("--floating-illustrations") {
                let files = FileManager.default
                let root = files.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("FloatingBooks")
                let url = files.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("floating.epub")
                let client = CoreClient(root: root.path, device: "floating-check")
                let entry: LibraryEntry = try client.call("import", ["path": url.path])
                book = try client.call("open", ["id": entry.id])
            } else {
                book = try JSONDecoder().decode(PreviewBook.self, from: Data(json.utf8))
            }
        } catch {
            status = error.localizedDescription
            return
        }
        let player = ReadingSpeech(book: book)
        speech = player
        status = AVPictureInPictureController.isPictureInPictureSupported() ? "Ready" : "Unavailable"
        floating.start(speech: player, at: .init(chapter: 0), mode: .manual, speed: 600,
                       fourLines: !CommandLine.arguments.contains("--floating-large"),
                       save: { status = $0.chapter == 1 ? "Second chapter" : "Offset \($0.charOffset)" }, restore: { status = "Restored \($0.charOffset)" })
    }
}
import Foundation

// Real iOS player/state checks use generated WAV; service checks use actual
// returned speech. This diagnostic owns a separate preferences suite only.
@MainActor enum SpeechRuntimeCheck {
    static func verifyFloating() {
        let body = String(repeating: "a😀e\u{301}", count: 60)
        let pages = SpeechText.units([.init(text: body, anchor: .init(chapter: 2, block: 5, charOffset: 21))],
                                     from: .init(chapter: 2), limit: 24)
        let buffer = FloatingReader.frame(Array(repeating: String(repeating: "阅", count: 15), count: 4).joined(separator: "\n"), caption: true, fourLines: true)
        let large = FloatingReader.frame("山谷来信\n雾中的车站", caption: false, fourLines: false)
        let pixel = buffer.flatMap { CMSampleBufferGetImageBuffer($0) }
        func hasText(_ rows: Range<Int>, in image: CVPixelBuffer? = nil) -> Bool {
            guard let pixel = image ?? pixel else { return false }
            CVPixelBufferLockBaseAddress(pixel, .readOnly)
            defer { CVPixelBufferUnlockBaseAddress(pixel, .readOnly) }
            guard let base = CVPixelBufferGetBaseAddress(pixel) else { return false }
            for y in rows {
                let row = base.advanced(by: y * CVPixelBufferGetBytesPerRow(pixel)).assumingMemoryBound(to: UInt8.self)
                for x in 0..<960 where row[x * 4 + 1] > 100 { return true }
            }
            return false
        }
        func fixture(width: CGFloat) -> String {
            UIGraphicsImageRenderer(size: CGSize(width: width, height: 10)).pngData { renderer in
                UIColor.green.setFill()
                renderer.fill(CGRect(x: 0, y: 0, width: width, height: 10))
            }.base64EncodedString()
        }
        let png = fixture(width: 40)
        let banner = FloatingReader.frame("", caption: false, fourLines: true, illustration: fixture(width: 55))
        let picture = FloatingReader.frame("", caption: false, fourLines: true, illustration: png)
        let sample = BookBlock(type: "Image", core_block: 0, core_char_offset: 0, level: nil, spans: nil, data: png, alt: String(repeating: "图片说明", count: 10))
        let paragraph = BookBlock(type: "Paragraph", core_block: 0, core_char_offset: 0, level: nil, spans: nil, data: nil, alt: nil)
        let mixed = FloatingBookPage.paginate(SpeechText.units([.init(text: "abc", anchor: .init(chapter: 0))],
            from: .init(chapter: 0)), blocks: [sample, paragraph, sample, sample], chapter: 0, fourLines: true, wide: false)
        let timed = FloatingBookPage(text: "读😀书。\n第二行!", anchor: .init(chapter: 0), end: .init(chapter: 0))
        let first = FloatingReader.timeline(page: 1, total: 4)
        let last = FloatingReader.timeline(page: 4, total: 4)
        let checks = [
            "pageTiming": timed.delayMs(speed: 300, imageSeconds: 5, afterManualTurn: true) == 4540 &&
                mixed.first?.delayMs(speed: 300, imageSeconds: 1, afterManualTurn: false) == 1000,
            "picturesInOrder": mixed.map { $0.illustration != nil } == [true, false, true, true] && mixed[1].text == "abc",
            "bannerClearsControls": banner.flatMap { CMSampleBufferGetImageBuffer($0) }.map {
                hasText(136..<276, in: $0) && !hasText(0..<130, in: $0) && !hasText(279..<800, in: $0)
            } ?? false,
            "pictureFit": picture.flatMap { CMSampleBufferGetImageBuffer($0) }.map {
                hasText(310..<490, in: $0) && !hasText(0..<270, in: $0) && !hasText(530..<800, in: $0)
            } ?? false,
            "firstOfFour": first.position.seconds / first.range.duration.seconds == 0.25,
            "lastOfFour": last.position.seconds / last.range.duration.seconds > 0.999 &&
                last.range.duration.seconds - last.position.seconds >= 30,
            "clearControls": !hasText(0..<130) && !hasText(279..<521) && !hasText(660..<800),
            "fourLines": [176, 245, 555, 624].allSatisfy { hasText(($0 - 15)..<($0 + 15)) },
            "twoLines": large.flatMap { CMSampleBufferGetImageBuffer($0) }.map {
                hasText(130..<270, in: $0) && hasText(540..<690, in: $0) && !hasText(270..<540, in: $0)
            } ?? false,
            "exactText": pages.map(\.text).joined() == body,
            "scalarAnchors": pages.last?.end.charOffset == 21 + body.unicodeScalars.count,
            "continuous": zip(pages,pages.dropFirst()).allSatisfy { $0.end == $1.anchor },
            "frame": pixel.map { CVPixelBufferGetWidth($0) == 960 && CVPixelBufferGetHeight($0) == 800 } ?? false,
            "backgroundAudio": (Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String])?.contains("audio") == true
        ]
        let target = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("floating-verification.json")
        try? JSONEncoder().encode(checks).write(to: target, options: .atomic)
    }

    static func run() async {
        var report: [String: Any] = [:]
        let suite = "speech-check-\(UUID().uuidString)"
        let preferences = UserDefaults(suiteName: suite)!
        defer { preferences.removePersistentDomain(forName: suite) }
        do {
            let book = try JSONDecoder().decode(PreviewBook.self, from: Data(#"{"entry":{"id":"speech-fixture","title":"Speech fixture","path":"","last_chapter":0,"last_opened":0},"chapters":[{"title":"One","blocks":[{"type":"Paragraph","core_block":0,"spans":[{"text":"甲😀乙。","style":"Normal"}]},{"type":"Image","core_block":1},{"type":"Paragraph","core_block":2,"spans":[{"text":"丙丁。","style":"Normal"}]}]},{"title":"Two","blocks":[{"type":"Paragraph","core_block":0,"spans":[{"text":"戊己。","style":"Normal"}]}]}],"toc":[]}"#.utf8))
            let wav = waveform()
            let speech = ReadingSpeech(book: book, defaults: preferences) { _, _, _ in
                try await Task.sleep(for: .milliseconds(250))
                return .init(data: wav)
            }
            speech.start(at: .init(chapter: 0)); speech.pause()
            try await Task.sleep(for: .milliseconds(500))
            report["pause_during_preparation"] = speech.state == .paused
            speech.resume()
            report["resume_player"] = await wait { speech.state == .playing }
            speech.pause(); speech.next()
            try await Task.sleep(for: .milliseconds(350))
            report["skip_image_and_remain_paused"] = speech.highlight?.start.block == 2 && speech.state == .paused
            speech.previous()
            try await Task.sleep(for: .milliseconds(350))
            report["previous_readable_block"] = speech.highlight?.start.block == 0 && speech.state == .paused
            speech.detach(); speech.next()
            report["manual_navigation_detaches"] = !speech.following
            speech.follow(); report["follow_recovers"] = speech.following
            speech.stop(); speech.start(at: .init(chapter: 0)); speech.next(); speech.stop()
            try await Task.sleep(for: .milliseconds(600))
            report["stop_rejects_stale_audio"] = speech.state == .idle && speech.highlight == nil
            speech.start(at: .init(chapter: 0, block: 2))
            report["cross_chapter_playback"] = await wait { speech.highlight?.start.chapter == 1 && speech.state == .playing }
            report["natural_completion"] = await wait { speech.state == .finished && speech.highlight == nil }
            speech.setVolume(0.45); speech.setRate(1.25); speech.setVoice("zh-CN-YunxiNeural")
            let reloaded = ReadingSpeech(book: book, defaults: preferences)
            report["settings_persist"] = reloaded.source == .online && reloaded.onlineVoice == "zh-CN-YunxiNeural" && reloaded.rate == 1.25 && reloaded.volume == 0.45
            speech.stop(); reloaded.stop()
            let failed = ReadingSpeech(book: book, defaults: preferences) { _, _, _ in throw SpeechServiceError.invalidResponse }
            failed.start(at: .init(chapter: 0))
            report["online_failure_no_silent_fallback"] = await wait { failed.state == .failed && failed.source == .online }
            failed.stop()
            let source = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
                .appendingPathComponent("speech-source.epub")
            if FileManager.default.fileExists(atPath: source.path) {
                let root = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
                    .appendingPathComponent("SpeechChapterCheck")
                let client = CoreClient(root: root.path, device: "speech-chapter-check")
                let entry: LibraryEntry = try client.call("import", ["path": source.path])
                let lazyBook: PreviewBook = try client.call("open", ["id": entry.id])
                guard lazyBook.loadsChapters else { throw CoreFailure(message: "Expected chapter-backed speech source") }
                let lazy = ReadingSpeech(book: lazyBook, defaults: preferences) { _, _, _ in .init(data: wav) }
                lazy.prepareText(at: .init(chapter: 0))
                report["chapter_backed_play_enabled"] = lazy.startingIndex(at: .init(chapter: 0)) != nil
                lazy.start(at: .init(chapter: 0)); lazy.pause()
                try await Task.sleep(for: .milliseconds(100))
                let before = lazy.units.map(\.text)
                lazy.prepareText(at: .init(chapter: lazyBook.chapters.count - 1))
                report["panel_preserves_active_speech"] = lazy.units.map(\.text) == before && lazy.state == .paused
                report["chapter_backed_cache_bounded"] = (lazyBook.chapterSource?.residentCount ?? 0) <= 2
                lazy.stop()
            }
        } catch { report["state_check_error"] = safeError(error) }
        do {
            let online = try await EdgeSpeech.synthesize(text: "春江潮水连海平，海上明月共潮生。", voice: "zh-CN-XiaoxiaoNeural", rate: 1)
            let player = try AVAudioPlayer(data: online.data)
            try AVAudioSession.sharedInstance().setCategory(.playback, mode: .spokenAudio)
            try AVAudioSession.sharedInstance().setActive(true)
            report["online_audio_bytes"] = online.data.count
            report["online_word_markers"] = online.markers.count
            report["online_decoded_seconds"] = player.duration
            report["online_player_started"] = player.prepareToPlay() && player.play()
            try await Task.sleep(for: .milliseconds(400)); player.pause()
            report["online_player_advanced"] = player.currentTime > 0
            player.stop()
        } catch { report["online_error"] = safeError(error) }
        do {
            let voices = AVSpeechSynthesisVoice.speechVoices()
            report["system_voice_count"] = voices.count
            if let voice = AVSpeechSynthesisVoice(language: "zh-CN") ?? voices.first {
                let native = try await SystemSpeech.synthesize(text: "春江潮水连海平。", voice: voice.identifier, rate: 1)
                let player = try AVAudioPlayer(data: native.data)
                report["system_audio_bytes"] = native.data.count
                report["system_decoded_seconds"] = player.duration
                report["system_player_started"] = player.prepareToPlay() && player.play()
                try await Task.sleep(for: .milliseconds(400)); player.stop()
            }
        } catch { report["system_error"] = safeError(error) }
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        let target = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("speech-verification.json")
        if let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]) { try? data.write(to: target, options: .atomic) }
    }
    private static func wait(_ condition: () -> Bool) async -> Bool {
        for _ in 0..<100 {
            if condition() { return true }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return false
    }
    private static func safeError(_ error: Error) -> String { let e = error as NSError; return "\(e.domain):\(e.code)" }
    private static func waveform() -> Data {
        let count = 8000
        var result = Data()
        func ascii(_ value: String) { result.append(contentsOf: value.utf8) }
        func u16(_ value: UInt16) { var v = value.littleEndian; withUnsafeBytes(of: &v) { result.append(contentsOf: $0) } }
        func u32(_ value: UInt32) { var v = value.littleEndian; withUnsafeBytes(of: &v) { result.append(contentsOf: $0) } }
        ascii("RIFF"); u32(UInt32(36 + count * 2)); ascii("WAVEfmt "); u32(16); u16(1); u16(1); u32(16000); u32(32000); u16(2); u16(16); ascii("data"); u32(UInt32(count * 2))
        for sample in 0..<count { u16(UInt16(bitPattern: Int16(sin(Double(sample) * 2 * .pi * 330 / 16000) * 1000))) }
        return result
    }
}
#endif
