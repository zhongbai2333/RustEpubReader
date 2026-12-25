package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.ui.theme.ReaderGeometry
import com.zhongbai233.epub.reader.util.FontItem
import com.zhongbai233.epub.reader.viewmodel.LookupService
import com.zhongbai233.epub.reader.viewmodel.ReaderCorrections
import com.zhongbai233.epub.reader.viewmodel.ReaderSettings
import java.io.File

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReaderSettingsSheet(
    settings: ReaderSettings,
    publication: ReaderPublication,
    appearance: ReaderAppearance,
    onDismiss: () -> Unit,
) {
    val layout = settings.layout
    val cssPolicy = publication.css
    var more by rememberSaveable { mutableStateOf(false) }
    var fontPicker by remember { mutableStateOf(false) }
    var latinPicker by remember { mutableStateOf(false) }
    var confirmReset by rememberSaveable { mutableStateOf(false) }
    val readingScroll = rememberScrollState()
    val moreScroll = rememberScrollState()
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val closeSheet = rememberReaderSheetDismiss(sheet, onDismiss)
    val manualTypography = cssPolicy != "publisher"
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, sheetMaxWidth = 560.dp,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(0.92f)) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                if (more) IconButton(onClick = { more = false }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, I18n.t("settings.back")) }
                Text(I18n.t(if (more) "settings.more" else "settings.appearance_title"), style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                TextButton(onClick = closeSheet) { Text(I18n.t("settings.done")) }
            }
            Column(Modifier.weight(1f).verticalScroll(if (more) moreScroll else readingScroll).padding(horizontal = 16.dp).padding(bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                if (more) {
                    MoreSettings(settings, publication) { confirmReset = true }
                } else {
                    SettingsGroup("") {
                        AppearanceLinkageSettings(
                            settings.appearanceLinkage, settings.systemAppearanceDark, settings.ambientAppearanceDark,
                            settings.ambientSensorAvailable, settings::updateAppearanceLinkage,
                        )
                    }
                    SettingsGroup("") {
                        ReadingAppearanceSettings(
                            settings.readingAppearance, settings.readingDark,
                            layout.fontSize, appearance.fontFamily, settings::updateReadingAppearance,
                        )
                    }
                    SettingsGroup(I18n.t("settings.page_turn_method")) {
                        Text(I18n.t("settings.reading_mode"))
                        SettingChoices(listOf(I18n.t("settings.scroll"), I18n.t("settings.paging")), if (layout.scroll) 0 else 1) {
                            settings.updateLayout { copy(scroll = it == 0) }
                        }
                        Text(I18n.t("settings.page_animation"))
                        val animations = listOf("Realistic", "Slide", "Cover", "None")
                        val labels = listOf("settings.realistic", "settings.slide", "settings.cover", "settings.none")
                        SettingChoices(labels.map { I18n.t(it) }, animations.indexOf(layout.pageAnimation)) {
                            settings.updateLayout { copy(pageAnimation = animations[it]) }
                        }
                    }
                    SettingsGroup(I18n.t("settings.font_group")) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                            TextButton(
                                onClick = { settings.updateLayout { copy(fontSize = fontSize - 1) } },
                                enabled = manualTypography && layout.fontSize > 12,
                                modifier = Modifier.size(48.dp).semantics { contentDescription = I18n.t("settings.font_smaller") },
                            ) { Text("A", style = MaterialTheme.typography.titleMedium) }
                            Text(layout.fontSize.toInt().toString(), style = MaterialTheme.typography.titleLarge)
                            TextButton(
                                onClick = { settings.updateLayout { copy(fontSize = fontSize + 1) } },
                                enabled = manualTypography && layout.fontSize < 40,
                                modifier = Modifier.size(48.dp).semantics { contentDescription = I18n.t("settings.font_larger") },
                            ) { Text("A", style = MaterialTheme.typography.headlineMedium) }
                        }
                        Slider(
                            value = layout.fontSize, valueRange = 12f..40f, enabled = manualTypography,
                            onValueChange = { settings.updateLayout { copy(fontSize = it) } },
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                        FontChoice(I18n.t("settings.chinese_font"), layout.fontFamily, manualTypography) { fontPicker = true }
                        FontChoice(I18n.t("settings.english_font"), layout.latinFontFamily, true) { latinPicker = true }
                        if (!manualTypography) Text(I18n.t("settings.publisher_locked"), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    SettingsGroup(I18n.t("settings.layout_style")) {
                        val policies = listOf("none", "mixed", "publisher")
                        SettingChoices(
                            listOf(I18n.t("settings.layout_native"), I18n.t("settings.layout_mixed"), I18n.t("settings.layout_classic")),
                            policies.indexOf(cssPolicy),
                        ) { publication.updateCss(policies[it]) }
                        val description = when (cssPolicy) {
                            "none" -> I18n.t("settings.layout_native_desc")
                            "publisher" -> I18n.t("settings.layout_classic_desc_short")
                            else -> I18n.t("settings.layout_mixed_desc_short")
                        }
                        Text(description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    SettingsGroup(I18n.t("settings.layout_group")) {
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(I18n.t("settings.force_single_column"))
                                Text(I18n.t("settings.force_single_column_desc"), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            Switch(checked = layout.forceSingleColumn, onCheckedChange = {
                                settings.updateLayout { copy(forceSingleColumn = it) }
                            })
                        }
                        SettingValueSlider(I18n.t("settings.line_spacing"), layout.lineSpacing, 1f..3f, manualTypography) {
                            settings.updateLayout { copy(lineSpacing = it) }
                        }
                        SettingValueSlider(I18n.t("settings.para_spacing"), layout.paraSpacing, 0f..2f, manualTypography) {
                            settings.updateLayout { copy(paraSpacing = it) }
                        }
                        SettingValueSlider(I18n.t("settings.text_indent"), layout.textIndent.toFloat(), 0f..4f,
                            cssPolicy == "none", "${layout.textIndent} ${I18n.t("settings.chars")}") {
                            settings.updateLayout { copy(textIndent = it.toInt()) }
                        }
                        SettingValueSlider(I18n.t("settings.heading_scale"), layout.titleFontScale, 1f..2.5f, cssPolicy == "none") {
                            settings.updateLayout { copy(titleFontScale = it) }
                        }
                    }
                    SettingsGroup("") {
                        Row(Modifier.fillMaxWidth().heightIn(min=48.dp).clickable { more = true }, verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) { Text(I18n.t("settings.more")); Text(I18n.t("settings.more_summary"), style=MaterialTheme.typography.bodySmall, color=MaterialTheme.colorScheme.onSurfaceVariant) }
                            Icon(Icons.Default.ChevronRight, null)
                        }
                    }

                }
            }
        }
    }
    if (confirmReset) AlertDialog(
        onDismissRequest = { confirmReset = false },
        title = { Text(I18n.t("settings.reset_title")) },
        text = { Text(I18n.t("settings.reset_message")) },
        confirmButton = {
            TextButton(onClick = {
                settings.resetDisplay()
                publication.resetCss()
                confirmReset = false
            }) { Text(I18n.t("settings.reset_confirm")) }
        },
        dismissButton = { TextButton(onClick = { confirmReset = false }) { Text(I18n.t("common.cancel")) } },
    )
    if (latinPicker) ReaderSettingFontPicker(
        layout.latinFontFamily, appearance.fonts, onDismiss = { latinPicker = false }, latin = true,
        onSelect = { settings.updateLayout { copy(latinFontFamily = it) } },
    )
    if (fontPicker) ReaderSettingFontPicker(
        layout.fontFamily, appearance.fonts, onDismiss = { fontPicker = false },
        onSelect = { settings.updateLayout { copy(fontFamily = it) } },
    )
}

@Composable
private fun FontChoice(label: String, name: String, enabled: Boolean, choose: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(enabled = enabled, onClick = choose),
        verticalAlignment = Alignment.CenterVertically) {
        Text(label)
        Spacer(Modifier.width(12.dp))
        Text(
            if (name.isEmpty()) I18n.t("fonts.follow_chinese") else friendlyFontLabel(name),
            modifier = Modifier.weight(1f).padding(end = 8.dp), textAlign = TextAlign.End,
            maxLines = 1, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Icon(Icons.Default.ChevronRight, null)
    }
}

@Composable
private fun MoreSettings(settings: ReaderSettings, publication: ReaderPublication, reset: () -> Unit) {
    Text(I18n.t("settings.language"))
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        I18n.availableLanguages.forEach { (code, label) ->
            FilterChip(
                selected = if (I18n.isAuto) code == "auto" else code == I18n.currentCode,
                onClick = { settings.updateLanguage(code) },
                label = { Text(label) },
            )
        }
    }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(I18n.t("settings.immersive_status_info"))
            Text(I18n.t("settings.immersive_status_info_desc"), style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = settings.showImmersiveStatus, onCheckedChange = settings::updateShowImmersiveStatus)
    }
    HorizontalDivider()
    Text(I18n.t("services.title"), style = MaterialTheme.typography.titleMedium)
    Text(I18n.t("services.notice"), style = MaterialTheme.typography.bodySmall)
    var showProtocol by remember { mutableStateOf(false) }
    TextButton(onClick = { showProtocol = !showProtocol }) { Text(I18n.t("services.json")) }
    if (showProtocol) Text(I18n.t("services.protocol"), style = MaterialTheme.typography.bodySmall)
    LookupFields(settings.translation, I18n.t("settings.translate_section"),
        I18n.t("settings.translate_api_url"), I18n.t("settings.translate_api_key"))
    LookupFields(settings.dictionary, I18n.t("settings.dictionary_section"),
        I18n.t("settings.dictionary_api_url"), I18n.t("settings.dictionary_api_key"))
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(I18n.t("settings.book_scripts"), modifier = Modifier.weight(1f))
        Switch(checked = publication.scripts, onCheckedChange = publication::updateScripts)
    }
    Text(I18n.t("settings.book_scripts_desc"), style = MaterialTheme.typography.bodySmall)
    TextButton(onClick = reset, modifier = Modifier.fillMaxWidth()) { Text(I18n.t("settings.reset_display")) }
    Text(I18n.t("settings.reset_display_scope"), style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun LookupFields(service: LookupService, title: String, urlLabel: String, keyLabel: String) {
    var reveal by remember { mutableStateOf(false) }
    Text(title, style = MaterialTheme.typography.labelLarge)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilterChip(selected = service.provider == "openai", onClick = { service.updateProvider("openai") },
            label = { Text(I18n.t("services.openai")) })
        FilterChip(selected = service.provider == "json", onClick = { service.updateProvider("json") },
            label = { Text(I18n.t("services.json")) })
    }
    if (service.provider == "openai") {
        OutlinedTextField(
            value = service.model, onValueChange = service::updateModel, label = { Text(I18n.t("services.model")) },
            singleLine = true, modifier = Modifier.fillMaxWidth(), shape = ReaderGeometry.Shape,
        )
        Text(I18n.t("services.openai_hint"), style = MaterialTheme.typography.bodySmall)
    }
    OutlinedTextField(
        value = service.url, onValueChange = service::updateUrl, label = { Text(urlLabel) },
        singleLine = true, modifier = Modifier.fillMaxWidth(), shape = ReaderGeometry.Shape,
    )
    OutlinedTextField(
        value = service.key, onValueChange = service::updateKey, label = { Text(keyLabel) },
        singleLine = true, modifier = Modifier.fillMaxWidth(), shape = ReaderGeometry.Shape,
        visualTransformation = if (reveal) VisualTransformation.None else PasswordVisualTransformation(),
        trailingIcon = {
            IconButton(onClick = { reveal = !reveal }) {
                Icon(if (reveal) Icons.Default.VisibilityOff else Icons.Default.Visibility, contentDescription = null)
            }
        },
        placeholder = { Text("sk-...") },
    )
}

@Composable
private fun SettingsGroup(title: String, content: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if(title.isNotEmpty()) Text(title, modifier=Modifier.padding(start=4.dp), style=MaterialTheme.typography.labelLarge, color=MaterialTheme.colorScheme.onSurfaceVariant)
        Surface(shape=RoundedCornerShape(16.dp), color=MaterialTheme.colorScheme.surface) {
            Column(Modifier.fillMaxWidth().padding(12.dp), verticalArrangement=Arrangement.spacedBy(8.dp), content=content)
        }
    }
}
@Composable
private fun SettingChoices(labels: List<String>, selected: Int, onSelect: (Int)->Unit) {
    Row(horizontalArrangement=Arrangement.spacedBy(4.dp)) { labels.forEachIndexed { index, label ->
        OutlinedButton(onClick={onSelect(index)}, modifier=Modifier.weight(1f).heightIn(min=44.dp), shape=RoundedCornerShape(10.dp),
            contentPadding=PaddingValues(horizontal=6.dp), colors=ButtonDefaults.outlinedButtonColors(containerColor=if(selected==index) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent),
            border=androidx.compose.foundation.BorderStroke(1.dp, if(selected==index) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant)) { Text(label,maxLines=1) }
    } }
}
@Composable
private fun SettingValueSlider(
    title: String, value: Float, range: ClosedFloatingPointRange<Float>, enabled: Boolean,
    label: String = "%.1f".format(I18n.locale, value), onChange: (Float) -> Unit,
) {
    Column { Row(Modifier.fillMaxWidth()) { Text(title,style=MaterialTheme.typography.bodyMedium,modifier=Modifier.weight(1f)); Text(label,style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant) }
        Slider(value=value.coerceIn(range.start,range.endInclusive),onValueChange=onChange,valueRange=range,enabled=enabled)
    }
}
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReaderSettingFontPicker(selected:String, fonts:List<FontItem>, onDismiss:()->Unit,onSelect:(String)->Unit,latin:Boolean=false) {
    var search by rememberSaveable {mutableStateOf("")}
    var downloads by rememberSaveable {mutableStateOf(false)}
    val catalog = remember(fonts) { (listOf(FontItem("Sans",""),FontItem("Serif",""),FontItem("Monospace",""))+fonts).distinctBy {it.displayName} }
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val closeSheet = rememberReaderSheetDismiss(sheet, onDismiss)
    ModalBottomSheet(onDismissRequest=onDismiss,sheetState=sheet,sheetMaxWidth=560.dp) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(0.9f).padding(horizontal=16.dp)) {
            Row(verticalAlignment=Alignment.CenterVertically) {
                if(downloads) IconButton(onClick={downloads=false}) { Icon(Icons.AutoMirrored.Filled.ArrowBack, I18n.t("settings.back")) }
                Text(I18n.t(if(downloads) "fonts.library" else "settings.font"),style=MaterialTheme.typography.titleMedium,modifier=Modifier.weight(1f)); TextButton(onClick=closeSheet){Text(I18n.t("settings.done"))}
            }
            if(downloads) {
                FontLibrarySettings(selected, !latin, onSelect)
            } else {
            if(latin) TextButton(onClick={onSelect("");closeSheet()}){Text(I18n.t("fonts.follow_chinese"))}
            FontImportAction()
            TextButton(onClick={downloads=true}) { Text(I18n.t("fonts.library")); Spacer(Modifier.weight(1f));Icon(Icons.Default.ChevronRight,null) }
            OutlinedTextField(value=search,onValueChange={search=it},placeholder={Text(I18n.t("settings.search_font"))},singleLine=true,modifier=Modifier.fillMaxWidth(),shape=RoundedCornerShape(12.dp))
            val covered by produceState<List<FontItem>?>(null,catalog,latin){
                value=kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO){catalog.filter { item ->
                    if(item.path.isEmpty())true else runCatching{
                        val paint=android.graphics.Paint();paint.typeface=android.graphics.Typeface.createFromFile(item.path)
                        if(latin)paint.hasGlyph("A")&&paint.hasGlyph("a") else paint.hasGlyph(0x6625.toChar().toString())
                    }.getOrDefault(false)
                }}
            }
            val filtered=(covered?:emptyList()).filter {it.displayName.contains(search,ignoreCase=true)||friendlyFontLabel(it.displayName).contains(search,ignoreCase=true)}
            if(covered==null)LinearProgressIndicator(Modifier.fillMaxWidth())
            if(covered!=null && filtered.isEmpty()) Text(I18n.t("settings.no_font_match"),modifier=Modifier.padding(16.dp))
            LazyColumn { items(filtered,key={it.displayName}) { item ->
                ListItem(headlineContent={Text(friendlyFontLabel(item.displayName),maxLines=1,overflow=TextOverflow.Ellipsis)},supportingContent={Text(if(latin)I18n.t("fonts.sample_latin")else fontPreviewText(item.displayName),fontFamily=previewFontFamily(item.displayName,item.path.takeIf {it.isNotEmpty()}))},trailingContent={if(selected==item.displayName)Icon(Icons.Default.Check,null)},modifier=Modifier.clickable{onSelect(item.displayName);closeSheet()})
            } }
            }
        }
    }
}

private fun friendlyFontLabel(name: String): String =
    when (name) {
        "Sans" -> I18n.t("settings.font_system_sans")
        "Serif" -> I18n.t("settings.font_system_serif")
        "Monospace" -> I18n.t("settings.font_monospace")
        else -> name
    }

private fun fontPreviewText(name: String): String =
    when (name) {
        "Monospace" -> "Aa 01 中文"
        "Serif" -> "衬线示例 Aa"
        else -> "中文预览 Aa"
    }

private fun previewFontFamily(name: String, path: String? = null): FontFamily? =
    when (name) {
        "Sans" -> FontFamily.SansSerif
        "Serif" -> FontFamily.Serif
        "Monospace" -> FontFamily.Monospace
        else -> path?.let { runCatching { FontFamily(Font(File(it))) }.getOrNull() }
    }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReaderCorrectionSheet(
    corrections: ReaderCorrections,
    contribute: () -> Unit,
    onDismiss: () -> Unit,
) {
    val cscMode = corrections.mode
    val cscThreshold = corrections.threshold
    val cscModelLoading = corrections.loading
    val cscModelReady = corrections.ready
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val closeSheet = rememberReaderSheetDismiss(sheet, onDismiss)
    ModalBottomSheet(onDismissRequest=onDismiss, sheetState=sheet, sheetMaxWidth=560.dp) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(.92f)) {
            Row(Modifier.fillMaxWidth().padding(horizontal=16.dp),verticalAlignment=Alignment.CenterVertically) {
                Text(I18n.t("settings.csc_settings"),style=MaterialTheme.typography.titleMedium,modifier=Modifier.weight(1f))
                TextButton(onClick=closeSheet) {Text(I18n.t("settings.done"))}
            }
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),verticalArrangement=Arrangement.spacedBy(16.dp)) {
                SettingsGroup(I18n.t("settings.csc_settings")) {
                    Text(I18n.t("settings.csc_mode"))
                    val modes=listOf("none","readonly","readwrite")
                    SettingChoices(listOf("csc.mode_none","csc.mode_readonly","csc.mode_readwrite").map {I18n.t(it)},modes.indexOf(cscMode)) {corrections.updateMode(modes[it])}
                    if(cscMode!="none") {
                        Text(I18n.t("settings.csc_threshold"))
                        val thresholds=listOf("conservative","standard","aggressive")
                        SettingChoices(listOf("csc.conservative","csc.standard","csc.aggressive").map {I18n.t(it)},thresholds.indexOf(cscThreshold)) {corrections.updateThreshold(thresholds[it])}
                        Row(verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(8.dp)) {
                            if(cscModelLoading) CircularProgressIndicator(Modifier.size(18.dp),strokeWidth=2.dp)
                            Text(I18n.t(if(cscModelReady) "csc.model_ready" else if(cscModelLoading) "csc.loading_model" else "csc.model_not_downloaded"),style=MaterialTheme.typography.bodySmall)
                        }
                        if(!cscModelReady && !cscModelLoading) TextButton(onClick=corrections::download) {Text(I18n.t("csc.download_model"))}
                    }
                }
                SettingsGroup(I18n.t("account.contribution")) {
                    Text(I18n.t("account.contribution_hint"), style = MaterialTheme.typography.bodySmall)
                    OutlinedButton(onClick = { onDismiss(); contribute() }) { Text(I18n.t("csc.contribute_title")) }
                }
            }
        }
    }
}
