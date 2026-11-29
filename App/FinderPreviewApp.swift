import SwiftUI

/// Host app. It carries the Quick Look extension, declares the file types it
/// previews (launching it once registers the extension) and holds the preview
/// settings.
@main
struct FinderPreviewApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
                .frame(minWidth: 520, minHeight: 520)
        }
        Settings {
            PreviewSettingsView()
                .padding(24)
                .frame(width: 460)
        }
    }
}

/// Preview settings. Stored as preset names in a preferences domain the
/// sandboxed extension may read (see both .entitlements files); the extension
/// maps the names to sizes (`PreviewSettings` in PreviewViewController.swift).
enum SharedSettings {
    static let suite = "local.finderpreview.shared"
    static let store = UserDefaults(suiteName: suite)
    static let windowWidthKey = "documentWindowWidth"
    static let textSizeKey = "textSize"
    static let defaultPreset = "large"
    static let presets: [(id: String, label: String)] = [
        ("small", "Small"), ("medium", "Medium"), ("large", "Large"), ("xl", "XL"),
    ]
}

struct PreviewSettingsView: View {
    @AppStorage(SharedSettings.windowWidthKey, store: SharedSettings.store)
    private var windowWidth = SharedSettings.defaultPreset
    @AppStorage(SharedSettings.textSizeKey, store: SharedSettings.store)
    private var textSize = SharedSettings.defaultPreset

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Preview settings").font(.headline)
            row("Document width", $windowWidth,
                "Width of the preview window for Markdown, notebooks and code. The height is always most of the screen.")
            row("Text size", $textSize, "Scales text in every preview.")
            Text("Changes apply the next time you press Space on a file.")
                .font(.callout)
                .foregroundColor(.secondary)
        }
    }

    private func row(_ title: String, _ value: Binding<String>, _ help: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Picker(title, selection: value) {
                ForEach(SharedSettings.presets, id: \.id) { preset in
                    Text(preset.label).tag(preset.id)
                }
            }
            .pickerStyle(.segmented)
            Text(help).font(.caption).foregroundColor(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct ContentView: View {
    private let formats: [(String, String)] = [
        ("Parquet", ".parquet — summary, schema, first 500 rows"),
        ("JSON", ".json — foldable tree, text view, copy"),
        ("YAML", ".yaml / .yml — foldable tree, text view, copy"),
        ("Markdown", ".md — rendered, with Mermaid diagrams"),
        ("Mermaid", ".mmd / .mermaid — rendered diagram"),
        ("Notebook", ".ipynb — cells, highlighted code, outputs"),
        ("Code", ".rs .py .js .java .go .swift … — highlighted"),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Finder Preview").font(.title).bold()
            Text("Select a file in Finder and press Space.")
                .foregroundColor(.secondary)
            VStack(alignment: .leading, spacing: 6) {
                ForEach(formats, id: \.0) { name, detail in
                    HStack(alignment: .firstTextBaseline) {
                        Text(name).bold().frame(width: 90, alignment: .leading)
                        Text(detail).foregroundColor(.secondary)
                    }
                }
            }
            Divider()
            PreviewSettingsView()
            Divider()
            Text("If previews don't appear, make sure the extension is turned on under System Settings › General › Login Items & Extensions › Quick Look.")
                .font(.callout)
                .foregroundColor(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Button("Open Extension Settings") {
                if let url = URL(string: "x-apple.systempreferences:com.apple.ExtensionsPreferences") {
                    NSWorkspace.shared.open(url)
                }
            }
            Spacer()
        }
        .padding(24)
    }
}
