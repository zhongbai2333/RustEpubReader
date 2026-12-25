# 项目文档 / Documentation

[简体中文首页](../README.md) · [English home](../README.en.md) · [贡献指南 / Contributing](../CONTRIBUTING.md)

## 使用与数据 / Features and data

| 目标 / Goal | 说明 / Guides |
| --- | --- |
| 选择客户端 / Choose a client | [三端功能对照 / Platform parity](PLATFORM_PARITY.md) · [悬浮阅读 / Floating reader](FLOATING_READER.md) |
| 整理书籍 / Manage books | [书库与分类 / Library](LIBRARY.md) · [阅读统计 / Reading activity](READING_ACTIVITY.md) |
| 在自己的设备间同步 / Sync devices | [GitHub 同步、局域网与权限 / Sync and permissions](GITHUB_SYNC.md) · [标注合并与导出 / Annotations](ANNOTATION_SYNC.md) |
| 向他人发送书籍 / Send books | [书本分享 / Book sharing](BOOK_SHARING.md) |
| 保护和恢复数据 / Protect and restore data | [便携备份 / Backups](BACKUPS.md) · [本地存储与故障恢复 / Local storage](LOCAL_STORAGE.md) |
| 设置阅读体验 / Customize reading | [外观 / Appearance](READING_APPEARANCE.md) · [字体 / Fonts](FONTS.md) · [查词与翻译 / Reading services](READING_SERVICES.md) |

## 阅读器实现 / Reader internals

- [原生阅读与文本坐标 / Native reader contract](NATIVE_READER_CONTRACT.md)
- [书籍打开与关闭 / Book presentation](BOOK_PRESENTATION.md) · [阅读控件 / Reader chrome](READER_CHROME.md)
- [EPUB 排版 / Typography](EPUB_NATIVE_TYPOGRAPHY.md) · [媒体与交互 / Media and interactivity](EPUB_MEDIA_AND_INTERACTIVITY.md)
- [分页与章节加载 / Pagination and chapter loading](EPUB_PAGINATION_AND_PERFORMANCE.md) · [移动端图像传输评估 / Image transport evaluation](IMAGE_TRANSPORT_EVALUATION.md)

## 开发与验证 / Development and verification

- [构建、CI 与发布 / Build and CI](BUILD_AND_CI.md) · [本地化 / Localization](I18N.md)
- [iOS 开发 / iOS development](../ios/README.md) · [IPA 签名与安装 / IPA signing](../ios/UNSIGNED_IPA.md)
- [移动端运行检查 / Mobile runtime checks](MOBILE_RUNTIME_CI.md) · [性能基线 / Performance baselines](PERFORMANCE_BASELINES.md)
- [Windows 测试 / Windows testing](WINDOWS_TESTING.md) · [macOS 本地签名 / macOS development signing](../desktop/scripts/README.md)
