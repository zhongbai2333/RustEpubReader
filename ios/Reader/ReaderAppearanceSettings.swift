import SwiftUI
import UIKit

/// Both the reading surface and the sheet observe the same persisted preferences.
struct ReaderDisplaySettings: DynamicProperty {
    @AppStorage("preview.readingStyle") var readingMode = "paging"
    @AppStorage("preview.pageAnimation") var pageAnimation = "curl"
    @AppStorage("preview.cssPolicy") var cssPolicy = "mixed"
    @AppStorage("preview.scriptsEnabled") var scriptsEnabled = true
    @AppStorage("preview.showImmersiveStatus") var showImmersiveStatus = true
    @AppStorage("preview.fontSize") var fontSize = 18.0
    @AppStorage("preview.lineHeight") var lineHeight = 1.65
    // Preserve the old key for the Chinese font during the split.
    @AppStorage("preview.fontName") var fontName = "PingFangSC-Regular"
    @AppStorage("preview.latinFontName") var latinFontName = "Helvetica"
    @AppStorage("preview.theme") var theme = "paper"
    @AppStorage(ReadingAppearance.storageKey) var appearanceJSON = ""
    @AppStorage("preview.backgroundHex") var backgroundHex = "F7F2E8"
    @AppStorage("preview.textHex") var textHex = "252525"
    @AppStorage("preview.paragraphSpacing") var paragraphSpacing = 0.65
    @AppStorage("preview.pageMargin") var pageMargin = 24.0
    @AppStorage(ReadingSpread.preferenceKey) var forceSingleColumn = false
    @AppStorage("preview.firstLineIndent") var firstLineIndent = 2.0
    @AppStorage("preview.justified") var justified = true
    @AppStorage("preview.backgroundImageEnabled") var backgroundImageEnabled = true
    @AppStorage("preview.backgroundImageOpacity") var backgroundImageOpacity = 0.22

    var policy: ReaderNativeStyles.Policy {
        .init(css: cssPolicy, scripts: scriptsEnabled)
    }

    var appearance: Binding<ReadingAppearance> {
        Binding(get: { ReadingAppearance.decode(appearanceJSON) }, set: { appearanceJSON = $0.encoded })
    }

    func options(dark: Bool, reduceMotion: Bool, nativeRevision: Int) -> ReaderOptions {
        let paint = ReadingAppearance.decode(appearanceJSON).style[dark: dark]
        return ReaderOptions(
            fontSize: fontSize, lineHeight: lineHeight, fontName: latinFontName, theme: "custom",
            sliding: pageAnimation != "curl" || reduceMotion, backgroundHex: paint.paper, textHex: paint.ink,
            paragraphSpacing: paragraphSpacing, pageMargin: pageMargin, firstLineIndent: firstLineIndent,
            justified: justified, cjkFontName: fontName, nativeRevision: nativeRevision,
            readingMode: ReadingMode.resolve(style: readingMode, animation: pageAnimation),
            backgroundImageName: paint.image, backgroundImageEnabled: !paint.image.isEmpty,
            backgroundImageOpacity: paint.strength, forceSingleColumn: forceSingleColumn
        )
    }

    func resetDisplay() {
        appearanceJSON = ReadingAppearance().encoded
        fontSize = 18
        lineHeight = 1.65
        fontName = "PingFangSC-Regular"
        latinFontName = "Helvetica"
        readingMode = "paging"
        pageAnimation = "curl"
        paragraphSpacing = 0.65
        pageMargin = 24
        firstLineIndent = 2
        justified = true
        cssPolicy = "mixed"
        forceSingleColumn = false
        // Retain legacy defaults for older clients. Leave language and scripts alone.
        theme = "paper"
        backgroundHex = "F7F2E8"
        textHex = "252525"
        backgroundImageEnabled = false
        backgroundImageOpacity = 0.22
    }
}

struct ReaderAppearanceSettings: View {
    @ObservedObject private var readerI18n = ReaderI18n.shared
    @EnvironmentObject private var appearanceLink: AppearanceCoordinator
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var confirmReset = false
    @State private var choosingLanguage = false
    private var display = ReaderDisplaySettings()

    var body: some View {
        Form {
            ReadingAppearanceControls(value: display.appearance, activeDark: appearanceLink.readingDark, fontName: display.fontName, fontSize: display.fontSize)
            Section {NavigationLink(L("services.title")){NativeServiceSettings()}}

            Section {
                Text(L("settings.reading_mode_label")).font(.subheadline).foregroundStyle(.secondary)
                Picker(L("settings.reading_mode_label"), selection: display.$readingMode) {
                    Text(L("toolbar.scroll_mode")).tag("scroll"); Text(L("toolbar.page_mode")).tag("paging")
                }.pickerStyle(.segmented)
                Text(L("settings.page_turn_animation")).font(.subheadline).foregroundStyle(.secondary)
                Picker(L("settings.page_turn_animation"), selection: display.$pageAnimation) {
                    Text(L("settings.realistic")).tag("curl"); Text(L("settings.slide")).tag("slide"); Text(L("settings.cover")).tag("cover"); Text(L("settings.none")).tag("none")
                }.pickerStyle(.segmented)
            } header: { Text(L("settings.page_turn_method")) } footer: {
                Text(L("settings.reading_mode_desc"))
                if reduceMotion && display.pageAnimation == "curl" {
                    Text(L("settings.reduce_motion_hint"))
                }
            }
            Section(L("settings.font_group")) {
                HStack {
                    Button { display.fontSize = max(14, display.fontSize - 1) } label: { Text("A").font(.system(size: 18)).frame(width: 44, height: 44) }
                        .disabled(display.fontSize <= 14).accessibilityLabel(L("settings.font_smaller"))
                    Spacer()
                    Text("\(Int(display.fontSize)) pt").font(.title3).monospacedDigit().accessibilityLabel(L("settings.font_size_label")).accessibilityValue("\(Int(display.fontSize))")
                    Spacer()
                    Button { display.fontSize = min(28, display.fontSize + 1) } label: { Text("A").font(.system(size: 28)).frame(width: 44, height: 44) }
                        .disabled(display.fontSize >= 28).accessibilityLabel(L("settings.font_larger"))
                }.buttonStyle(.plain)
                NavigationLink {
                    ReaderFontPicker(selection: display.$latinFontName, kind: .latin)
                } label: {
                    HStack { Text(L("settings.english_font")); Spacer(); Text(ReaderFontPicker.label(UIFont(name: display.latinFontName, size: 18)?.familyName ?? display.latinFontName)).foregroundStyle(.secondary).lineLimit(1) }
                }
                NavigationLink {
                    ReaderFontPicker(selection: display.$fontName, kind: .chinese)
                } label: {
                    HStack { Text(L("settings.chinese_font")); Spacer(); Text(ReaderFontPicker.label(UIFont(name: display.fontName, size: 18)?.familyName ?? display.fontName)).foregroundStyle(.secondary).lineLimit(1) }
                }
            }
            .disabled(display.cssPolicy == "publisher")
            Section {
                Picker(L("settings.layout_style"), selection: display.$cssPolicy) {
                    Text(L("settings.layout_native")).tag("none");Text(L("settings.layout_mixed")).tag("mixed");Text(L("settings.layout_classic")).tag("publisher")
                }.pickerStyle(.segmented)
            } header: {Text(L("settings.layout_style"))} footer: {
                Text(display.cssPolicy == "none" ? L("settings.layout_native_desc") : display.cssPolicy == "publisher" ? L("settings.layout_classic_desc") : L("settings.layout_mixed_desc"))
            }

            Section {
                Toggle(L("settings.force_single_column"), isOn: display.$forceSingleColumn)
                Group {
                    settingSlider(L("settings.line_height"), value: display.$lineHeight, range: 1.2...2.2, step: 0.05, label: String(format: L("settings.line_height_value"), locale: ReaderI18n.shared.locale, display.lineHeight))
                    settingSlider(L("settings.para_spacing"), value: display.$paragraphSpacing, range: 0...1.5, step: 0.05, label: String(format: L("settings.line_height_value"), locale: ReaderI18n.shared.locale, display.paragraphSpacing))
                    settingSlider(L("settings.margins"), value: display.$pageMargin, range: 16...48, step: 2, label: "\(Int(display.pageMargin)) pt").disabled(display.cssPolicy != "none")
                    settingSlider(L("settings.text_indent"), value: display.$firstLineIndent, range: 0...2, step: 1, label: L("settings.margin_value", Int(display.firstLineIndent))).disabled(display.cssPolicy != "none")
                    Toggle(L("settings.justify_text"), isOn: display.$justified).disabled(display.cssPolicy != "none")
                }.disabled(display.cssPolicy == "publisher")
            } header: { Text(L("settings.typography")) } footer: {
                Text(L("settings.force_single_column_desc"))
            }
            Section {
                NavigationLink(L("settings.more")) {
                    Form {
                        Section {
                            Button {choosingLanguage=true} label: {
                                HStack {Text(L("language.title"));Spacer();Text(readerI18n.choiceLabel).foregroundStyle(.secondary);Image(systemName:"chevron.right").font(.caption).foregroundStyle(.tertiary)}
                            }.foregroundStyle(.primary)
                        }
                        Section {
                            Toggle(L("settings.immersive_status_info"), isOn: display.$showImmersiveStatus)
                        } footer: {Text(L("settings.immersive_status_info_desc"))}
                        Section {
                            Toggle(L("settings.book_scripts"), isOn: display.$scriptsEnabled)
                        } footer: {Text(L("settings.book_scripts_desc"))}
                        Section {
                            Button(L("settings.reset_display")) {confirmReset = true}
                        } footer: {Text(L("settings.reset_display_scope"))}
                    }.navigationTitle(L("settings.more")).navigationBarTitleDisplayMode(.inline)
                        .alert(L("settings.reset_title"),isPresented:$confirmReset) {
                            Button(L("share.cancel"),role:.cancel) {}
                            Button(L("settings.reset_confirm")) {display.resetDisplay()}
                        } message: {
                            Text(L("settings.reset_message"))
                        }
                }
            }
        }.navigationTitle(L("settings.appearance_title")).navigationBarTitleDisplayMode(.inline)
            .tint(Color(uiColor: .systemBlue))
            .sheet(isPresented:$choosingLanguage) {ReaderLanguagePicker()}
    }
    private func settingSlider(_ title: String, value: Binding<Double>, range: ClosedRange<Double>, step: Double, label: String) -> some View {
        VStack(spacing: 4) {
            LabeledContent(title, value: label).font(.subheadline)
            Slider(value: value, in: range, step: step).accessibilityLabel(title)
        }
    }
}
