import SwiftUI
import UIKit

enum ReaderPanel: String, Identifiable {
    case toc, search, annotations, correction, stats, speech, settings
    var id: String { rawValue }

    var closeLabel: String {
        switch self {
        case .speech: L("common.collapse")
        case .stats: L("settings.close")
        default: L("manage.done")
        }
    }
}

struct ReadingPanelSheet<Content: View>: View {
    let panel: ReaderPanel
    @Binding var detent: PresentationDetent
    @ViewBuilder var content: () -> Content
    @EnvironmentObject private var appearanceLink: AppearanceCoordinator
    @Environment(\.dismiss) private var dismiss

    private var resizeLabel: String {
        if panel == .speech {
            return detent == .large ? L("reader.collapse_tts_panel") : L("reader.expand_tts_panel")
        }
        return detent == .large ? L("reader.collapse_settings") : L("reader.expand_settings")
    }

    var body: some View {
        NavigationStack {
            content()
                .toolbar {
                    ToolbarItem(placement: .confirmationAction) {
                        Button(panel.closeLabel) { dismiss() }
                    }
                    if panel == .settings || panel == .speech {
                        ToolbarItem(placement: .topBarLeading) {
                            Button { detent = detent == .large ? .medium : .large } label: {
                                Image(systemName: detent == .large ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                            }.accessibilityLabel(resizeLabel)
                        }
                    }
                }
                .toolbarBackground(Color(uiColor: .systemGroupedBackground), for: .navigationBar)
                .toolbarBackground(.visible, for: .navigationBar)
        }
        .environment(\.colorScheme, appearanceLink.appDark ? .dark : .light)
        .tint(Color(uiColor: .systemBlue))
        .readerPanelSurface(appearance: appearanceLink)
        .presentationDetents([.medium, .large], selection: $detent)
        .presentationDragIndicator(.visible)
        .presentationBackgroundInteraction(panel == .speech ? .enabled(upThrough: .medium) : .disabled)
    }
}

struct FloatingSettingsSheet: View {
    let reader: FloatingReader
    let speech: ReadingSpeech
    let current: ReadingAnchor
    let save: (ReadingAnchor) -> Void
    let restore: (ReadingAnchor) -> Void
    @Environment(\.dismiss) private var dismiss
    @AppStorage("reader.floating.fourLines") private var fourLines = true
    @AppStorage("reader.floating.paper") private var floatingPaper = FloatingPalette().paper
    @AppStorage("reader.floating.ink") private var floatingInk = ""
    @AppStorage("reader.floating.transparency") private var floatingTransparency = 0.0
    private var floatingPalette: FloatingPalette {
        .init(paper: floatingPaper, ink: floatingInk, transparency: floatingTransparency)
    }
    @AppStorage("reader.floating.images") private var floatingImages = true
    @AppStorage("reader.floating.imageSeconds") private var imageSeconds = 5
    @AppStorage("reader.floating.speed") private var floatingSpeed = 300.0

    var body: some View {
        NavigationStack {
            Form {
                if UIDevice.current.userInterfaceIdiom == .pad {
                    Section(L("appearance.preview")) {
                        FloatingPagePreview(speech: speech, anchor: current, fourLines: fourLines, palette: floatingPalette, showImages: floatingImages)
                    }
                }
                Section(L("floating.layout")) {
                    Picker(L("floating.layout"), selection: $fourLines) {
                        Text(L("floating.two_lines")).tag(false)
                        Text(L("floating.four_lines")).tag(true)
                    }.pickerStyle(.segmented)
                    Toggle(L("floating.images"), isOn: $floatingImages)
                    if floatingImages {
                        Stepper("\(L("floating.image_seconds"))  \(imageSeconds)", value: $imageSeconds, in: 1...30)
                    }
                    FloatingPaletteControls(paper: $floatingPaper, ink: $floatingInk, transparency: $floatingTransparency)
                }
                Section {
                    Button { startFloating(.manual) } label: {
                        Label(L("floating.manual"), systemImage: "rectangle.on.rectangle")
                    }
                    Button { startFloating(.captions) } label: {
                        Label(L("floating.captions"), systemImage: "captions.bubble")
                    }
                    Button { startFloating(.automatic) } label: {
                        Label(L("floating.auto"), systemImage: "play.rectangle")
                    }
                    Stepper("\(L("floating.speed"))  \(Int(floatingSpeed))",
                            value: $floatingSpeed, in: 120...900, step: 60)
                } footer: { Text(L("floating.pip_hint")) }
            }.navigationTitle(L("floating.title")).navigationBarTitleDisplayMode(.inline)
        }.floatingSheetSize()
    }

    private func startFloating(_ mode: FloatingReader.Mode) {
        dismiss()
        reader.start(speech: speech, at: current, mode: mode, speed: floatingSpeed,
                     fourLines: fourLines, palette: floatingPalette, showImages: floatingImages,
                     imageSeconds: Double(imageSeconds), save: save, restore: restore)
    }
}
