import SwiftUI

/// Host app. Its only jobs are to carry the Quick Look extension and declare
/// the file types it previews; launching it once registers the extension.
@main
struct FinderPreviewApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
                .frame(minWidth: 460, minHeight: 360)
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
